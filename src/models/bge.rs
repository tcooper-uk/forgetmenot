use anyhow::{Context, Error, Result, ensure};
use candle_core::{DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::bert::{BertModel, Config};
use tokenizers::Tokenizer;

use super::load_tokenizer;
use crate::memory::{Embedder, Embedding, ModelId, l2_norm};

const DIMENSIONS: usize = 384;
const TOKEN_LIMIT: usize = 512;
const QUERY_INSTRUCTION: &str = "Represent this sentence for searching relevant passages: ";

const CONFIG: &[u8] = include_bytes!("../../.assets/bge/config.json");
const TOKENIZER: &[u8] = include_bytes!("../../.assets/bge/tokenizer.json");
const WEIGHTS: &[u8] = include_bytes!("../../.assets/bge/model.safetensors");

/// BGE small English v1.5, which runs on Candle.
pub struct Bge {
    model: BertModel,
    tokenizer: Tokenizer,
    id: ModelId,
}

impl Bge {
    pub fn load() -> Result<Self> {
        let config: Config = serde_json::from_slice(CONFIG).context("read BGE configuration")?;
        let weights = VarBuilder::from_slice_safetensors(WEIGHTS, DType::F32, &Device::Cpu)
            .context("open embedded BGE weights")?;
        Ok(Self {
            model: BertModel::load(weights, &config).context("load BGE")?,
            tokenizer: load_tokenizer(TOKENIZER, None)?,
            id: ModelId {
                name: env!("BGE_MODEL").to_owned(),
                revision: env!("BGE_REVISION").to_owned(),
            },
        })
    }

    /// Embeds `instruction` followed by `text`. `kind` names the input in errors.
    fn embed(&self, kind: &str, instruction: &str, text: &str) -> Result<Embedding> {
        ensure!(!text.trim().is_empty(), "{kind} cannot be empty");
        let encoding = self
            .tokenizer
            .encode(format!("{instruction}{text}"), true)
            .map_err(Error::msg)?;
        ensure!(
            encoding.len() <= TOKEN_LIMIT,
            "{kind} needs {} tokens including model formatting. BGE accepts at most {TOKEN_LIMIT}",
            encoding.len()
        );

        let shape = (1, encoding.len());
        let ids = Tensor::from_slice(encoding.get_ids(), shape, &Device::Cpu)?;
        let types = Tensor::from_slice(encoding.get_type_ids(), shape, &Device::Cpu)?;
        let mask = Tensor::from_slice(encoding.get_attention_mask(), shape, &Device::Cpu)?;
        let hidden = self.model.forward(&ids, &types, Some(&mask))?;
        // BGE pools the first token, the classification token.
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
        Ok(Embedding {
            model: self.id.clone(),
            vector,
        })
    }
}

impl Embedder for Bge {
    fn model(&self) -> &ModelId {
        &self.id
    }

    fn embed_note(&self, text: &str) -> Result<Embedding> {
        self.embed("note", "", text)
    }

    fn embed_query(&self, text: &str) -> Result<Embedding> {
        self.embed("query", QUERY_INSTRUCTION, text)
    }
}
