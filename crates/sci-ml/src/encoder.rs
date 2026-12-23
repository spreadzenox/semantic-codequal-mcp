//! On-device code encoder of the depth 2 route.
//!
//! A directory written by `sci_ml_jobs_v2.export_encoder`:
//!
//! * `encoder.json` (`sci-encoder/1`): the pinned checkpoint revision, the
//!   SHA-256 of its weights (`encoder_sha256`, the digest `calibration.json`
//!   pins) and tokenizer, the SHA-256 of `model.onnx`, and the windowing rule;
//! * `tokenizer.json`: the pinned WordPiece tokenizer;
//! * `model.onnx`: `input_ids`, `attention_mask` (`[CLS] ids [SEP]`, int64,
//!   `[1, tokens]`) to the L2-normalized CLS state (768 floats).
//!
//! The rule is the campaign's (`embed_v2`): a text of at most
//! `full_max_tokens` tokens is one window, a longer one is cut in `width`-token
//! windows every `stride` tokens, each wrapped in `[CLS]` / `[SEP]`. One
//! window runs at a time per thread, without padding, so a vector never
//! depends on what else was encoded with it.

use crate::config::{is_sha256_hex, sha256_hex};
use crate::{ModelError, EMBEDDING_DIM};
use serde::Deserialize;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tract_onnx::prelude::*;

pub const ENCODER_FORMAT: &str = "sci-encoder/1";
pub const ENCODER_FILES: [&str; 3] = ["encoder.json", "tokenizer.json", "model.onnx"];
/// Upper bound of `model.onnx`.
pub const ENCODER_LIMIT_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Windows longer than this run one at a time: their attention maps are the
/// peak memory of the encoder.
const LONG_WINDOW: usize = 1024;
/// Tokens of the head view of a text: what an index reads to rank a function.
/// A function is recognised from its signature and first statements, and the
/// encoder's cost grows faster than the number of tokens, so the index encodes
/// this prefix and the exact vectors are computed only for the functions being
/// judged. `bench/depth_eval` measured 128, 160 and 256 tokens (`docs/DEPTH.md`):
/// the three find the same functions within the noise of the benchmark, and
/// 128 keeps the first index under ten minutes per 100,000 lines on a small
/// shared machine with room to spare.
pub const HEAD_TOKENS: usize = 128;
/// Bounds of `SCI_HEAD_TOKENS`.
pub const HEAD_TOKENS_BOUNDS: (usize, usize) = (64, 512);

/// Tokens of the head view in this process: `SCI_HEAD_TOKENS` when it is a
/// number within [`HEAD_TOKENS_BOUNDS`], [`HEAD_TOKENS`] otherwise. A longer
/// view ranks long functions a little better and costs index time; the cache
/// keeps the vectors of each length apart.
pub fn head_tokens() -> usize {
    static VALUE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *VALUE.get_or_init(|| head_tokens_from(std::env::var("SCI_HEAD_TOKENS").ok().as_deref()))
}

fn head_tokens_from(setting: Option<&str>) -> usize {
    setting
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|tokens| (HEAD_TOKENS_BOUNDS.0..=HEAD_TOKENS_BOUNDS.1).contains(tokens))
        .unwrap_or(HEAD_TOKENS)
}

/// The vectors of one text.
#[derive(Debug, Clone, PartialEq)]
pub struct Encoded {
    pub windows: Vec<Vec<f32>>,
    /// The text has at most [`head_tokens`] tokens: its head view and its
    /// exact vector are the same.
    pub short: bool,
}
/// Threads used by [`Encoder::encode`] unless `SCI_ENCODER_THREADS` says otherwise.
const MAX_THREADS: usize = 8;

#[derive(Clone, Debug, Deserialize)]
pub struct EncoderMeta {
    pub format: String,
    pub checkpoint: String,
    pub revision: String,
    pub license: String,
    pub encoder_sha256: String,
    pub tokenizer_sha256: String,
    pub model_sha256: String,
    pub dim: usize,
    pub pooling: String,
    pub full_max_tokens: usize,
    pub width: usize,
    pub stride: usize,
    pub cls_token_id: i64,
    pub sep_token_id: i64,
    pub pad_token_id: i64,
    pub opset: u32,
}

