use std::thread;

use anyhow::{Context, Result, anyhow, ensure};
use candle_core::{DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::bert::{BertModel, Config};
use ort::{session::Session, value::Tensor as OrtTensor};
use serde::Serialize;
use tokenizers::{Encoding, Tokenizer, TruncationParams};

pub const DIMENSIONS: usize = 384;
pub const BGE_MODEL: &str = env!("BGE_MODEL");
pub const BGE_REVISION: &str = env!("BGE_REVISION");

const BGE_LIMIT: usize = 512;
const RERANK_LIMIT: usize = 8192;
const QUERY_INSTRUCTION: &str = "Represent this sentence for searching relevant passages: ";

const BGE_CONFIG: &[u8] = include_bytes!("../.assets/bge/config.json");
const BGE_TOKENIZER: &[u8] = include_bytes!("../.assets/bge/tokenizer.json");
const BGE_WEIGHTS: &[u8] = include_bytes!("../.assets/bge/model.safetensors");
const RERANK_TOKENIZER: &[u8] = include_bytes!("../.assets/reranker/tokenizer.json");
const RERANK_GRAPH: &[u8] = include_bytes!("../.assets/reranker/model.onnx");

pub enum Input<'a> {
    Note(&'a str),
    Query(&'a str),
}

impl Input<'_> {
    pub fn encode(self) -> Result<Encoding> {
        let (kind, text) = match self {
            Self::Note(text) => ("note", text),
            Self::Query(text) => ("query", text),
        };
        ensure!(!text.trim().is_empty(), "{kind} cannot be empty");

        let mut tokenizer = Tokenizer::from_bytes(BGE_TOKENIZER).map_err(anyhow::Error::msg)?;
        tokenizer.with_padding(None);
        tokenizer
            .with_truncation(None)
            .map_err(anyhow::Error::msg)?;
        let encoding = match self {
            Self::Note(text) => tokenizer.encode(text, true),
            Self::Query(text) => tokenizer.encode(format!("{QUERY_INSTRUCTION}{text}"), true),
        }
        .map_err(anyhow::Error::msg)?;

        ensure!(
            encoding.len() <= BGE_LIMIT,
            "{kind} needs {} tokens including model formatting. BGE accepts at most {BGE_LIMIT}",
            encoding.len()
        );
        Ok(encoding)
    }
}

pub struct Embedder(BertModel);

impl Embedder {
    pub fn load() -> Result<Self> {
        let config: Config =
            serde_json::from_slice(BGE_CONFIG).context("read BGE configuration")?;
        let weights = VarBuilder::from_slice_safetensors(BGE_WEIGHTS, DType::F32, &Device::Cpu)
            .context("open embedded BGE weights")?;
        let model = BertModel::load(weights, &config).context("load BGE")?;
        Ok(Self(model))
    }

    pub fn embed(&self, encoding: &Encoding) -> Result<Vec<f32>> {
        let shape = (1, encoding.len());
        let ids = Tensor::from_slice(encoding.get_ids(), shape, &Device::Cpu)?;
        let types = Tensor::from_slice(encoding.get_type_ids(), shape, &Device::Cpu)?;
        let mask = Tensor::from_slice(encoding.get_attention_mask(), shape, &Device::Cpu)?;
        let hidden = self.0.forward(&ids, &types, Some(&mask))?;
        let mut vector = hidden.get(0)?.get(0)?.to_vec1::<f32>()?;

        ensure!(
            vector.len() == DIMENSIONS,
            "unexpected BGE vector dimension"
        );
        let norm = l2_norm(&vector);
        ensure!(norm.is_finite() && norm > 0.0, "invalid BGE vector norm");
        for value in &mut vector {
            *value /= norm;
        }
        Ok(vector)
    }
}

fn l2_norm(vector: &[f32]) -> f32 {
    vector.iter().map(|value| value * value).sum::<f32>().sqrt()
}

pub struct Reranker {
    tokenizer: Tokenizer,
    session: Session,
}

impl Reranker {
    pub fn load() -> Result<Self> {
        let mut tokenizer = Tokenizer::from_bytes(RERANK_TOKENIZER).map_err(anyhow::Error::msg)?;
        tokenizer.with_padding(None);
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: RERANK_LIMIT,
                ..Default::default()
            }))
            .map_err(anyhow::Error::msg)?;

        let environment = ort::init()
            .with_telemetry(false)
            .build()
            .context("initialize ONNX Runtime")?;
        let threads = thread::available_parallelism().map_or(1, |count| count.get().min(4));
        let session = Session::builder(&environment)?
            .with_intra_threads(threads)
            .map_err(ort::Error::<()>::from)?
            .commit_from_memory(RERANK_GRAPH)
            .context("load embedded hs-rerank-1 ONNX model")?;

        Ok(Self { tokenizer, session })
    }

    pub fn score(&mut self, query: &str, note: &str) -> Result<f32> {
        let pair = self
            .tokenizer
            .encode((query, note), true)
            .map_err(anyhow::Error::msg)?;
        let shape = [1, pair.len()];
        let ids = pair
            .get_ids()
            .iter()
            .copied()
            .map(i64::from)
            .collect::<Vec<_>>();
        let mask = pair
            .get_attention_mask()
            .iter()
            .copied()
            .map(i64::from)
            .collect::<Vec<_>>();
        let outputs = self.session.run(ort::inputs! {
            "input_ids" => OrtTensor::from_array((shape, ids))?,
            "attention_mask" => OrtTensor::from_array((shape, mask))?,
        })?;
        let (_, logits) = outputs
            .get("logits")
            .context("hs-rerank-1 did not return logits")?
            .try_extract_tensor::<f32>()?;
        match logits {
            [score] if score.is_finite() => Ok(*score),
            _ => Err(anyhow!("hs-rerank-1 did not return one finite score")),
        }
    }
}

#[derive(Serialize)]
pub struct ModelCheck {
    dimensions: usize,
    l2_norm: f32,
    relevant_cosine: f32,
    irrelevant_cosine: f32,
    relevant_logit: f32,
    irrelevant_logit: f32,
}

pub fn check() -> Result<ModelCheck> {
    let query = "Where should we go for a quiet coffee?";
    let relevant = "The user dislikes busy cafés and prefers quiet places for coffee.";
    let irrelevant = "The release profile uses stripped debug symbols.";
    let embedder = Embedder::load()?;
    let query_vector = embedder.embed(&Input::Query(query).encode()?)?;
    let norm = l2_norm(&query_vector);
    ensure!(
        query_vector.iter().all(|value| value.is_finite()) && (norm - 1.0).abs() < 1e-5,
        "BGE did not produce a finite unit vector"
    );
    let similarity = |text| -> Result<f32> {
        let vector = embedder.embed(&Input::Note(text).encode()?)?;
        Ok(query_vector.iter().zip(vector).map(|(a, b)| a * b).sum())
    };
    let relevant_cosine = similarity(relevant)?;
    let irrelevant_cosine = similarity(irrelevant)?;
    ensure!(
        relevant_cosine > irrelevant_cosine,
        "BGE relevance check failed"
    );
    drop(embedder);

    let mut reranker = Reranker::load()?;
    let relevant_logit = reranker.score(query, relevant)?;
    let irrelevant_logit = reranker.score(query, irrelevant)?;
    ensure!(
        relevant_logit > irrelevant_logit,
        "reranker relevance check failed"
    );

    Ok(ModelCheck {
        dimensions: query_vector.len(),
        l2_norm: norm,
        relevant_cosine,
        irrelevant_cosine,
        relevant_logit,
        irrelevant_logit,
    })
}
