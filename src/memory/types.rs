use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Names the model and revision that produced an embedding.
///
/// Vectors from different models are not comparable, so a store keeps this
/// identity with each note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelId {
    pub name: String,
    pub revision: String,
}

pub struct Embedding {
    pub model: ModelId,
    pub vector: Vec<f32>,
}

impl Embedding {
    pub fn l2_norm(&self) -> f32 {
        l2_norm(&self.vector)
    }

    pub fn dot(&self, other: &Self) -> f32 {
        self.vector
            .iter()
            .zip(&other.vector)
            .map(|(a, b)| a * b)
            .sum()
    }
}

pub fn l2_norm(vector: &[f32]) -> f32 {
    vector.iter().map(|value| value * value).sum::<f32>().sqrt()
}

pub struct NewNote {
    pub id: String,
    pub text: String,
    pub created_at: DateTime<Utc>,
    pub metadata: NoteMetadata,
    pub embedding: Embedding,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Scope {
    Global,
    Project { id: String },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Decision,
    Workflow,
    Preference,
    Handoff,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Decision => "decision",
            Self::Workflow => "workflow",
            Self::Preference => "preference",
            Self::Handoff => "handoff",
        }
    }
}

impl std::str::FromStr for Kind {
    type Err = serde_json::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        serde_json::from_value(serde_json::Value::String(value.into()))
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct NoteMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<Scope>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<Kind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work_item: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_revision: Option<u64>,
}

#[derive(Default)]
pub struct NoteFilter {
    pub scope: Option<Scope>,
    pub include_global: bool,
    pub kind: Option<Kind>,
    pub work_item: Option<String>,
    pub source: Option<String>,
}

/// The outer option selects a field to edit. The inner option sets or clears it.
#[derive(Default)]
pub struct NoteEdit {
    pub source: Option<Option<String>>,
    pub scope: Option<Option<Scope>>,
    pub kind: Option<Option<Kind>>,
    pub work_item: Option<Option<String>>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DocumentInfo {
    pub id: String,
    pub uri: String,
    pub title: String,
    pub scope: Scope,
    pub revision: u64,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct Document {
    #[serde(flatten)]
    pub info: DocumentInfo,
    pub markdown: String,
}

/// A saved note with its embedding.
pub struct StoredNote {
    pub id: String,
    pub text: String,
    pub created_at: DateTime<Utc>,
    pub vector: Vec<f32>,
}

/// A saved note without its embedding.
#[derive(Serialize)]
pub struct Note {
    pub id: String,
    pub text: String,
    pub created_at: DateTime<Utc>,
    #[serde(flatten)]
    pub metadata: NoteMetadata,
}

/// A source and the number of notes saved with it.
#[derive(Serialize)]
pub struct SourceCount {
    pub source: String,
    pub notes: u64,
}

/// A note that a search returned.
#[derive(Serialize)]
pub struct Match {
    pub id: String,
    pub text: String,
    pub created_at: DateTime<Utc>,
    #[serde(flatten)]
    pub metadata: NoteMetadata,
    /// Cosine distance from the query. A lower value means a closer match.
    pub cosine_distance: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rerank_score: Option<f32>,
}