impl EncoderMeta {
    pub fn parse(bytes: &[u8]) -> Result<Self, ModelError> {
        let meta: Self = serde_json::from_slice(bytes)
            .map_err(|error| ModelError::Unavailable(format!("encoder.json: {error}")))?;
        let digests = [
            &meta.encoder_sha256,
            &meta.tokenizer_sha256,
            &meta.model_sha256,
        ];
        if meta.format != ENCODER_FORMAT
            || meta.dim != EMBEDDING_DIM
            || meta.pooling != "cls"
            || meta.width == 0
            || meta.stride == 0
            || meta.stride > meta.width
            || meta.full_max_tokens < meta.width
            || digests.iter().any(|digest| !is_sha256_hex(digest))
        {
            return Err(ModelError::Unavailable(format!(
                "encoder.json must be {ENCODER_FORMAT}: dim {EMBEDDING_DIM}, cls pooling, sha256 digests"
            )));
        }
        Ok(meta)
    }

    /// Token ranges of a text of `tokens` tokens (`models_v2.windows`).
    pub fn ranges(&self, tokens: usize) -> Vec<(usize, usize)> {
        if tokens == 0 {
            return Vec::new();
        }
        if tokens <= self.full_max_tokens {
            return vec![(0, tokens)];
        }
        let mut ranges = Vec::new();
        for start in (0..tokens).step_by(self.stride) {
            let end = (start + self.width).min(tokens);
            ranges.push((start, end));
            if end == tokens {
                break;
            }
        }
        ranges
    }
}

pub struct Encoder {
    meta: EncoderMeta,
    tokenizer: tokenizers::Tokenizer,
    model: Arc<TypedRunnableModel>,
    long: Mutex<()>,
}

fn unavailable(what: &str, error: impl std::fmt::Display) -> ModelError {
    ModelError::Unavailable(format!("encoder {what}: {error}"))
}

fn read(dir: &Path, name: &str, limit: u64) -> Result<Vec<u8>, ModelError> {
    let path = dir.join(name);
    let meta = std::fs::symlink_metadata(&path).map_err(|error| unavailable(name, error))?;
    if !meta.is_file() || meta.len() > limit {
        return Err(ModelError::BudgetExceeded(format!(
            "{} must be a regular file of at most {limit} bytes",
            path.display()
        )));
    }
    std::fs::read(&path).map_err(|error| unavailable(name, error))
}

/// A regular file read once, hashed on the way and refused past `limit` bytes.
struct Hashing {
    file: std::fs::File,
    hasher: sha2::Sha256,
    left: u64,
}

impl Hashing {
    fn open(dir: &Path, name: &str, limit: u64) -> Result<Self, ModelError> {
        let path = dir.join(name);
        let meta = std::fs::symlink_metadata(&path).map_err(|error| unavailable(name, error))?;
        if !meta.is_file() || meta.len() > limit {
            return Err(ModelError::BudgetExceeded(format!(
                "{} must be a regular file of at most {limit} bytes",
                path.display()
            )));
        }
        Ok(Self {
            file: std::fs::File::open(&path).map_err(|error| unavailable(name, error))?,
            hasher: sha2::Digest::new(),
            left: limit,
        })
    }

    /// SHA-256 of the whole file: the bytes not read yet are hashed too.
    fn digest(mut self) -> Result<String, ModelError> {
        std::io::copy(&mut self, &mut std::io::sink())
            .map_err(|error| unavailable("model.onnx", error))?;
        Ok(format!("{:x}", sha2::Digest::finalize(self.hasher)))
    }
}

impl std::io::Read for Hashing {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let count = std::io::Read::read(&mut self.file, buffer)?;
        if count as u64 > self.left {
            return Err(std::io::Error::other("file grew past its size limit"));
        }
        self.left -= count as u64;
        sha2::Digest::update(&mut self.hasher, &buffer[..count]);
        Ok(count)
    }
}

/// Threads an encoding batch may use.
pub fn encoder_threads() -> usize {
    std::env::var("SCI_ENCODER_THREADS")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|threads| *threads > 0)
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(usize::from)
                .unwrap_or(1)
                .min(MAX_THREADS)
        })
}

impl Encoder {
    /// Read only `encoder.json`: enough to know which encoder a directory holds.
    pub fn meta_at(dir: &Path) -> Result<EncoderMeta, ModelError> {
        EncoderMeta::parse(&read(dir, "encoder.json", 1 << 20)?)
    }

