//! Persistent cache of on-device encoder vectors, keyed by the BLAKE3 digest of
//! the exact source text.
//!
//! One append-only file per pinned encoder:
//!
//! ```text
//! "SCIVEC1\n" | encoder sha256 (32 raw bytes)
//! record*: text digest (32 bytes) | u16 LE window count | count * 768 f16 LE
//! ```
//!
//! Vectors are stored in half precision, the precision of the campaign's
//! `sci-embeddings/1` stores, so a cached vector and a stored one go through
//! the same rounding before any feature is computed. A text that fits the
//! encoder whole has one window; a longer one has its 128-token windows; a
//! text the tokenizer maps to nothing has none (and is not asked again).
//!
//! Records are appended under an exclusive advisory lock in a single write. A
//! reader stops at the first incomplete record, so a crashed writer costs at
//! most its own batch.

use crate::{ModelError, EMBEDDING_DIM};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const VECTORS_MAGIC: &[u8; 8] = b"SCIVEC1\n";
/// Upper bound of one cache file read into memory.
pub const VECTORS_LIMIT_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const HEADER: usize = 8 + 32;
const RECORD_HEAD: usize = 32 + 2;
const WINDOW_BYTES: usize = EMBEDDING_DIM * 2;

/// Nearest IEEE binary16 of `value` (ties to even), as bits.
pub fn f16_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xff) as i32;
    let mantissa = bits & 0x007f_ffff;
    if exponent == 0xff {
        // Infinity or NaN.
        return sign | 0x7c00 | if mantissa != 0 { 0x0200 } else { 0 };
    }
    let unbiased = exponent - 127;
    if unbiased > 15 {
        return sign | 0x7c00;
    }
    if unbiased >= -14 {
        // Normal half: keep 10 mantissa bits, round on the 13 dropped ones.
        let mut half = (((unbiased + 15) as u32) << 10) | (mantissa >> 13);
        let dropped = mantissa & 0x1fff;
        if dropped > 0x1000 || (dropped == 0x1000 && half & 1 == 1) {
            half += 1;
        }
        return sign | half as u16;
    }
    if unbiased < -25 {
        return sign;
    }
    // Subnormal half: the implicit leading one joins the mantissa.
    let full = mantissa | 0x0080_0000;
    let shift = (-14 - unbiased) as u32 + 13;
    let mut half = full >> shift;
    let dropped = full & ((1 << shift) - 1);
    let midpoint = 1 << (shift - 1);
    if dropped > midpoint || (dropped == midpoint && half & 1 == 1) {
        half += 1;
    }
    sign | half as u16
}

/// Exact value of an IEEE binary16.
pub fn f16_value(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0f32 } else { 1.0 };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let mantissa = f32::from(bits & 0x03ff);
    match exponent {
        0 => sign * mantissa * 2f32.powi(-24),
        0x1f if mantissa == 0.0 => sign * f32::INFINITY,
        0x1f => f32::NAN,
        _ => sign * (1.0 + mantissa / 1024.0) * 2f32.powi(exponent - 15),
    }
}

/// The value a vector component has once it went through the cache.
pub fn round_f16(value: f32) -> f32 {
    f16_value(f16_bits(value))
}

pub type Digest = [u8; 32];

pub fn text_digest(text: &str) -> Digest {
    *blake3::hash(text.as_bytes()).as_bytes()
}

/// Cache key of the head view of a text, for the head length of this process
/// (see [`crate::encoder::head_tokens`]): views of another length are other
/// records. An empty record under this key says the head view is the exact vector.
pub fn head_digest(text: &str) -> Digest {
    head_digest_of(text, crate::encoder::head_tokens())
}

fn head_digest_of(text: &str, head_tokens: usize) -> Digest {
    let mut hasher = blake3::Hasher::new_derive_key("sci 2026-12 head view of a function text");
    hasher.update(&(head_tokens as u64).to_le_bytes());
    hasher.update(text.as_bytes());
    *hasher.finalize().as_bytes()
}

