//! A note store that keeps notes in an embedded LanceDB database.

use std::{collections::BTreeMap, fs::File, path::PathBuf, sync::Arc};

use anyhow::{Context, Result, bail, ensure};
use arrow_array::{
    Array, FixedSizeListArray, Float32Array, RecordBatch, RecordBatchIterator, RecordBatchReader,
    StringArray, TimestampMicrosecondArray, UInt64Array,
};
use arrow_schema::{DataType, Field, Schema};
use chrono::DateTime;
use futures::TryStreamExt;
use lancedb::{
    DistanceType, Error, Table,
    index::Index,
    query::{ExecutableQuery, QueryBase, Select},
    table::{NewColumnTransform, OptimizeAction, OptimizeOptions},
};

use super::{
    connect, documents::DOCUMENT_URI_PREFIX, scope_from_key, scope_key, sql_text, writer_lock,
};
use crate::memory::{
    Embedding, Kind, Match, ModelId, NewNote, Note, NoteEdit, NoteFilter, NoteMetadata, NoteStore,
    Scope, SourceCount, StoredNote,
};

const TABLE: &str = "notes";
const VECTOR: &str = "vector";
const SOURCE: &str = "source";
const SCOPE: &str = "scope";
const KIND: &str = "kind";
const WORK_ITEM: &str = "work_item";
const SOURCE_REVISION: &str = "source_revision";
const NOTE_COLUMNS: [&str; 4] = ["id", "text", "created_at", SOURCE];
const METADATA_COLUMNS: [&str; 4] = [SCOPE, KIND, WORK_ITEM, SOURCE_REVISION];

pub struct LanceStore {
    path: PathBuf,
}

impl LanceStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Opens the notes table, or returns `None` when no note exists yet.
    async fn open_notes(&self) -> Result<Option<Table>> {
        if !self.path.try_exists()? {
            return Ok(None);
        }
        match connect(&self.path).await?.open_table(TABLE).execute().await {
            Ok(table) => Ok(Some(table)),
            Err(Error::TableNotFound { .. }) => Ok(None),
            Err(error) => Err(error).context("open notes table"),
        }
    }

    async fn open_notes_for_write(&self) -> Result<Option<(File, Table)>> {
        if !self.path.try_exists()? {
            return Ok(None);
        }
        let lock = writer_lock(&self.path).await?;
        Ok(self.open_notes().await?.map(|table| (lock, table)))
    }

    /// Keeps the orphan check and the document deletion in the same note-writer lock.
    pub(super) async fn lock_without_document_links(&self, id: uuid::Uuid) -> Result<File> {
        let lock = writer_lock(&self.path).await?;
        let Some(table) = self.open_notes().await? else {
            return Ok(lock);
        };
        let mut batches = table
            .query()
            .only_if(format!("{SOURCE} LIKE '{DOCUMENT_URI_PREFIX}%'"))
            .select(Select::columns(&[SOURCE]))
            .execute()
            .await
            .context("check document links")?;
        while let Some(batch) = batches.try_next().await? {
            let sources = column::<StringArray>(&batch, SOURCE)?;
            let linked = sources.iter().flatten().any(|source| {
                source
                    .strip_prefix(DOCUMENT_URI_PREFIX)
                    .and_then(|suffix| uuid::Uuid::parse_str(suffix).ok())
                    == Some(id)
            });
            ensure!(!linked, "document still has linked notes");
        }
        Ok(lock)
    }

    /// Replaces the generated notes for one document in a single Lance commit.
    pub async fn publish_document(
        &self,
        uri: &str,
        revision: u64,
        notes: Vec<NewNote>,
    ) -> Result<usize> {
        if notes.is_empty() && !self.path.try_exists()? {
            return Ok(0);
        }
        let _lock = writer_lock(&self.path).await?;
        let table = self.open_notes().await?;
        let predicate = format!(
            "{SOURCE} = {} AND {SOURCE_REVISION} IS NOT NULL",
            sql_text(uri)
        );
        if let Some(table) = &table {
            if has_metadata(table).await? {
                let newer = format!("{predicate} AND {SOURCE_REVISION} > {revision}");
                ensure!(
                    table.count_rows(Some(newer)).await? == 0,
                    "a newer revision is already searchable"
                );
                let same = format!("{predicate} AND {SOURCE_REVISION} = {revision}");
                let count = table.count_rows(Some(same)).await?;
                if count > 0 {
                    return Ok(count);
                }
            }
            if notes.is_empty() {
                if has_metadata(table).await? {
                    table.delete(&predicate).await?;
                }
                return Ok(0);
            }
            ensure_metadata(table).await?;
        }
        let batches = notes
            .iter()
            .map(|note| note_batch(note, true))
            .collect::<Result<Vec<_>>>()?;
        let Some(first) = batches.first() else {
            return Ok(0);
        };
        let schema = first.schema();
        let reader: Box<dyn RecordBatchReader + Send> = Box::new(RecordBatchIterator::new(
            batches.into_iter().map(Ok),
            schema,
        ));
        if let Some(table) = table {
            let mut merge = table.merge_insert(&["id"]);
            merge
                .when_not_matched_insert_all()
                .when_not_matched_by_source_delete(Some(predicate));
            merge
                .execute(reader)
                .await
                .context("publish document notes")?;
        } else {
            connect(&self.path)
                .await?
                .create_table(TABLE, reader)
                .execute()
                .await?;
        }
        Ok(notes.len())
    }
}

