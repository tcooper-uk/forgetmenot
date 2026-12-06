//! A note store that keeps notes in an embedded LanceDB database.

use std::{path::PathBuf, sync::Arc};

use anyhow::{Context, Result, bail, ensure};
use arrow_array::{
    Array, FixedSizeListArray, Float32Array, RecordBatch, StringArray, TimestampMicrosecondArray,
};
use arrow_schema::{DataType, Field, Schema};
use chrono::DateTime;
use futures::TryStreamExt;
use lancedb::{
    Connection, DistanceType, Error, Table,
    query::{ExecutableQuery, QueryBase, Select},
};

use crate::memory::{Embedding, Match, NewNote, NoteStore};

const TABLE: &str = "notes";
const VECTOR: &str = "vector";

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
        let model_filter = format!(
            "embedding_model = '{}' AND embedding_revision = '{}'",
            sql_escape(&query.model.name),
            sql_escape(&query.model.revision),
        );
        let mut batches = table
            .query()
            .nearest_to(query.vector.as_slice())?
            .column(VECTOR)
            .distance_type(DistanceType::Cosine)
            .bypass_vector_index()
            .only_if(model_filter)
            .select(Select::columns(&["id", "text", "created_at"]))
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
