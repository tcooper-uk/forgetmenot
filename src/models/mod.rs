//! Embedded model implementations.

mod bge;
mod gte_rerank;

pub use bge::Bge;
pub use gte_rerank::GteRerank;

use anyhow::{Error, Result};
use tokenizers::{Tokenizer, TruncationParams};

/// Loads a tokenizer without padding and with the given truncation.
fn load_tokenizer(bytes: &[u8], truncation: Option<TruncationParams>) -> Result<Tokenizer> {
    let mut tokenizer = Tokenizer::from_bytes(bytes).map_err(Error::msg)?;
    tokenizer.with_padding(None);
    tokenizer.with_truncation(truncation).map_err(Error::msg)?;
    Ok(tokenizer)
}