impl NoteStore for LanceStore {
    async fn add(&self, note: NewNote) -> Result<()> {
        let _lock = writer_lock(&self.path).await?;
        let db = connect(&self.path).await?;
        let table = match db.open_table(TABLE).execute().await {
            Ok(table) => table,
            Err(Error::TableNotFound { .. }) => {
                match db
                    .create_table(TABLE, note_batch(&note, true)?)
                    .execute()
                    .await
                {
                    Ok(_) => return Ok(()),
                    // Another process created the table after the first open.
                    Err(Error::TableAlreadyExists { .. }) => db.open_table(TABLE).execute().await?,
                    Err(error) => return Err(error).context("create notes table"),
                }
            }
            Err(error) => return Err(error).context("open notes table"),
        };
        let metadata = &note.metadata;
        let structured = metadata.scope.is_some()
            || metadata.kind.is_some()
            || metadata.work_item.is_some()
            || metadata.source_revision.is_some();
        if structured {
            ensure_metadata(&table).await?;
        }
        let row = note_batch(&note, has_metadata(&table).await?)?;
        table.add(row).execute().await.context("append note")?;
        Ok(())
    }

    async fn nearest(
        &self,
        query: &Embedding,
        filter: &NoteFilter,
        limit: usize,
    ) -> Result<Vec<Match>> {
        let Some(table) = self.open_notes().await? else {
            return Ok(Vec::new());
        };
        let metadata = has_metadata(&table).await?;
        let mut filters = filter_sql(filter, metadata);
        filters.push(model_filter(&query.model));
        // Only compare vectors from the model that embedded the query.
        let mut batches = table
            .query()
            .nearest_to(query.vector.as_slice())?
            .column(VECTOR)
            .distance_type(DistanceType::Cosine)
            .bypass_vector_index()
            .only_if(filters.join(" AND "))
            .select(note_columns(metadata))
            .limit(limit)
            .execute()
            .await
            .context("run exact cosine search")?;

        let mut matches = Vec::new();
        while let Some(batch) = batches.try_next().await? {
            let ids = column::<StringArray>(&batch, "id")?;
            let texts = column::<StringArray>(&batch, "text")?;
            let timestamps = column::<TimestampMicrosecondArray>(&batch, "created_at")?;
            let distances = column::<Float32Array>(&batch, "_distance")?;
            for index in 0..batch.num_rows() {
                let cosine_distance = distances.value(index);
                ensure!(cosine_distance.is_finite(), "invalid cosine distance");
                matches.push(Match {
                    id: ids.value(index).to_owned(),
                    text: texts.value(index).to_owned(),
                    created_at: DateTime::from_timestamp_micros(timestamps.value(index))
                        .context("invalid note creation time")?,
                    metadata: read_metadata(&batch, index)?,
                    cosine_distance,
                    rerank_score: None,
                });
            }
        }

        matches.sort_by(|left, right| {
            left.cosine_distance
                .total_cmp(&right.cosine_distance)
                .then_with(|| left.id.cmp(&right.id))
        });
        Ok(matches)
    }

