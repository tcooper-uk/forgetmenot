//! A note store that keeps notes in an embedded LanceDB database.

use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

use anyhow::{Context, Result, bail, ensure};
use arrow_array::{
    Array, FixedSizeListArray, Float32Array, RecordBatch, StringArray, TimestampMicrosecondArray,
};
use arrow_schema::{DataType, Field, Schema};
use chrono::DateTime;
use futures::TryStreamExt;
use lancedb::{
    Connection, DistanceType, Error, Table,
    index::Index,
    query::{ExecutableQuery, QueryBase, Select},
    table::{OptimizeAction, OptimizeOptions},
};

use crate::memory::{Embedding, Match, ModelId, NewNote, Note, NoteStore, SourceCount, StoredNote};

const TABLE: &str = "notes";
const VECTOR: &str = "vector";
const SOURCE: &str = "source";

pub struct LanceStore {
    path: PathBuf,
}

impl LanceStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    async fn connect(&self) -> Result<Connection> {
        let absolute = std::path::absolute(&self.path)?;
        let uri = absolute
            .to_str()
            .context("database path must be valid UTF-8")?;
        lancedb::connect(uri)
            .execute()
            .await
            .with_context(|| format!("open database at {}", absolute.display()))
    }

    /// Opens the notes table, or returns `None` when no note exists yet.
    async fn open_notes(&self) -> Result<Option<Table>> {
        if !self.path.try_exists()? {
            return Ok(None);
        }
        match self.connect().await?.open_table(TABLE).execute().await {
            Ok(table) => Ok(Some(table)),
            Err(Error::TableNotFound { .. }) => Ok(None),
            Err(error) => Err(error).context("open notes table"),
        }
    }
}

impl NoteStore for LanceStore {
    async fn add(&self, note: NewNote) -> Result<()> {
        let row = note_batch(&note)?;
        let db = self.connect().await?;
        let table = match db.open_table(TABLE).execute().await {
            Ok(table) => table,
            Err(Error::TableNotFound { .. }) => {
                match db.create_table(TABLE, row.clone()).execute().await {
                    Ok(_) => return Ok(()),
                    // Another process created the table after the first open.
                    Err(Error::TableAlreadyExists { .. }) => db.open_table(TABLE).execute().await?,
                    Err(error) => return Err(error).context("create notes table"),
                }
            }
            Err(error) => return Err(error).context("open notes table"),
        };
        table.add(row).execute().await.context("append note")?;
        Ok(())
    }

