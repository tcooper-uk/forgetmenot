use anyhow::{Result, ensure};
use serde::Serialize;

use crate::memory::{Embedder, Reranker};

const QUERY: &str = "Where should we go for a quiet coffee?";
const RELEVANT: &str = "The user dislikes busy cafés and prefers quiet places for coffee.";
const IRRELEVANT: &str = "The release profile uses stripped debug symbols.";

#[derive(Serialize)]
pub struct ModelCheck {
    dimensions: usize,
    l2_norm: f32,
    relevant_cosine: f32,
    irrelevant_cosine: f32,
    relevant_logit: f32,
    irrelevant_logit: f32,
}

/// Checks that both models rank a relevant note above an irrelevant note.
///
/// The check drops the embedder before it loads the reranker, so the two
/// models are never in memory together.
pub fn run<E: Embedder, R: Reranker>(
    embedder: E,
    load_reranker: impl FnOnce() -> Result<R>,
) -> Result<ModelCheck> {
    let query = embedder.embed_query(QUERY)?;
    let norm = query.l2_norm();
    ensure!(
        query.vector.iter().all(|value| value.is_finite()) && (norm - 1.0).abs() < 1e-5,
        "embedder did not produce a finite unit vector"
    );
    let relevant_cosine = query.dot(&embedder.embed_note(RELEVANT)?);
    let irrelevant_cosine = query.dot(&embedder.embed_note(IRRELEVANT)?);
    ensure!(
        relevant_cosine > irrelevant_cosine,
        "embedder relevance check failed"
    );
    drop(embedder);

    let mut reranker = load_reranker()?;
    let relevant_logit = reranker.score(QUERY, RELEVANT)?;
    let irrelevant_logit = reranker.score(QUERY, IRRELEVANT)?;
    ensure!(
        relevant_logit > irrelevant_logit,
        "reranker relevance check failed"
    );

    Ok(ModelCheck {
        dimensions: query.vector.len(),
        l2_norm: norm,
        relevant_cosine,
        irrelevant_cosine,
        relevant_logit,
        irrelevant_logit,
    })
}
