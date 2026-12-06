//! The memory service and the types and traits that it uses.

mod service;
mod traits;
mod types;

pub use service::{Memory, rerank};
pub use traits::{Embedder, NoteStore, Reranker};
pub use types::{Embedding, Match, ModelId, NewNote, l2_norm};
