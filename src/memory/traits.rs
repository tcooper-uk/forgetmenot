//! The points where an implementation can change: the embedding model, the
//! reranking model, and the note store.

use anyhow::Result;

use super::{
    Embedding, Match, ModelId, NewNote, Note, NoteEdit, NoteFilter, Scope, SourceCount, StoredNote,
};

/// Turns text into vectors that are comparable by cosine distance.
pub trait Embedder {
    fn model(&self) -> &ModelId;
    fn embed_note(&self, text: &str) -> Result<Embedding>;
    fn embed_query(&self, text: &str) -> Result<Embedding>;
}

/// Scores how well a note answers a query. A higher score is more relevant.
pub trait Reranker {
    fn score(&mut self, query: &str, note: &str) -> Result<f32>;
}

pub trait NoteStore {
    async fn add(&self, note: NewNote) -> Result<()>;

    /// Returns up to `limit` notes nearest to the query, closest first.
    /// The result only includes notes that the query's model embedded.
    async fn nearest(
        &self,
        query: &Embedding,
        filter: &NoteFilter,
        limit: usize,
    ) -> Result<Vec<Match>>;

    /// Deletes every note saved with this source and returns how many it removed.
    async fn forget(&self, source: &str, scope: Option<&Scope>) -> Result<u64>;

    /// Deletes the note with this ID and returns how many it removed, 0 or 1.
    async fn forget_id(&self, id: &str) -> Result<u64>;

    /// Returns up to `limit` notes, newest first. With a source, the result
    /// only includes notes saved with that source. Any model may have embedded them.
    async fn list(&self, filter: &NoteFilter, limit: usize) -> Result<Vec<Note>>;

    /// Updates the note's metadata while keeping its ID, text and embedding.
    async fn edit(&self, id: &str, edit: NoteEdit) -> Result<u64>;

    /// Returns each distinct source with its note count, sorted by source.
    /// Notes with no source are not counted.
    async fn sources(&self) -> Result<Vec<SourceCount>>;

    /// Returns every note that the model embedded, oldest first.
    async fn all(&self, model: &ModelId) -> Result<Vec<StoredNote>>;
}