    async fn forget(&self, source: &str, scope: Option<&Scope>) -> Result<u64> {
        let Some((_lock, table)) = self.open_notes_for_write().await? else {
            return Ok(0);
        };
        let mut predicate = format!("{SOURCE} = {}", sql_text(source));
        if let Some(scope) = scope {
            if !has_metadata(&table).await? {
                return Ok(0);
            }
            predicate.push_str(&format!(" AND {SCOPE} = {}", sql_text(&scope_key(scope))));
        }
        index_sources(&table).await?;
        let result = table
            .delete(&predicate)
            .await
            .context("delete notes by source")?;
        Ok(result.num_deleted_rows)
    }

    async fn forget_id(&self, id: &str) -> Result<u64> {
        let Some((_lock, table)) = self.open_notes_for_write().await? else {
            return Ok(0);
        };
        let result = table
            .delete(&format!("id = {}", sql_text(id)))
            .await
            .context("delete note by ID")?;
        Ok(result.num_deleted_rows)
    }

    async fn list(&self, filter: &NoteFilter, limit: usize) -> Result<Vec<Note>> {
        let Some(table) = self.open_notes().await? else {
            return Ok(Vec::new());
        };
        let metadata = has_metadata(&table).await?;
        let mut query = table.query().select(note_columns(metadata));
        let filters = filter_sql(filter, metadata);
        if !filters.is_empty() {
            query = query.only_if(filters.join(" AND "));
        }
        let mut batches = query.execute().await.context("read notes")?;

        let mut notes = Vec::new();
        while let Some(batch) = batches.try_next().await? {
            let ids = column::<StringArray>(&batch, "id")?;
            let texts = column::<StringArray>(&batch, "text")?;
            let timestamps = column::<TimestampMicrosecondArray>(&batch, "created_at")?;
            for index in 0..batch.num_rows() {
                notes.push(Note {
                    id: ids.value(index).to_owned(),
                    text: texts.value(index).to_owned(),
                    created_at: DateTime::from_timestamp_micros(timestamps.value(index))
                        .context("invalid note creation time")?,
                    metadata: read_metadata(&batch, index)?,
                });
            }
        }

        notes.sort_by(|left, right| {
            right
                .created_at
                .cmp(&left.created_at)
                .then_with(|| left.id.cmp(&right.id))
        });
        notes.truncate(limit);
        Ok(notes)
    }

    async fn edit(&self, id: &str, edit: NoteEdit) -> Result<u64> {
        ensure!(
            edit.source.is_some()
                || edit.scope.is_some()
                || edit.kind.is_some()
                || edit.work_item.is_some(),
            "supply at least one metadata field"
        );
        let Some((_lock, table)) = self.open_notes_for_write().await? else {
            return Ok(0);
        };
        ensure_metadata(&table).await?;
        let target = format!("id = {}", sql_text(id));
        let mut update = table.update().only_if(&target);
        if let Some(source) = edit.source {
            let existing = match &source {
                Some(value) => format!("{SOURCE} = {}", sql_text(value)),
                None => format!("{SOURCE} IS NULL"),
            };
            if table
                .count_rows(Some(format!("{target} AND {existing}")))
                .await?
                == 0
            {
                update = update.column(SOURCE_REVISION, "NULL");
            }
            update = update.column(SOURCE, sql_optional(source.as_deref()));
        }
        if let Some(scope) = edit.scope {
            update = update.column(
                SCOPE,
                sql_optional(scope.as_ref().map(scope_key).as_deref()),
            );
        }
        if let Some(kind) = edit.kind {
            update = update.column(KIND, sql_optional(kind.map(Kind::as_str)));
        }
        if let Some(work_item) = edit.work_item {
            update = update.column(WORK_ITEM, sql_optional(work_item.as_deref()));
        }
        Ok(update
            .execute()
            .await
            .context("edit note metadata")?
            .rows_updated)
    }

