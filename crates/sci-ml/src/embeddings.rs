//! Precomputed encoder embeddings for G3 vector search.
//!
//! The pinned encoder (CodeRankEmbed, see `ml/`) runs outside the Rust engine.
//! Its 768D outputs are exchanged as JSON Lines, keyed by the BLAKE3 digest of
//! the exact UTF-8 source text that was encoded:
//!
//! ```text
//! {"format":"sci-embeddings/1","encoder_sha256":"<64 hex>","dim":768}
//! {"digest":"<blake3 hex of the source text>","embedding":[768 finite floats]}
//! ...
//! ```
//!
//! The header must name the encoder pinned by `calibration.json`; a store for
//! another encoder is rejected. The engine never invents a vector: text
//! without a stored embedding is simply absent from G3.
//!
//! For long texts, an optional header field `token_boundaries` maps the
//! full text digest to UTF-8 byte offsets from the pinned tokenizer (including
//! zero and the final length). Window records use the ordinary text digest.
//! Never approximate tokenizer positions by splitting bytes or whitespace.

use crate::config::{is_sha256_hex, EMBEDDING_DIM};
use crate::error::ModelError;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

pub const EMBEDDINGS_FORMAT: &str = "sci-embeddings/1";
/// Upper bound on the size of an embeddings file.
pub const EMBEDDINGS_LIMIT_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    format: String,
    encoder_sha256: String,
    dim: usize,
    #[serde(default)]
    token_boundaries: BTreeMap<String, Vec<usize>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    digest: String,
    embedding: Vec<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EmbeddingStore {
    pub encoder_sha256: String,
    token_boundaries: BTreeMap<String, Vec<usize>>,
    vectors: BTreeMap<String, Vec<f32>>,
}

impl EmbeddingStore {
    /// Digest that keys the embedding of `text`.
    pub fn text_digest(text: &str) -> String {
        blake3::hash(text.as_bytes()).to_hex().to_string()
    }

    pub fn load(path: &Path) -> Result<Self, ModelError> {
        let meta = std::fs::metadata(path)
            .map_err(|error| ModelError::Unavailable(format!("{}: {error}", path.display())))?;
        if !meta.is_file() || meta.len() > EMBEDDINGS_LIMIT_BYTES {
            return Err(ModelError::BudgetExceeded(format!(
                "{} must be a regular file of at most {EMBEDDINGS_LIMIT_BYTES} bytes",
                path.display()
            )));
        }
        let text = std::fs::read_to_string(path)
            .map_err(|error| ModelError::Unavailable(format!("{}: {error}", path.display())))?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Self, ModelError> {
        let invalid = |line: usize, reason: String| {
            ModelError::IndexCorrupt(format!("embeddings line {}: {reason}", line + 1))
        };
        let mut lines = text
            .lines()
            .enumerate()
            .filter(|(_, line)| !line.is_empty());
        let (number, header) = lines
            .next()
            .ok_or_else(|| ModelError::IndexCorrupt("embeddings file is empty".into()))?;
        let header: Header =
            serde_json::from_str(header).map_err(|error| invalid(number, error.to_string()))?;
        if header.format != EMBEDDINGS_FORMAT
            || header.dim != EMBEDDING_DIM
            || !is_sha256_hex(&header.encoder_sha256)
        {
            return Err(invalid(
                number,
                format!("header must be {EMBEDDINGS_FORMAT}, dim {EMBEDDING_DIM} and a sha256"),
            ));
        }
        let mut vectors = BTreeMap::new();
        for (number, line) in lines {
            let record: Record =
                serde_json::from_str(line).map_err(|error| invalid(number, error.to_string()))?;
            if record.digest.len() != 64 || !record.digest.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(invalid(number, "digest must be 64 hex characters".into()));
            }
            if record.embedding.len() != EMBEDDING_DIM
                || record.embedding.iter().any(|value| !value.is_finite())
            {
                return Err(invalid(
                    number,
                    format!("embedding must have {EMBEDDING_DIM} finite values"),
                ));
            }
            if vectors
                .insert(record.digest.to_ascii_lowercase(), record.embedding)
                .is_some()
            {
                return Err(invalid(number, "duplicate digest".into()));
            }
        }
        Ok(Self {
            encoder_sha256: header.encoder_sha256.to_ascii_lowercase(),
            token_boundaries: header.token_boundaries,
            vectors,
        })
    }

    /// Python models_v2.windows with the campaign width and 75% stride.
    pub fn windows(&self, text: &str) -> Vec<&[f32]> {
        if let Some(vector) = self.get(text) {
            return vec![vector];
        }
        let Some(offsets) = self.token_boundaries.get(&Self::text_digest(text)) else {
            return Vec::new();
        };
        const WIDTH: usize = 128;
        if offsets.len() <= WIDTH + 1
            || offsets.first() != Some(&0)
            || offsets.last() != Some(&text.len())
            || offsets
                .windows(2)
                .any(|p| p[0] >= p[1] || !text.is_char_boundary(p[0]))
        {
            return Vec::new();
        }
        let mut vectors = Vec::new();
        for start in (0..offsets.len() - 1).step_by(3 * WIDTH / 4) {
            let end = (start + WIDTH).min(offsets.len() - 1);
            if let Some(v) = self.get(&text[offsets[start]..offsets[end]]) {
                vectors.push(v);
            }
            if end == offsets.len() - 1 {
                break;
            }
        }
        vectors
    }

    pub fn len(&self) -> usize {
        self.vectors.len()
    }

    pub fn is_empty(&self) -> bool {
        self.vectors.is_empty()
    }

    /// The stored embedding of exactly this source text, if any.
    pub fn get(&self, text: &str) -> Option<&[f32]> {
        self.vectors
            .get(&Self::text_digest(text))
            .map(Vec::as_slice)
    }
}
