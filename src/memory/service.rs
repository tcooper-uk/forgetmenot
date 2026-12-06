use anyhow::Result;
use chrono::Utc;
use uuid::Uuid;

use super::{Embedder, Match, NewNote, NoteStore, Reranker};

/// The number of nearest notes that reranking considers.
const CANDIDATE_LIMIT: usize = 20;

/// Saves notes and finds them again. The embedder and store can change.
pub struct Memory<E, S> {
    embedder: E,
    store: S,
}

impl<E: Embedder, S: NoteStore> Memory<E, S> {
    pub fn new(embedder: E, store: S) -> Self {
        Self { embedder, store }
    }

    /// Saves the note and returns its ID.
    pub async fn remember(&self, text: &str) -> Result<String> {
        let embedding = self.embedder.embed_note(text)?;
        let id = Uuid::new_v4().to_string();
        self.store
            .add(NewNote {
                id: id.clone(),
                text: text.to_owned(),
                created_at: Utc::now(),
                embedding,
            })
            .await?;
        Ok(id)
    }

    /// Returns the nearest candidates, closest first.
    pub async fn recall(&self, query: &str) -> Result<Vec<Match>> {
        let embedding = self.embedder.embed_query(query)?;
        self.store.nearest(&embedding, CANDIDATE_LIMIT).await
    }
}

/// Scores each match against the query and orders them by descending score.
pub fn rerank(reranker: &mut impl Reranker, query: &str, matches: &mut Vec<Match>) -> Result<()> {
    let mut scored = std::mem::take(matches)
        .into_iter()
        .map(|candidate| Ok((reranker.score(query, &candidate.text)?, candidate)))
        .collect::<Result<Vec<_>>>()?;
    // A stable sort preserves cosine order when the logits tie.
    scored.sort_by(|left, right| right.0.total_cmp(&left.0));
    matches.extend(scored.into_iter().map(|(score, mut candidate)| {
        candidate.rerank_score = Some(score);
        candidate
    }));
    Ok(())
}