    /// Load and verify the three files. Costs a few seconds and the size of
    /// the weights in memory: callers keep the encoder for the process.
    pub fn load(dir: &Path) -> Result<Self, ModelError> {
        let meta = Self::meta_at(dir)?;
        let tokenizer_bytes = read(dir, "tokenizer.json", 64 << 20)?;
        if sha256_hex(&tokenizer_bytes) != meta.tokenizer_sha256 {
            return Err(ModelError::Unavailable(
                "encoder tokenizer.json does not match encoder.json".into(),
            ));
        }
        let mut tokenizer = tokenizers::Tokenizer::from_bytes(&tokenizer_bytes)
            .map_err(|error| unavailable("tokenizer.json", error))?;
        tokenizer
            .with_truncation(None)
            .map_err(|error| unavailable("tokenizer.json", error))?;
        tokenizer.with_padding(None);
        let graph = |error: TractError| unavailable("model.onnx", error);
        // The weights are hashed as the parser reads them: what is loaded is
        // what was checked, without a second copy of the file in memory.
        let mut weights = Hashing::open(dir, "model.onnx", ENCODER_LIMIT_BYTES)?;
        let mut model = tract_onnx::onnx()
            .model_for_read(&mut weights)
            .map_err(graph)?;
        if weights.digest()? != meta.model_sha256 {
            return Err(ModelError::Unavailable(
                "encoder model.onnx does not match encoder.json".into(),
            ));
        }
        let tokens = model.symbols.sym("tokens");
        let shape: TVec<TDim> = tvec!(1.to_dim(), tokens.to_dim());
        for input in 0..2 {
            model
                .set_input_fact(
                    input,
                    InferenceFact::dt_shape(i64::datum_type(), shape.clone()),
                )
                .map_err(graph)?;
        }
        let model = model
            .into_optimized()
            .and_then(|model| model.into_runnable())
            .map_err(graph)?;
        let encoder = Self {
            meta,
            tokenizer,
            model,
            long: Mutex::new(()),
        };
        // Probe once so an unsupported kernel fails at load, not during a request.
        encoder.run(&[encoder.meta.cls_token_id, encoder.meta.sep_token_id])?;
        Ok(encoder)
    }

    pub fn meta(&self) -> &EncoderMeta {
        &self.meta
    }

    /// SHA-256 of the pinned source weights, the digest a bundle pins.
    pub fn encoder_sha256(&self) -> &str {
        &self.meta.encoder_sha256
    }

    /// Token ids of `text` without special tokens.
    pub fn tokens(&self, text: &str) -> Result<Vec<i64>, ModelError> {
        let encoding = self
            .tokenizer
            .encode(text, false)
            .map_err(|error| unavailable("tokenizer", error))?;
        Ok(encoding.get_ids().iter().map(|id| i64::from(*id)).collect())
    }

    /// The windows of `text`, each wrapped in `[CLS]` / `[SEP]`.
    pub fn pieces(&self, text: &str) -> Result<Vec<Vec<i64>>, ModelError> {
        Ok(self.plan(text, false)?.0)
    }

    /// The windows to run for `text` and whether the text is short, that is
    /// whether its head view and its exact vector are the same single window.
    /// The head view is the first [`head_tokens`] tokens as one window.
    fn plan(&self, text: &str, head: bool) -> Result<(Vec<Vec<i64>>, bool), ModelError> {
        let tokens = self.tokens(text)?;
        let short = tokens.len() <= head_tokens();
        let ranges = if head && !short {
            vec![(0, head_tokens())]
        } else {
            self.meta.ranges(tokens.len())
        };
        let pieces = ranges
            .into_iter()
            .map(|(start, end)| {
                let mut piece = Vec::with_capacity(end - start + 2);
                piece.push(self.meta.cls_token_id);
                piece.extend_from_slice(&tokens[start..end]);
                piece.push(self.meta.sep_token_id);
                piece
            })
            .collect();
        Ok((pieces, short))
    }

    /// The vector of one window of token ids, special tokens included.
    pub fn run(&self, ids: &[i64]) -> Result<Vec<f32>, ModelError> {
        let graph = |error: TractError| unavailable("model.onnx", error);
        let _guard = (ids.len() > LONG_WINDOW).then(|| self.long.lock().unwrap());
        let input = Tensor::from_shape(&[1, ids.len()], ids).map_err(graph)?;
        let mask = Tensor::from_shape(&[1, ids.len()], &vec![1i64; ids.len()]).map_err(graph)?;
        let outputs = self
            .model
            .run(tvec!(input.into(), mask.into()))
            .map_err(graph)?;
        let view = outputs[0].to_plain_array_view::<f32>().map_err(graph)?;
        let vector: Vec<f32> = view.iter().copied().collect();
        if vector.len() != EMBEDDING_DIM || vector.iter().any(|value| !value.is_finite()) {
            return Err(ModelError::Unavailable(format!(
                "encoder output must be {EMBEDDING_DIM} finite values"
            )));
        }
        Ok(vector)
    }