/// In-memory view of one cache file plus the records not yet appended to it.
#[derive(Debug, Default)]
pub struct VectorCache {
    path: Option<PathBuf>,
    encoder: Digest,
    /// Flat half-precision windows per text.
    entries: HashMap<Digest, Vec<u16>>,
    pending: Vec<Digest>,
}

fn unavailable(path: &Path, error: impl std::fmt::Display) -> ModelError {
    ModelError::Unavailable(format!("{}: {error}", path.display()))
}

fn parse_hex(text: &str) -> Option<Digest> {
    let bytes = text.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (slot, pair) in out.iter_mut().zip(bytes.chunks(2)) {
        *slot = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

impl VectorCache {
    /// A cache that lives for the request only.
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// Open (or start) the cache file of the encoder `encoder_sha256` in `dir`.
    /// A file written for another encoder or with a damaged header is replaced.
    pub fn open(dir: &Path, encoder_sha256: &str) -> Result<Self, ModelError> {
        let encoder = parse_hex(encoder_sha256).ok_or_else(|| {
            ModelError::Unavailable("encoder sha256 must be 64 hex digits".into())
        })?;
        let path = dir.join(format!("vectors-{}.bin", &encoder_sha256[..16]));
        let mut cache = Self {
            path: Some(path.clone()),
            encoder,
            ..Self::default()
        };
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(cache),
            Err(error) => return Err(unavailable(&path, error)),
        };
        if !meta.is_file() || meta.len() > VECTORS_LIMIT_BYTES {
            return Err(ModelError::BudgetExceeded(format!(
                "{} must be a regular file of at most {VECTORS_LIMIT_BYTES} bytes",
                path.display()
            )));
        }
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        File::open(&path)
            .and_then(|mut file| file.read_to_end(&mut bytes))
            .map_err(|error| unavailable(&path, error))?;
        if bytes.len() < HEADER || &bytes[..8] != VECTORS_MAGIC || bytes[8..HEADER] != encoder {
            // Not this encoder's cache: start over on the next flush.
            let _ = std::fs::remove_file(&path);
            return Ok(cache);
        }
        let mut at = HEADER;
        while bytes.len() - at >= RECORD_HEAD {
            let digest: Digest = bytes[at..at + 32].try_into().expect("32 bytes");
            let count = usize::from(u16::from_le_bytes([bytes[at + 32], bytes[at + 33]]));
            let end = at + RECORD_HEAD + count * WINDOW_BYTES;
            if end > bytes.len() {
                break;
            }
            let windows = bytes[at + RECORD_HEAD..end]
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            cache.entries.insert(digest, windows);
            at = end;
        }
        Ok(cache)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, digest: &Digest) -> bool {
        self.entries.contains_key(digest)
    }

    /// Windows of a text, `None` when it was never encoded.
    pub fn get(&self, digest: &Digest) -> Option<Vec<Vec<f32>>> {
        self.entries.get(digest).map(|flat| {
            flat.chunks_exact(EMBEDDING_DIM)
                .map(|window| window.iter().copied().map(f16_value).collect())
                .collect()
        })
    }

    /// Record the windows of a text. Each window must have 768 finite values.
    pub fn insert(&mut self, digest: Digest, windows: &[Vec<f32>]) -> Result<(), ModelError> {
        if windows.len() > usize::from(u16::MAX)
            || windows
                .iter()
                .any(|w| w.len() != EMBEDDING_DIM || w.iter().any(|v| !v.is_finite()))
        {
            return Err(ModelError::Unavailable(format!(
                "encoder windows must have {EMBEDDING_DIM} finite values"
            )));
        }
        let flat = windows
            .iter()
            .flat_map(|window| window.iter().copied().map(f16_bits))
            .collect();
        if self.entries.insert(digest, flat).is_none() {
            self.pending.push(digest);
        }
        Ok(())
    }

    /// Append the new records to the file. A cache without a file keeps them
    /// in memory; an I/O failure leaves them pending.
    pub fn flush(&mut self) -> Result<usize, ModelError> {
        let Some(path) = self.path.clone() else {
            return Ok(std::mem::take(&mut self.pending).len());
        };
        if self.pending.is_empty() {
            return Ok(0);
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|error| unavailable(&path, error))?;
        file.lock().map_err(|error| unavailable(&path, error))?;
        let length = file
            .metadata()
            .map_err(|error| unavailable(&path, error))?
            .len();
        let mut buffer = Vec::new();
        if length == 0 {
            buffer.extend_from_slice(VECTORS_MAGIC);
            buffer.extend_from_slice(&self.encoder);
        }
        for digest in &self.pending {
            let flat = &self.entries[digest];
            buffer.extend_from_slice(digest);
            buffer.extend_from_slice(&((flat.len() / EMBEDDING_DIM) as u16).to_le_bytes());
            buffer.extend(flat.iter().flat_map(|bits| bits.to_le_bytes()));
        }
        file.write_all(&buffer)
            .and_then(|()| file.flush())
            .map_err(|error| unavailable(&path, error))?;
        Ok(std::mem::take(&mut self.pending).len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head_views_of_different_lengths_are_different_records() {
        let text = "def area(w, h):\n    return w * h\n";
        assert_ne!(head_digest_of(text, 128), head_digest_of(text, 256));
        assert_ne!(head_digest_of(text, 128), text_digest(text));
        assert_eq!(head_digest_of(text, 128), head_digest_of(text, 128));
        assert_eq!(
            head_digest(text),
            head_digest_of(text, crate::encoder::head_tokens())
        );
    }

    #[test]
    fn half_precision_round_trips_and_rounds_to_even() {
        for bits in 0..=u16::MAX {
            let value = f16_value(bits);
            if value.is_nan() {
                continue;
            }
            assert_eq!(f16_bits(value), bits, "bits {bits:#06x}");
        }
        // 1 + 2^-11 lies halfway between two halves: ties go to the even one.
        assert_eq!(f16_bits(1.0 + 2f32.powi(-11)), 0x3c00);
        assert_eq!(f16_bits(1.0 + 3.0 * 2f32.powi(-11)), 0x3c02);
        assert_eq!(f16_bits(1.0e-10), 0);
        assert_eq!(f16_bits(1.0e10), 0x7c00);
        assert_eq!(round_f16(0.1), 0.099975586);
    }

    #[test]
    fn records_survive_a_reopen_and_a_torn_tail() {
        let dir = tempfile::tempdir().unwrap();
        let encoder = "ab".repeat(32);
        let window = |seed: f32| {
            (0..EMBEDDING_DIM)
                .map(|i| seed + i as f32 / 1024.0)
                .collect::<Vec<_>>()
        };
        let mut cache = VectorCache::open(dir.path(), &encoder).unwrap();
        cache.insert(text_digest("one"), &[window(0.0)]).unwrap();
        cache
            .insert(text_digest("long"), &[window(1.0), window(2.0)])
            .unwrap();
        cache.insert(text_digest("empty"), &[]).unwrap();
        assert_eq!(cache.flush().unwrap(), 3);
        assert_eq!(cache.flush().unwrap(), 0);

        let mut again = VectorCache::open(dir.path(), &encoder).unwrap();
        assert_eq!(again.len(), 3);
        assert_eq!(again.get(&text_digest("long")).unwrap().len(), 2);
        assert_eq!(again.get(&text_digest("empty")).unwrap().len(), 0);
        assert_eq!(
            again.get(&text_digest("one")).unwrap()[0][1],
            round_f16(1.0 / 1024.0)
        );
        assert!(again.get(&text_digest("absent")).is_none());
        again.insert(text_digest("two"), &[window(3.0)]).unwrap();
        again.flush().unwrap();

        // A torn tail is ignored; the complete records before it are kept.
        let path = dir.path().join(format!("vectors-{}.bin", &encoder[..16]));
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.truncate(bytes.len() - 100);
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(VectorCache::open(dir.path(), &encoder).unwrap().len(), 3);

        // Another encoder never reads this file's vectors.
        let other = format!("{}{}", "ab".repeat(8), "cd".repeat(24));
        assert_eq!(VectorCache::open(dir.path(), &other).unwrap().len(), 0);
        assert!(cache.insert(text_digest("bad"), &[vec![0.0; 3]]).is_err());
    }
}