    async fn nearest(&self, query: &Embedding, limit: usize) -> Result<Vec<Match>> {
        let Some(table) = self.open_notes().await? else {
            return Ok(Vec::new());
        };
        // Only compare vectors from the model that embedded the query.
        let mut batches = table
            .query()
            .nearest_to(query.vector.as_slice())?
            .column(VECTOR)
            .distance_type(DistanceType::Cosine)
            .bypass_vector_index()
            .only_if(model_filter(&query.model))
            .select(Select::columns(&["id", "text", "created_at", SOURCE]))
            .limit(limit)
            .execute()
            .await
            .context("run exact cosine search")?;

        let mut matches = Vec::new();
        while let Some(batch) = batches.try_next().await? {
            let ids = column::<StringArray>(&batch, "id")?;
            let texts = column::<StringArray>(&batch, "text")?;
            let timestamps = column::<TimestampMicrosecondArray>(&batch, "created_at")?;
            let sources = batch
                .column_by_name(SOURCE)
                .and_then(|array| array.as_any().downcast_ref::<StringArray>())
                .context("missing source column")?;
            let distances = column::<Float32Array>(&batch, "_distance")?;
            for index in 0..batch.num_rows() {
                let cosine_distance = distances.value(index);
                ensure!(cosine_distance.is_finite(), "invalid cosine distance");
                matches.push(Match {
                    id: ids.value(index).to_owned(),
                    text: texts.value(index).to_owned(),
                    created_at: DateTime::from_timestamp_micros(timestamps.value(index))
                        .context("invalid note creation time")?,
                    source: sources
                        .is_valid(index)
                        .then(|| sources.value(index).to_owned()),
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

    async fn forget(&self, source: &str) -> Result<u64> {
        let Some(table) = self.open_notes().await? else {
            return Ok(0);
        };
        index_sources(&table).await?;
        let result = table
            .delete(&format!("{SOURCE} = '{}'", sql_escape(source)))
            .await
            .context("delete notes by source")?;
        Ok(result.num_deleted_rows)
    }

    async fn forget_id(&self, id: &str) -> Result<u64> {
        let Some(table) = self.open_notes().await? else {
            return Ok(0);
        };
        let result = table
            .delete(&format!("id = '{}'", sql_escape(id)))
            .await
            .context("delete note by ID")?;
        Ok(result.num_deleted_rows)
    }

    async fn list(&self, source: Option<&str>, limit: usize) -> Result<Vec<Note>> {
        let Some(table) = self.open_notes().await? else {
            return Ok(Vec::new());
        };
        let mut query =
            table
                .query()
                .select(Select::columns(&["id", "text", "created_at", SOURCE]));
        if let Some(source) = source {
            query = query.only_if(format!("{SOURCE} = '{}'", sql_escape(source)));
        }
        let mut batches = query.execute().await.context("read notes")?;

        let mut notes = Vec::new();
        while let Some(batch) = batches.try_next().await? {
            let ids = column::<StringArray>(&batch, "id")?;
            let texts = column::<StringArray>(&batch, "text")?;
            let timestamps = column::<TimestampMicrosecondArray>(&batch, "created_at")?;
            let sources = batch
                .column_by_name(SOURCE)
                .and_then(|array| array.as_any().downcast_ref::<StringArray>())
                .context("missing source column")?;
            for index in 0..batch.num_rows() {
                notes.push(Note {
                    id: ids.value(index).to_owned(),
                    text: texts.value(index).to_owned(),
                    created_at: DateTime::from_timestamp_micros(timestamps.value(index))
                        .context("invalid note creation time")?,
                    source: sources
                        .is_valid(index)
                        .then(|| sources.value(index).to_owned()),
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
        "embedding_model = '{}' AND embedding_revision = '{}'",
        sql_escape(&model.name),
        sql_escape(&model.revision),
    )
}

/// Builds a one-row batch. The vector width comes from the embedding.
fn note_batch(note: &NewNote) -> Result<RecordBatch> {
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
    let schema = Schema::new(vec![
        Field::new("id", DataType::Utf8, false),
        Field::new("text", DataType::Utf8, false),
        Field::new("created_at", created_at.data_type().clone(), false),
        Field::new("embedding_model", DataType::Utf8, false),
        Field::new("embedding_revision", DataType::Utf8, false),
        Field::new(SOURCE, DataType::Utf8, true),
        Field::new(VECTOR, vector.data_type().clone(), false),
    ]);
    Ok(RecordBatch::try_new(
        Arc::new(schema),
        vec![
            Arc::new(StringArray::from(vec![note.id.as_str()])),
            Arc::new(StringArray::from(vec![note.text.as_str()])),
            Arc::new(created_at),
            Arc::new(StringArray::from(vec![embedding.model.name.as_str()])),
            Arc::new(StringArray::from(vec![embedding.model.revision.as_str()])),
            Arc::new(StringArray::from(vec![note.source.as_deref()])),
            Arc::new(vector),
        ],
    )?)
}

fn sql_escape(value: &str) -> String {
    value.replace('\'', "''")
}

fn column<'a, T: Array + 'static>(batch: &'a RecordBatch, name: &str) -> Result<&'a T> {
    let array = batch
        .column_by_name(name)
        .with_context(|| format!("missing {name} column"))?;
    let Some(column) = array.as_any().downcast_ref() else {
        bail!("unexpected data type in {name} column");
    };
    ensure!(array.null_count() == 0, "unexpected null in {name} column");
    Ok(column)
}