    /// Windows of every text (of its head view with `head`), shortest texts
    /// first, on [`encoder_threads`] threads. A text is `None` when
    /// `keep_going` turned false before its turn or when it failed.
    pub fn encode(
        &self,
        texts: &[&str],
        head: bool,
        keep_going: &(dyn Fn() -> bool + Sync),
    ) -> Vec<Option<Encoded>> {
        let plans: Vec<Option<(Vec<Vec<i64>>, bool)>> = texts
            .iter()
            .map(|text| self.plan(text, head).ok())
            .collect();
        let pieces: Vec<Option<&Vec<Vec<i64>>>> = plans
            .iter()
            .map(|plan| plan.as_ref().map(|(pieces, _)| pieces))
            .collect();
        let mut order: Vec<usize> = (0..texts.len()).filter(|i| pieces[*i].is_some()).collect();
        let cost = |i: &usize| pieces[*i].map_or(0, |p| p.iter().map(Vec::len).sum::<usize>());
        order.sort_by_key(cost);
        let results: Vec<Mutex<Option<Vec<Vec<f32>>>>> =
            texts.iter().map(|_| Mutex::new(None)).collect();
        let next = AtomicUsize::new(0);
        let threads = encoder_threads().min(order.len().max(1));
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| loop {
                    let slot = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&index) = order.get(slot) else {
                        break;
                    };
                    if !keep_going() {
                        break;
                    }
                    let windows: Result<Vec<_>, _> = pieces[index]
                        .expect("ordered texts have pieces")
                        .iter()
                        .map(|piece| self.run(piece))
                        .collect();
                    if let Ok(windows) = windows {
                        *results[index].lock().unwrap() = Some(windows);
                    }
                });
            }
        });
        results
            .into_iter()
            .zip(&plans)
            .map(|(slot, plan)| {
                Some(Encoded {
                    windows: slot.into_inner().unwrap()?,
                    short: plan.as_ref()?.1,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta() -> EncoderMeta {
        EncoderMeta::parse(
            serde_json::json!({
                "format": ENCODER_FORMAT, "checkpoint": "c", "revision": "r", "license": "mit",
                "encoder_sha256": "a".repeat(64), "tokenizer_sha256": "b".repeat(64),
                "model_sha256": "c".repeat(64), "dim": 768, "pooling": "cls",
                "full_max_tokens": 2046, "width": 128, "stride": 96,
                "cls_token_id": 101, "sep_token_id": 102, "pad_token_id": 0, "opset": 17,
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap()
    }

    #[test]
    fn head_view_length_is_a_bounded_setting() {
        assert_eq!(head_tokens_from(None), HEAD_TOKENS);
        assert_eq!(head_tokens_from(Some("256")), 256);
        assert_eq!(head_tokens_from(Some(" 64 ")), 64);
        for refused in ["", "many", "0", "63", "513", "-128"] {
            assert_eq!(head_tokens_from(Some(refused)), HEAD_TOKENS, "{refused}");
        }
    }

    #[test]
    fn windows_follow_the_campaign_rule() {
        let meta = meta();
        assert!(meta.ranges(0).is_empty());
        assert_eq!(meta.ranges(1), [(0, 1)]);
        assert_eq!(meta.ranges(2046), [(0, 2046)]);
        // models_v2.windows(range(2047), 128): 96-token stride, last window ends the text.
        let ranges = meta.ranges(2047);
        assert_eq!(ranges.len(), 21);
        assert_eq!(ranges[..2], [(0, 128), (96, 224)]);
        assert_eq!(ranges[20], (1920, 2047));
        assert_eq!(meta.ranges(2048).last(), Some(&(1920, 2048)));
        assert_eq!(meta.ranges(2049).len(), 22);
        assert_eq!(meta.ranges(2049).last(), Some(&(2016, 2049)));
    }

    #[test]
    fn malformed_metadata_is_refused() {
        for (key, value) in [
            ("format", serde_json::json!("sci-encoder/0")),
            ("dim", serde_json::json!(512)),
            ("pooling", serde_json::json!("mean")),
            ("stride", serde_json::json!(0)),
            ("model_sha256", serde_json::json!("xyz")),
        ] {
            let mut value_json = serde_json::json!({
                "format": ENCODER_FORMAT, "checkpoint": "c", "revision": "r", "license": "mit",
                "encoder_sha256": "a".repeat(64), "tokenizer_sha256": "b".repeat(64),
                "model_sha256": "c".repeat(64), "dim": 768, "pooling": "cls",
                "full_max_tokens": 2046, "width": 128, "stride": 96,
                "cls_token_id": 101, "sep_token_id": 102, "pad_token_id": 0, "opset": 17,
            });
            value_json[key] = value;
            assert!(
                EncoderMeta::parse(value_json.to_string().as_bytes()).is_err(),
                "{key}"
            );
        }
    }
}