    async fn sources(&self) -> Result<Vec<SourceCount>> {
        let Some(table) = self.open_notes().await? else {
            return Ok(Vec::new());
        };
        let mut batches = table
            .query()
            .only_if(format!("{SOURCE} IS NOT NULL"))
            .select(Select::columns(&[SOURCE]))
            .execute()
            .await
            .context("read note sources")?;

        let mut counts = BTreeMap::<String, u64>::new();
        while let Some(batch) = batches.try_next().await? {
            let sources = column::<StringArray>(&batch, SOURCE)?;
            for index in 0..batch.num_rows() {
                *counts.entry(sources.value(index).to_owned()).or_default() += 1;
            }
        }
        Ok(counts
            .into_iter()
            .map(|(source, notes)| SourceCount { source, notes })
            .collect())
    }

    async fn all(&self, model: &ModelId) -> Result<Vec<StoredNote>> {
        let Some(table) = self.open_notes().await? else {
            return Ok(Vec::new());
        };
        let mut batches = table
            .query()
            .only_if(model_filter(model))
            .select(Select::columns(&["id", "text", "created_at", VECTOR]))
            .execute()
            .await
            .context("read notes")?;

        let mut notes = Vec::new();
        while let Some(batch) = batches.try_next().await? {
            let ids = column::<StringArray>(&batch, "id")?;
            let texts = column::<StringArray>(&batch, "text")?;
            let timestamps = column::<TimestampMicrosecondArray>(&batch, "created_at")?;
            let vectors = column::<FixedSizeListArray>(&batch, VECTOR)?;
            let width = usize::try_from(vectors.value_length())?;
            let coordinates = vectors
                .values()
                .as_any()
                .downcast_ref::<Float32Array>()
                .context("unexpected data type in vector values")?;
            ensure!(
                coordinates.null_count() == 0 && coordinates.len() == batch.num_rows() * width,
                "unexpected vector values"
            );
            for index in 0..batch.num_rows() {
                notes.push(StoredNote {
                    id: ids.value(index).to_owned(),
                    text: texts.value(index).to_owned(),
                    created_at: DateTime::from_timestamp_micros(timestamps.value(index))
                        .context("invalid note creation time")?,
                    vector: coordinates.values()[index * width..(index + 1) * width].to_vec(),
                });
            }
        }

        notes.sort_by(|left, right| {
            left.created_at
                .cmp(&right.created_at)
                .then_with(|| left.id.cmp(&right.id))
        });
        Ok(notes)
    }
}

/// Builds the index on the source column, or brings it up to date with new
/// notes. Writers never call this, because an index build conflicts with a
/// concurrent first write to the table.
async fn index_sources(table: &Table) -> Result<()> {
    let indexed = table
        .list_indices()
        .await?
        .iter()
        .any(|index| index.columns == [SOURCE]);
    if indexed {
        table
            .optimize(OptimizeAction::Index(OptimizeOptions::default()))
            .await
            .map(drop)
    } else {
        table
            .create_index(&[SOURCE], Index::BTree(Default::default()))
            .execute()
            .await
    }
    .context("index note sources")
}

/// Selects the notes that the model embedded.
fn model_filter(model: &ModelId) -> String {
    format!(
        "embedding_model = {} AND embedding_revision = {}",
        sql_text(&model.name),
        sql_text(&model.revision),
    )
}

async fn has_metadata(table: &Table) -> Result<bool> {
    Ok(table.schema().await?.column_with_name(SCOPE).is_some())
}

fn metadata_fields() -> [Field; 4] {
    [
        Field::new(SCOPE, DataType::Utf8, true),
        Field::new(KIND, DataType::Utf8, true),
        Field::new(WORK_ITEM, DataType::Utf8, true),
        Field::new(SOURCE_REVISION, DataType::UInt64, true),
    ]
}

async fn ensure_metadata(table: &Table) -> Result<()> {
    if !has_metadata(table).await? {
        table
            .add_columns()
            .transform(NewColumnTransform::AllNulls(Arc::new(Schema::new(
                metadata_fields().to_vec(),
            ))))
            .execute()
            .await
            .context("upgrade the notes schema")?;
    }
    Ok(())
}

