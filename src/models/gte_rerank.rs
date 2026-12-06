use std::thread;

use anyhow::{Context, Error, Result, anyhow};
use ort::{session::Session, value::Tensor};
use serde::Deserialize;
use tokenizers::{Tokenizer, TruncationParams};

use super::load_tokenizer;
use crate::memory::Reranker;

const MAX_THREADS: usize = 4;

const CONFIG: &[u8] = include_bytes!("../../.assets/rerankers/gte-int8/config.json");
const TOKENIZER: &[u8] = include_bytes!("../../.assets/rerankers/gte-int8/tokenizer.json");
const GRAPH: &[u8] = include_bytes!("../../.assets/rerankers/gte-int8/model.onnx");

#[derive(Deserialize)]
struct Config {
    max_position_embeddings: usize,
}

/// GTE ModernBERT Base INT8, which runs on ONNX Runtime.
pub struct GteRerank {
    tokenizer: Tokenizer,
    session: Session,
}

impl GteRerank {
    pub fn load() -> Result<Self> {
        let config: Config = serde_json::from_slice(CONFIG).context("read GTE configuration")?;
        let tokenizer = load_tokenizer(
            TOKENIZER,
            Some(TruncationParams {
                max_length: config.max_position_embeddings,
                ..Default::default()
            }),
        )?;

        let environment = ort::init()
            .with_telemetry(false)
            .build()
            .context("initialize ONNX Runtime")?;
        let threads =
            thread::available_parallelism().map_or(1, |count| count.get().min(MAX_THREADS));
        let session = Session::builder(&environment)?
            .with_intra_threads(threads)
            .map_err(ort::Error::<()>::from)?
            .commit_from_memory(GRAPH)
            .context("load embedded GTE ONNX model")?;

        Ok(Self { tokenizer, session })
    }
}

impl Reranker for GteRerank {
    fn score(&mut self, query: &str, note: &str) -> Result<f32> {
        let pair = self
            .tokenizer
            .encode((query, note), true)
            .map_err(Error::msg)?;
        let shape = [1, pair.len()];
        let widen = |values: &[u32]| values.iter().copied().map(i64::from).collect::<Vec<_>>();
        let outputs = self.session.run(ort::inputs! {
            "input_ids" => Tensor::from_array((shape, widen(pair.get_ids())))?,
            "attention_mask" => Tensor::from_array((shape, widen(pair.get_attention_mask())))?,
        })?;
        let (_, logits) = outputs
            .get("logits")
            .context("GTE did not return logits")?
            .try_extract_tensor::<f32>()?;
        match logits {
            [score] if score.is_finite() => Ok(*score),
            _ => Err(anyhow!("GTE did not return one finite score")),
        }
    }
}
