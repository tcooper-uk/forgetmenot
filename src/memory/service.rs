use std::collections::HashSet;

use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

use super::{
    Embedder, Embedding, Match, NewNote, NoteFilter, NoteMetadata, NoteStore, Projection, Reranker,
    l2_norm,
};

/// The number of nearest notes that each note links to on the map.
const LINKS_PER_NOTE: usize = 3;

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

    /// Saves the note and returns its ID. The source says where the text came from.
    pub async fn remember(&self, text: &str, metadata: NoteMetadata) -> Result<String> {
        let note = self.prepare_note(text, metadata)?;
        let id = note.id.clone();
        self.store.add(note).await?;
        Ok(id)
    }

    pub fn prepare_note(&self, text: &str, metadata: NoteMetadata) -> Result<NewNote> {
        Ok(NewNote {
            id: Uuid::new_v4().to_string(),
            text: text.to_owned(),
            created_at: Utc::now(),
            metadata,
            embedding: self.embedder.embed_note(text)?,
        })
    }

    /// Returns the nearest candidates, closest first.
    pub async fn recall(&self, query: &str, filter: &NoteFilter) -> Result<Vec<Match>> {
        self.store
            .nearest(&self.embed_query(query)?, filter, CANDIDATE_LIMIT)
            .await
    }

    pub fn embed_query(&self, query: &str) -> Result<Embedding> {
        self.embedder.embed_query(query)
    }

    /// Returns the notes nearest to an embedding, closest first.
    pub async fn nearest(&self, query: &Embedding) -> Result<Vec<Match>> {
        self.store
            .nearest(query, &NoteFilter::default(), CANDIDATE_LIMIT)
            .await
    }

    /// Places every note in a plane, with similar notes close together.
    pub async fn map(&self) -> Result<NoteMap> {
        let notes = self.store.all(self.embedder.model()).await?;
        let vectors: Vec<&[f32]> = notes.iter().map(|note| note.vector.as_slice()).collect();
        let projection = Projection::fit(&vectors);
        let points = notes
            .iter()
            .map(|note| MapPoint {
                id: note.id.clone(),
                text: note.text.clone(),
                created_at: note.created_at,
                position: projection.apply(&note.vector),
            })
            .collect();
        Ok(NoteMap {
            edges: nearest_links(
                &notes
                    .iter()
                    .map(|note| note.vector.as_slice())
                    .collect::<Vec<_>>(),
            ),
            points,
            projection,
        })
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

/// The position of each note in a plane.
#[derive(Serialize)]
pub struct NoteMap {
    pub points: Vec<MapPoint>,
    /// Links between notes that are close in meaning. The map hides these
    /// distances, because the plane keeps only two directions.
    pub edges: Vec<Edge>,
    #[serde(skip)]
    pub projection: Projection,
}

#[derive(Serialize)]
pub struct MapPoint {
    pub id: String,
    pub text: String,
    pub created_at: DateTime<Utc>,
    pub position: [f32; 2],
}

/// A link between two points. The numbers index `NoteMap::points`.
#[derive(Serialize)]
pub struct Edge {
    pub source: usize,
    pub target: usize,
    /// Cosine similarity. A higher value means a closer match.
    pub similarity: f32,
}

/// Links each vector to its nearest neighbours. A pair appears once.
fn nearest_links(vectors: &[&[f32]]) -> Vec<Edge> {
    let norms: Vec<f32> = vectors.iter().map(|vector| l2_norm(vector)).collect();
    let mut edges: Vec<Edge> = Vec::new();
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    for (source, vector) in vectors.iter().enumerate() {
        let mut scored: Vec<(usize, f32)> = (0..vectors.len())
            .filter(|&target| target != source)
            .map(|target| {
                let dot: f32 = vector.iter().zip(vectors[target]).map(|(a, b)| a * b).sum();
                (target, dot / (norms[source] * norms[target]))
            })
            .filter(|(_, similarity)| similarity.is_finite())
            .collect();
        scored.sort_by(|left, right| right.1.total_cmp(&left.1));
        for (target, similarity) in scored.into_iter().take(LINKS_PER_NOTE) {
            let (source, target) = (source.min(target), source.max(target));
            if seen.insert((source, target)) {
                edges.push(Edge {
                    source,
                    target,
                    similarity,
                });
            }
        }
    }
    edges
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::{ModelId, Note, NoteEdit, Scope, SourceCount, StoredNote};

    struct FixedStore(Vec<Vec<f32>>);

    impl NoteStore for FixedStore {
        async fn add(&self, _: NewNote) -> Result<()> {
            unreachable!()
        }

        async fn nearest(&self, _: &Embedding, _: &NoteFilter, _: usize) -> Result<Vec<Match>> {
            unreachable!()
        }

        async fn forget(&self, _: &str, _: Option<&Scope>) -> Result<u64> {
            unreachable!()
        }

        async fn forget_id(&self, _: &str) -> Result<u64> {
            unreachable!()
        }

        async fn list(&self, _: &NoteFilter, _: usize) -> Result<Vec<Note>> {
            unreachable!()
        }

        async fn edit(&self, _: &str, _: NoteEdit) -> Result<u64> {
            unreachable!()
        }

        async fn sources(&self) -> Result<Vec<SourceCount>> {
            unreachable!()
        }

        async fn all(&self, _: &ModelId) -> Result<Vec<StoredNote>> {
            Ok(self
                .0
                .iter()
                .enumerate()
                .map(|(index, vector)| StoredNote {
                    id: index.to_string(),
                    text: format!("note {index}"),
                    created_at: DateTime::UNIX_EPOCH,
                    vector: vector.clone(),
                })
                .collect())
        }
    }

    struct NoEmbedder(ModelId);

    impl Embedder for NoEmbedder {
        fn model(&self) -> &ModelId {
            &self.0
        }

        fn embed_note(&self, _: &str) -> Result<Embedding> {
            unreachable!()
        }

        fn embed_query(&self, _: &str) -> Result<Embedding> {
            unreachable!()
        }
    }

    fn memory(vectors: Vec<Vec<f32>>) -> Memory<NoEmbedder, FixedStore> {
        let model = ModelId {
            name: "test".to_owned(),
            revision: "1".to_owned(),
        };
        Memory::new(NoEmbedder(model), FixedStore(vectors))
    }

    #[test]
    fn links_have_no_self_links_or_duplicates() {
        let vectors: Vec<Vec<f32>> = (0..6)
            .map(|i| vec![(i as f32).cos(), (i as f32).sin(), 1.0])
            .collect();
        let views: Vec<&[f32]> = vectors.iter().map(Vec::as_slice).collect();
        let edges = nearest_links(&views);
        let mut pairs = HashSet::new();
        for edge in &edges {
            assert!(edge.source < edge.target);
            assert!(pairs.insert((edge.source, edge.target)));
        }
        // Every note links to at least its nearest neighbours.
        assert!(edges.len() >= vectors.len() * LINKS_PER_NOTE / 2);
    }

    #[test]
    fn links_prefer_the_closest_notes() {
        let vectors = [
            vec![1.0, 0.0],
            vec![0.99, 0.1],
            vec![0.0, 1.0],
            vec![0.1, 0.99],
        ];
        let views: Vec<&[f32]> = vectors.iter().map(Vec::as_slice).collect();
        let edges = nearest_links(&views);
        let strongest = |a: usize, b: usize| {
            edges
                .iter()
                .find(|edge| (edge.source, edge.target) == (a, b))
                .map(|edge| edge.similarity)
                .unwrap()
        };
        assert!(strongest(0, 1) > 0.99);
        assert!(strongest(2, 3) > 0.99);
        assert!(strongest(0, 1) > strongest(0, 2));
    }

    #[test]
    fn links_ignore_zero_vectors() {
        let vectors = [vec![0.0, 0.0], vec![1.0, 0.0], vec![0.0, 1.0]];
        let views: Vec<&[f32]> = vectors.iter().map(Vec::as_slice).collect();
        assert!(
            nearest_links(&views)
                .iter()
                .all(|edge| edge.similarity.is_finite() && edge.source != 0 && edge.target != 0)
        );
    }

    #[tokio::test]
    async fn an_empty_store_gives_an_empty_map() {
        let map = memory(Vec::new()).map().await.unwrap();
        assert!(map.points.is_empty() && map.edges.is_empty());
    }

    #[tokio::test]
    async fn the_map_has_a_point_for_each_note() {
        let map = memory(vec![vec![1.0, 0.0], vec![0.0, 1.0], vec![1.0, 1.0]])
            .map()
            .await
            .unwrap();
        assert_eq!(map.points.len(), 3);
        assert!(
            map.points
                .iter()
                .all(|p| p.position.iter().all(|v| v.is_finite()))
        );
        assert!(map.edges.iter().all(|e| e.source < 3 && e.target < 3));
    }
}
