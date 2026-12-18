//! The memory service and the types and traits that it uses.

mod projection;
mod service;
mod traits;
mod types;

pub use projection::Projection;
pub use service::{Memory, rerank};
pub use traits::{Embedder, NoteStore, Reranker};
pub use types::{
    Document, DocumentInfo, Embedding, Kind, Match, ModelId, NewNote, Note, NoteEdit, NoteFilter,
    NoteMetadata, Scope, SourceCount, StoredNote, l2_norm,
};