fn note_columns(metadata: bool) -> Select {
    let mut columns = NOTE_COLUMNS.to_vec();
    if metadata {
        columns.extend(METADATA_COLUMNS);
    }
    Select::columns(&columns)
}

fn filter_sql(filter: &NoteFilter, metadata: bool) -> Vec<String> {
    if !metadata && (filter.scope.is_some() || filter.kind.is_some() || filter.work_item.is_some())
    {
        return vec!["false".into()];
    }
    let mut predicates = Vec::new();
    if let Some(scope) = &filter.scope {
        let key = sql_text(&scope_key(scope));
        if filter.include_global {
            predicates.push(format!("{SCOPE} IN ({key}, 'global')"));
        } else {
            predicates.push(format!("{SCOPE} = {key}"));
        }
    }
    if let Some(kind) = filter.kind {
        predicates.push(format!("{KIND} = {}", sql_text(kind.as_str())));
    }
    if let Some(work_item) = &filter.work_item {
        predicates.push(format!("{WORK_ITEM} = {}", sql_text(work_item)));
    }
    if let Some(source) = &filter.source {
        predicates.push(format!("{SOURCE} = {}", sql_text(source)));
    }
    predicates
}

fn read_metadata(batch: &RecordBatch, row: usize) -> Result<NoteMetadata> {
    let string = |name| {
        let array = batch
            .column_by_name(name)?
            .as_any()
            .downcast_ref::<StringArray>()?;
        array.is_valid(row).then(|| array.value(row))
    };
    let scope = string(SCOPE).map(scope_from_key).transpose()?;
    let kind = string(KIND)
        .map(str::parse)
        .transpose()
        .context("invalid stored note kind")?;
    let source_revision = batch
        .column_by_name(SOURCE_REVISION)
        .and_then(|array| array.as_any().downcast_ref::<UInt64Array>())
        .and_then(|array| array.is_valid(row).then(|| array.value(row)));
    Ok(NoteMetadata {
        source: string(SOURCE).map(str::to_owned),
        scope,
        kind,
        work_item: string(WORK_ITEM).map(str::to_owned),
        source_revision,
    })
}

/// Builds a one-row batch. The vector width comes from the embedding.
fn note_batch(note: &NewNote, metadata: bool) -> Result<RecordBatch> {
    let embedding = &note.embedding;
    let coordinates = Arc::new(Field::new("item", DataType::Float32, false));
    let vector = FixedSizeListArray::try_new(
        coordinates,
        i32::try_from(embedding.vector.len()).context("embedding is too long")?,
        Arc::new(Float32Array::from(embedding.vector.clone())),
        None,
    )?;
    let created_at = TimestampMicrosecondArray::from(vec![note.created_at.timestamp_micros()])
        .with_timezone("UTC");
    let mut fields = vec![
        Field::new("id", DataType::Utf8, false),
        Field::new("text", DataType::Utf8, false),
        Field::new("created_at", created_at.data_type().clone(), false),
        Field::new("embedding_model", DataType::Utf8, false),
        Field::new("embedding_revision", DataType::Utf8, false),
        Field::new(SOURCE, DataType::Utf8, true),
        Field::new(VECTOR, vector.data_type().clone(), false),
    ];
    let mut arrays: Vec<arrow_array::ArrayRef> = vec![
        Arc::new(StringArray::from(vec![note.id.as_str()])),
        Arc::new(StringArray::from(vec![note.text.as_str()])),
        Arc::new(created_at),
        Arc::new(StringArray::from(vec![embedding.model.name.as_str()])),
        Arc::new(StringArray::from(vec![embedding.model.revision.as_str()])),
        Arc::new(StringArray::from(vec![note.metadata.source.as_deref()])),
        Arc::new(vector),
    ];
    if metadata {
        fields.extend(metadata_fields());
        arrays.push(Arc::new(StringArray::from(vec![
            note.metadata.scope.as_ref().map(scope_key),
        ])));
        arrays.push(Arc::new(StringArray::from(vec![
            note.metadata.kind.map(Kind::as_str),
        ])));
        arrays.push(Arc::new(StringArray::from(vec![
            note.metadata.work_item.as_deref(),
        ])));
        arrays.push(Arc::new(UInt64Array::from(vec![
            note.metadata.source_revision,
        ])));
    }
    Ok(RecordBatch::try_new(Arc::new(Schema::new(fields)), arrays)?)
}

