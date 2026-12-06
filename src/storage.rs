use std::{path::Path, sync::Arc};

use anyhow::{Context, Result, bail, ensure};
use arrow_array::{
    Array, FixedSizeListArray, Float32Array, RecordBatch, StringArray, TimestampMicrosecondArray,
};
use arrow_schema::{DataType, Field, Schema};
use chrono::{DateTime, Utc};
use futures::TryStreamExt;
use lancedb::{
    Connection, DistanceType, Error, Table,
    query::{ExecutableQuery, QueryBase, Select},
};
use serde::Serialize;
use uuid::Uuid;

use crate::models::{BGE_MODEL, BGE_REVISION, DIMENSIONS};

const TABLE: &str = "notes";
const VECTOR: &str = "vector";
const CANDIDATE_LIMIT: usize = 20;

#[derive(Serialize)]
pub struct Match {
    id: String,
    pub text: String,
    created_at: DateTime<Utc>,
    cosine_distance: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rerank_score: Option<f32>,
}

async fn connect(path: &Path) -> Result<Connection> {
    let absolute = std::path::absolute(path)?;
    let uri = absolute
        .to_str()
        .context("database path must be valid UTF-8")?;
    lancedb::connect(uri)
        .execute()
        .await
        .with_context(|| format!("open database at {}", absolute.display()))
}

pub async fn remember(path: &Path, text: &str, embedding: Vec<f32>) -> Result<String> {
    let id = Uuid::new_v4().to_string();
    let coordinates = Arc::new(Field::new("item", DataType::Float32, false));
    let vector = FixedSizeListArray::try_new(
        coordinates,
        DIMENSIONS as i32,
        Arc::new(Float32Array::from(embedding)),
        None,
    )?;
    let created_at =
        TimestampMicrosecondArray::from(vec![Utc::now().timestamp_micros()]).with_timezone("UTC");
    let schema = Schema::new(vec![
        Field::new("id", DataType::Utf8, false),
        Field::new("text", DataType::Utf8, false),
        Field::new("created_at", created_at.data_type().clone(), false),
        Field::new("embedding_model", DataType::Utf8, false),
        Field::new("embedding_revision", DataType::Utf8, false),
        Field::new(VECTOR, vector.data_type().clone(), false),
    ]);
    let row = RecordBatch::try_new(
        Arc::new(schema),
        vec![
            Arc::new(StringArray::from(vec![id.as_str()])),
            Arc::new(StringArray::from(vec![text])),
            Arc::new(created_at),
            Arc::new(StringArray::from(vec![BGE_MODEL])),
            Arc::new(StringArray::from(vec![BGE_REVISION])),
            Arc::new(vector),
        ],
    )?;
    let db = connect(path).await?;
    let table = match db.open_table(TABLE).execute().await {
        Ok(table) => table,
        Err(Error::TableNotFound { .. }) => {
            match db.create_table(TABLE, row.clone()).execute().await {
                Ok(_) => return Ok(id),
                Err(Error::TableAlreadyExists { .. }) => db.open_table(TABLE).execute().await?,
                Err(error) => return Err(error).context("create notes table"),
            }
        }
        Err(error) => return Err(error).context("open notes table"),
    };
    table.add(row).execute().await.context("append note")?;
    Ok(id)
}

pub async fn open_notes(path: &Path) -> Result<Option<Table>> {
    if !path.try_exists()? {
        return Ok(None);
    }
    let db = connect(path).await?;
    match db.open_table(TABLE).execute().await {
        Ok(table) => Ok(Some(table)),
        Err(Error::TableNotFound { .. }) => Ok(None),
        Err(error) => Err(error).context("open notes table"),
    }
}

pub async fn candidates(table: &Table, embedding: &[f32]) -> Result<Vec<Match>> {
    // Only compare vectors from the model that embedded the query.
    let model_filter =
        format!("embedding_model = '{BGE_MODEL}' AND embedding_revision = '{BGE_REVISION}'");
    let mut batches = table
        .query()
        .nearest_to(embedding)?
        .column(VECTOR)
        .distance_type(DistanceType::Cosine)
        .bypass_vector_index()
        .only_if(model_filter)
        .select(Select::columns(&["id", "text", "created_at"]))
        .limit(CANDIDATE_LIMIT)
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
            let created_at = DateTime::from_timestamp_micros(timestamps.value(index))
                .context("invalid note creation time")?;
            matches.push(Match {
                id: ids.value(index).to_owned(),
                text: texts.value(index).to_owned(),
                created_at,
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
