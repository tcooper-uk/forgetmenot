use std::{collections::BTreeMap, fs::File, path::PathBuf, sync::Arc};

use anyhow::{Context, Result, ensure};
use arrow_array::{RecordBatch, StringArray, TimestampMicrosecondArray, UInt64Array};
use arrow_schema::{DataType, Field, Schema};
use chrono::{DateTime, Utc};
use futures::TryStreamExt;
use lancedb::{
    Error, Table,
    index::Index,
    query::{ExecutableQuery, QueryBase, Select},
    table::{OptimizeAction, OptimizeOptions},
};
use uuid::Uuid;

use super::{LanceStore, connect, lance::column, scope_from_key, scope_key, sql_text, writer_lock};
use crate::memory::{Document, DocumentInfo, Scope};

const TABLE: &str = "documents";
pub(super) const DOCUMENT_URI_PREFIX: &str = "fmn://document/";
const INFO_COLUMNS: [&str; 5] = ["id", "title", "scope", "revision", "updated_at"];
const ID_INDEX: &str = "id_idx";
const INDEX_BATCH: usize = 128;

pub struct DocumentStore {
    path: PathBuf,
}

impl DocumentStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub async fn create(
        &self,
        title: String,
        scope: Scope,
        markdown: String,
    ) -> Result<DocumentInfo> {
        ensure!(!title.trim().is_empty(), "title must be a non-empty string");
        let _lock = writer_lock(&self.path).await?;
        let db = connect(&self.path).await?;
        let table = match db.open_table(TABLE).execute().await {
            Ok(table) => table,
            Err(Error::TableNotFound { .. }) => {
                db.create_empty_table(TABLE, schema()).execute().await?
            }
            Err(error) => return Err(error).context("open documents table"),
        };
        let indexes = table.list_indices().await?;
        for (column, name) in [("id", ID_INDEX), ("revision_key", "revision_key_idx")] {
            if !indexes.iter().any(|index| index.columns == [column]) {
                table
                    .create_index(&[column], Index::BTree(Default::default()))
                    .name(name.into())
                    .execute()
                    .await?;
            }
        }
        let id = Uuid::new_v4().to_string();
        let info = DocumentInfo {
            uri: uri(&id),
            id,
            title,
            scope,
            revision: 1,
            updated_at: Utc::now(),
        };
        append(&table, &info, &markdown).await?;
        Ok(info)
    }

    pub async fn update(
        &self,
        input: &str,
        expected: u64,
        title: Option<String>,
        markdown: String,
    ) -> Result<DocumentInfo> {
        ensure!(expected > 0, "revision must be a positive integer");
        let id = document_id(input)?.to_string();
        ensure!(self.path.try_exists()?, "document not found");
        let _lock = writer_lock(&self.path).await?;
        let table = self.open().await?.context("document not found")?;
        let current = latest(&table, &id).await?;
        let title = title.unwrap_or_else(|| current.title.clone());
        ensure!(!title.trim().is_empty(), "title must be a non-empty string");
        let revision = expected
            .checked_add(1)
            .context("document revision overflow")?;
        if current.revision == revision
            && current.title == title
            && read_markdown(&table, &id, revision).await? == markdown
        {
            return Ok(current);
        }
        ensure!(
            current.revision == expected,
            "expected revision {expected}, found {}",
            current.revision
        );
        let info = DocumentInfo {
            title,
            revision,
            updated_at: Utc::now(),
            ..current
        };
        append(&table, &info, &markdown).await?;
        Ok(info)
    }

    pub async fn read(&self, input: &str, revision: Option<u64>) -> Result<Document> {
        ensure!(revision != Some(0), "revision must be a positive integer");
        let id = document_id(input)?.to_string();
        let table = self.open().await?.context("document not found")?;
        let info = match revision {
            Some(revision) => scan_info(&table, Some(revision_filter(&id, revision)))
                .await?
                .pop()
                .context("document revision not found")?,
            None => latest(&table, &id).await?,
        };
        let markdown = read_markdown(&table, &id, info.revision).await?;
        Ok(Document { info, markdown })
    }

    /// Removes all revisions if the selected notes database has no links to the document.
    pub async fn delete(&self, input: &str, notes: &LanceStore) -> Result<u64> {
        let id = document_id(input)?;
        if !self.path.try_exists()? {
            return Ok(0);
        }
        // Document publication takes the same locks in this order.
        let _documents_lock = writer_lock(&self.path).await?;
        let Some(table) = self.open().await? else {
            return Ok(0);
        };
        let predicate = format!("id = {}", sql_text(&id.to_string()));
        if table.count_rows(Some(predicate.clone())).await? == 0 {
            return Ok(0);
        }
        let _notes_lock = notes.lock_without_document_links(id).await?;
        let deleted = table
            .delete(&predicate)
            .await
            .context("delete document revisions")?;
        Ok(u64::from(deleted.num_deleted_rows > 0))
    }

    pub async fn list(&self, scope: Option<&Scope>, limit: usize) -> Result<Vec<DocumentInfo>> {
        let Some(table) = self.open().await? else {
            return Ok(Vec::new());
        };
        let filter = scope.map(|scope| format!("scope = {}", sql_text(&scope_key(scope))));
        let mut documents = scan_info(&table, filter).await?;
        documents.sort_unstable_by_key(|info| std::cmp::Reverse(info.revision));
        let mut latest = BTreeMap::new();
        for info in documents {
            latest.entry(info.id.clone()).or_insert(info);
        }
        let mut documents: Vec<_> = latest.into_values().collect();
        documents.sort_unstable_by(|a, b| b.updated_at.cmp(&a.updated_at).then(a.id.cmp(&b.id)));
        documents.truncate(limit);
        Ok(documents)
    }

    /// Holds the document write lock until publication has updated the note store.
    pub async fn lock_current(&self, input: &str, revision: u64) -> Result<(File, DocumentInfo)> {
        let id = document_id(input)?.to_string();
        ensure!(self.path.try_exists()?, "document not found");
        let lock = writer_lock(&self.path).await?;
        let table = self.open().await?.context("document not found")?;
        let current = latest(&table, &id).await?;
        ensure!(
            revision == current.revision,
            "publish revision {}, the current document revision",
            current.revision
        );
        Ok((lock, current))
    }

    async fn open(&self) -> Result<Option<Table>> {
        if !self.path.try_exists()? {
            return Ok(None);
        }
        match connect(&self.path).await?.open_table(TABLE).execute().await {
            Ok(table) => Ok(Some(table)),
            Err(Error::TableNotFound { .. }) => Ok(None),
            Err(error) => Err(error).context("open documents table"),
        }
    }
}