fn sql_optional(value: Option<&str>) -> String {
    value.map_or_else(|| "NULL".into(), sql_text)
}

pub(super) fn column<'a, T: Array + 'static>(batch: &'a RecordBatch, name: &str) -> Result<&'a T> {
    let array = batch
        .column_by_name(name)
        .with_context(|| format!("missing {name} column"))?;
    let Some(column) = array.as_any().downcast_ref() else {
        bail!("unexpected data type in {name} column");
    };
    ensure!(array.null_count() == 0, "unexpected null in {name} column");
    Ok(column)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn concurrent_first_writes_upgrade_legacy_notes_in_place() -> Result<()> {
        let path = std::env::temp_dir().join(format!("fmn-migration-{}", uuid::Uuid::new_v4()));
        let result = check_legacy_upgrade(&path).await;
        std::fs::remove_dir_all(&path)?;
        result
    }

    async fn check_legacy_upgrade(path: &std::path::Path) -> Result<()> {
        let store = LanceStore::new(path);
        let model = ModelId {
            name: "test".into(),
            revision: "1".into(),
        };
        let scope = Scope::Project {
            id: "straddle".into(),
        };
        let note = |id: &str, vector: Vec<f32>, scope| NewNote {
            id: id.into(),
            text: format!("Text of {id}"),
            created_at: DateTime::UNIX_EPOCH,
            metadata: NoteMetadata {
                source: Some("straddle:decision:ticket-003".into()),
                scope,
                ..Default::default()
            },
            embedding: Embedding {
                model: model.clone(),
                vector,
            },
        };
        let legacy = note("old", vec![1.0, 0.0], None);
        let db = connect(path).await?;
        db.create_table(TABLE, note_batch(&legacy, false)?)
            .execute()
            .await?;
        let filter = NoteFilter {
            scope: Some(scope.clone()),
            ..Default::default()
        };
        assert_eq!(store.list(&NoteFilter::default(), 5).await?[0].id, "old");
        assert!(
            store
                .nearest(&legacy.embedding, &filter, 1)
                .await?
                .is_empty()
        );

        let (first, second) = tokio::join!(
            store.add(note("scoped", vec![0.0, 1.0], Some(scope.clone()))),
            store.add(note("elsewhere", vec![0.95, 0.05], Some(Scope::Global))),
        );
        first?;
        second?;
        let matches = store.nearest(&legacy.embedding, &filter, 1).await?;
        assert_eq!(
            matches[0].id, "scoped",
            "exclude closer notes outside the scope before ranking"
        );
        let table = store
            .open_notes()
            .await?
            .context("missing upgraded table")?;
        table
            .create_index(&[SCOPE], Index::Bitmap(Default::default()))
            .execute()
            .await?;
        let indexed = store.nearest(&legacy.embedding, &filter, 1).await?;
        assert_eq!(indexed[0].id, matches[0].id);
        assert_eq!(
            store
                .edit(
                    "old",
                    NoteEdit {
                        scope: Some(Some(scope)),
                        ..Default::default()
                    }
                )
                .await?,
            1
        );
        let found = store
            .nearest(&legacy.embedding, &filter, 1)
            .await?
            .remove(0);
        assert_eq!(found.id, legacy.id);
        assert_eq!(found.text, legacy.text);
        assert_eq!(found.created_at, legacy.created_at);
        assert_eq!(found.metadata.source, legacy.metadata.source);
        let vectors = store.all(&model).await?;
        assert_eq!(vectors.len(), 3);
        assert_eq!(
            vectors.iter().find(|note| note.id == "old").unwrap().vector,
            legacy.embedding.vector
        );
        Ok(())
    }
}