fn document_id(value: &str) -> Result<Uuid> {
    Uuid::parse_str(value.strip_prefix(DOCUMENT_URI_PREFIX).unwrap_or(value))
        .context("expected a document ID or fmn://document/ URI")
}

fn uri(id: &str) -> String {
    format!("{DOCUMENT_URI_PREFIX}{id}")
}

fn revision_key(id: &str, revision: u64) -> String {
    format!("{id}/{revision}")
}

fn revision_filter(id: &str, revision: u64) -> String {
    format!("revision_key = {}", sql_text(&revision_key(id, revision)))
}

async fn latest(table: &Table, id: &str) -> Result<DocumentInfo> {
    scan_info(table, Some(format!("id = {}", sql_text(id))))
        .await?
        .into_iter()
        .max_by_key(|info| info.revision)
        .context("document not found")
}

async fn scan_info(table: &Table, filter: Option<String>) -> Result<Vec<DocumentInfo>> {
    let mut query = table.query().select(Select::columns(&INFO_COLUMNS));
    if let Some(filter) = filter {
        query = query.only_if(filter);
    }
    let mut rows = query.execute().await?;
    let mut infos = Vec::new();
    while let Some(batch) = rows.try_next().await? {
        let ids = column::<StringArray>(&batch, "id")?;
        let titles = column::<StringArray>(&batch, "title")?;
        let scopes = column::<StringArray>(&batch, "scope")?;
        let revisions = column::<UInt64Array>(&batch, "revision")?;
        let times = column::<TimestampMicrosecondArray>(&batch, "updated_at")?;
        for row in 0..batch.num_rows() {
            let id = ids.value(row).to_owned();
            infos.push(DocumentInfo {
                uri: uri(&id),
                id,
                title: titles.value(row).to_owned(),
                scope: scope_from_key(scopes.value(row))?,
                revision: revisions.value(row),
                updated_at: DateTime::from_timestamp_micros(times.value(row))
                    .context("invalid document time")?,
            });
        }
    }
    Ok(infos)
}

async fn read_markdown(table: &Table, id: &str, revision: u64) -> Result<String> {
    let mut batches = table
        .query()
        .only_if(revision_filter(id, revision))
        .select(Select::columns(&["markdown"]))
        .limit(1)
        .execute()
        .await?;
    while let Some(batch) = batches.try_next().await? {
        if batch.num_rows() > 0 {
            return Ok(column::<StringArray>(&batch, "markdown")?
                .value(0)
                .to_owned());
        }
    }
    anyhow::bail!("document revision not found")
}

fn schema() -> Arc<Schema> {
    Arc::new(Schema::new(vec![
        Field::new("id", DataType::Utf8, false),
        Field::new("revision_key", DataType::Utf8, false),
        Field::new("title", DataType::Utf8, false),
        Field::new("scope", DataType::Utf8, false),
        Field::new("revision", DataType::UInt64, false),
        Field::new(
            "updated_at",
            DataType::Timestamp(arrow_schema::TimeUnit::Microsecond, Some("UTC".into())),
            false,
        ),
        Field::new("markdown", DataType::Utf8, false),
    ]))
}

async fn append(table: &Table, info: &DocumentInfo, markdown: &str) -> Result<()> {
    // Recent revisions remain readable while they wait for an index update.
    if let Ok(Some(stats)) = table.index_stats(ID_INDEX).await
        && stats.num_unindexed_rows >= INDEX_BATCH
        && let Err(error) = table
            .optimize(OptimizeAction::Index(OptimizeOptions::default()))
            .await
    {
        eprintln!("update document indexes: {error:#}");
    }
    let row = RecordBatch::try_new(
        schema(),
        vec![
            Arc::new(StringArray::from(vec![info.id.as_str()])),
            Arc::new(StringArray::from(vec![revision_key(
                &info.id,
                info.revision,
            )])),
            Arc::new(StringArray::from(vec![info.title.as_str()])),
            Arc::new(StringArray::from(vec![scope_key(&info.scope)])),
            Arc::new(UInt64Array::from(vec![info.revision])),
            Arc::new(
                TimestampMicrosecondArray::from(vec![info.updated_at.timestamp_micros()])
                    .with_timezone("UTC"),
            ),
            Arc::new(StringArray::from(vec![markdown])),
        ],
    )?;
    table
        .add(row)
        .execute()
        .await
        .context("save document revision")?;
    Ok(())
}
