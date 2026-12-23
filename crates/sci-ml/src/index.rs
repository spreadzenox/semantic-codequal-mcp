//! Local 128D vector index with symmetric per-row INT8 quantization.

use crate::error::ModelError;
use sha2::{Digest, Sha256};
use std::path::Path;

pub const INDEX_DIM: usize = 128;
pub const MAX_VECTORS: usize = 100_000;
const QUANT_RERANK: usize = 100;
const MAGIC: &[u8; 8] = b"SCIVEC1\0";
const FORMAT_VERSION: u32 = 1;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VectorMetadata {
    pub snapshot: String,
    pub digest: String,
    pub start: u64,
    pub end: u64,
    pub generation: u64,
    pub tombstone: bool,
}

impl VectorMetadata {
    pub fn new(
        snapshot: impl Into<String>,
        digest: impl Into<String>,
        start: u64,
        end: u64,
        generation: u64,
    ) -> Self {
        Self {
            snapshot: snapshot.into(),
            digest: digest.into(),
            start,
            end,
            generation,
            tombstone: false,
        }
    }

    pub fn with_tombstone(mut self, tombstone: bool) -> Self {
        self.tombstone = tombstone;
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VectorHit {
    pub index: usize,
    pub score: f32,
    pub metadata: VectorMetadata,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LocalVectorIndex {
    vectors: Vec<[f32; INDEX_DIM]>,
    quantized: Vec<[i8; INDEX_DIM]>,
    scales: Vec<f32>,
    metadata: Vec<VectorMetadata>,
}

impl Default for LocalVectorIndex {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalVectorIndex {
    pub const DIM: usize = INDEX_DIM;
    pub const MAX_VECTORS: usize = MAX_VECTORS;

    pub fn new() -> Self {
        Self {
            vectors: Vec::new(),
            quantized: Vec::new(),
            scales: Vec::new(),
            metadata: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.vectors.len()
    }

    pub fn is_empty(&self) -> bool {
        self.vectors.is_empty()
    }

    pub fn vector(&self, index: usize) -> Option<&[f32; INDEX_DIM]> {
        self.vectors.get(index)
    }

    pub fn metadata(&self, index: usize) -> Option<&VectorMetadata> {
        self.metadata.get(index)
    }

    pub fn metadata_mut(&mut self, index: usize) -> Option<&mut VectorMetadata> {
        self.metadata.get_mut(index)
    }

    pub fn insert(
        &mut self,
        vector: [f32; INDEX_DIM],
        metadata: VectorMetadata,
    ) -> Result<usize, ModelError> {
        if self.vectors.len() >= MAX_VECTORS {
            return Err(ModelError::IndexFull { limit: MAX_VECTORS });
        }
        if vector.iter().any(|value| !value.is_finite()) {
            return Err(ModelError::InvalidInput(
                "vector contains a non-finite coordinate".into(),
            ));
        }
        let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
        if !norm.is_finite() || norm <= f32::EPSILON {
            return Err(ModelError::InvalidInput(
                "vector must have a positive finite L2 norm".into(),
            ));
        }
        let mut normalized = [0.0f32; INDEX_DIM];
        for (slot, value) in normalized.iter_mut().zip(vector) {
            *slot = value / norm;
        }
        let (scale, quantized) = quantize_row(&normalized);
        let index = self.vectors.len();
        self.vectors.push(normalized);
        self.quantized.push(quantized);
        self.scales.push(scale);
        self.metadata.push(metadata);
        Ok(index)
    }

    pub fn insert_slice(
        &mut self,
        vector: &[f32],
        metadata: VectorMetadata,
    ) -> Result<usize, ModelError> {
        if vector.len() != INDEX_DIM {
            return Err(ModelError::InvalidInput(format!(
                "expected {INDEX_DIM} coordinates, got {}",
                vector.len()
            )));
        }
        let mut array = [0.0f32; INDEX_DIM];
        array.copy_from_slice(vector);
        self.insert(array, metadata)
    }

    pub fn model_tombstone(&mut self, index: usize, tombstone: bool) -> bool {
        if let Some(meta) = self.metadata.get_mut(index) {
            meta.tombstone = tombstone;
            true
        } else {
            false
        }
    }

    pub fn compact_tombstones(&mut self) -> usize {
        let before = self.len();
        let mut vectors = Vec::with_capacity(before);
        let mut quantized = Vec::with_capacity(before);
        let mut scales = Vec::with_capacity(before);
        let mut metadata = Vec::with_capacity(before);
        for index in 0..before {
            if self.metadata[index].tombstone {
                continue;
            }
            vectors.push(self.vectors[index]);
            quantized.push(self.quantized[index]);
            scales.push(self.scales[index]);
            metadata.push(self.metadata[index].clone());
        }
        self.vectors = vectors;
        self.quantized = quantized;
        self.scales = scales;
        self.metadata = metadata;
        before - self.len()
    }

    pub fn search(&self, query: &[f32; INDEX_DIM], k: usize) -> Vec<VectorHit> {
        if k == 0 || self.vectors.is_empty() {
            return Vec::new();
        }
        if query.iter().any(|value| !value.is_finite()) {
            return Vec::new();
        }
        let (query_scale, query_quantized) = quantize_row(query);
        let mut approximate: Vec<(f32, usize)> = Vec::with_capacity(self.vectors.len());
        for index in 0..self.vectors.len() {
            if self.metadata[index].tombstone {
                continue;
            }
            let dot = dot_i32(&self.quantized[index], &query_quantized);
            let score = dot as f32 * self.scales[index] * query_scale;
            approximate.push((score, index));
        }
        approximate.sort_unstable_by(|left, right| {
            right
                .0
                .total_cmp(&left.0)
                .then_with(|| left.1.cmp(&right.1))
        });
        let mut candidates: Vec<(f32, usize)> = approximate
            .into_iter()
            .take(QUANT_RERANK)
            .map(|(_, index)| (dot_f32(query, &self.vectors[index]), index))
            .collect();
        candidates.sort_unstable_by(|left, right| {
            right
                .0
                .total_cmp(&left.0)
                .then_with(|| left.1.cmp(&right.1))
        });
        let take = k.min(candidates.len());
        candidates
            .into_iter()
            .take(take)
            .map(|(score, index)| VectorHit {
                index,
                score,
                metadata: self.metadata[index].clone(),
            })
            .collect()
    }

    pub fn search_exact(&self, query: &[f32; INDEX_DIM], k: usize) -> Vec<VectorHit> {
        if k == 0 || query.iter().any(|value| !value.is_finite()) {
            return Vec::new();
        }
        let mut candidates: Vec<(f32, usize)> = (0..self.vectors.len())
            .filter(|index| !self.metadata[*index].tombstone)
            .map(|index| (dot_f32(query, &self.vectors[index]), index))
            .collect();
        candidates.sort_unstable_by(|left, right| {
            right
                .0
                .total_cmp(&left.0)
                .then_with(|| left.1.cmp(&right.1))
        });
        let take = k.min(candidates.len());
        candidates
            .into_iter()
            .take(take)
            .map(|(score, index)| VectorHit {
                index,
                score,
                metadata: self.metadata[index].clone(),
            })
            .collect()
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut output = Vec::new();
        output.extend_from_slice(MAGIC);
        output.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        output.extend_from_slice(&(INDEX_DIM as u32).to_le_bytes());
        output.extend_from_slice(&(self.vectors.len() as u32).to_le_bytes());
        for index in 0..self.vectors.len() {
            let meta = &self.metadata[index];
            write_string(&mut output, &meta.snapshot);
            write_string(&mut output, &meta.digest);
            output.extend_from_slice(&meta.start.to_le_bytes());
            output.extend_from_slice(&meta.end.to_le_bytes());
            output.extend_from_slice(&meta.generation.to_le_bytes());
            output.push(u8::from(meta.tombstone));
            for value in &self.vectors[index] {
                output.extend_from_slice(&value.to_le_bytes());
            }
            output.extend_from_slice(&self.scales[index].to_le_bytes());
            for value in &self.quantized[index] {
                output.push(*value as u8);
            }
        }
        let blake = blake3::hash(&output);
        output.extend_from_slice(blake.as_bytes());
        let sha = Sha256::digest(&output);
        output.extend_from_slice(&sha);
        output
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ModelError> {
        if bytes.len() < 8 + 4 + 4 + 4 + 64 || bytes.len() > 256 * 1024 * 1024 {
            return Err(ModelError::IndexCorrupt("invalid byte length".into()));
        }
        let split = bytes.len() - 64;
        let blake_expected = &bytes[split..split + 32];
        let sha_expected = &bytes[split + 32..];
        let blake_actual = blake3::hash(&bytes[..split]);
        if blake_actual.as_bytes() != blake_expected {
            return Err(ModelError::IndexCorrupt("blake3 digest mismatch".into()));
        }
        let sha_actual = Sha256::digest(&bytes[..split + 32]);
        if sha_actual.as_slice() != sha_expected {
            return Err(ModelError::IndexCorrupt("sha256 digest mismatch".into()));
        }
        let mut reader = Reader {
            data: &bytes[..split],
            position: 0,
        };
        if reader.take(8)? != MAGIC {
            return Err(ModelError::IndexCorrupt("bad magic".into()));
        }
        let version = reader.u32()?;
        if version != FORMAT_VERSION {
            return Err(ModelError::IndexCorrupt(format!(
                "unsupported format version {version}"
            )));
        }
        let dim = reader.u32()? as usize;
        if dim != INDEX_DIM {
            return Err(ModelError::IndexCorrupt(format!(
                "unsupported dimension {dim}"
            )));
        }
        let count = reader.u32()? as usize;
        if count > MAX_VECTORS {
            return Err(ModelError::IndexCorrupt(format!(
                "vector count {count} exceeds limit"
            )));
        }
        let mut index = Self::new();
        for _ in 0..count {
            let snapshot = reader.string()?;
            let digest = reader.string()?;
            let start = reader.u64()?;
            let end = reader.u64()?;
            let generation = reader.u64()?;
            let tombstone = match reader.u8()? {
                0 => false,
                1 => true,
                _ => return Err(ModelError::IndexCorrupt("invalid tombstone flag".into())),
            };
            let mut vector = [0.0f32; INDEX_DIM];
            for slot in &mut vector {
                *slot = reader.f32()?;
                if !slot.is_finite() {
                    return Err(ModelError::IndexCorrupt("non-finite vector value".into()));
                }
            }
            let scale = reader.f32()?;
            let mut quantized = [0i8; INDEX_DIM];
            let raw = reader.take(INDEX_DIM)?;
            for (slot, byte) in quantized.iter_mut().zip(raw) {
                *slot = *byte as i8;
            }
            let (expected_scale, expected_quantized) = quantize_row(&vector);
            if scale.to_bits() != expected_scale.to_bits() || quantized != expected_quantized {
                return Err(ModelError::IndexCorrupt(
                    "quantized matrix does not match FP32 rows".into(),
                ));
            }
            index.vectors.push(vector);
            index.quantized.push(quantized);
            index.scales.push(scale);
            index.metadata.push(VectorMetadata {
                snapshot,
                digest,
                start,
                end,
                generation,
                tombstone,
            });
        }
        if reader.position != reader.data.len() {
            return Err(ModelError::IndexCorrupt("trailing bytes".into()));
        }
        Ok(index)
    }

    pub fn save(&self, path: &Path) -> Result<(), ModelError> {
        std::fs::write(path, self.to_bytes())
            .map_err(|error| ModelError::Unavailable(format!("cannot write index: {error}")))
    }

    pub fn load(path: &Path) -> Result<Self, ModelError> {
        let bytes = std::fs::read(path)
            .map_err(|error| ModelError::Unavailable(format!("cannot read index: {error}")))?;
        Self::from_bytes(&bytes)
    }

    pub fn blake3_digest(&self) -> String {
        blake3::hash(&self.to_bytes()).to_hex().to_string()
    }

    pub fn sha256_digest(&self) -> String {
        let bytes = self.to_bytes();
        format!("{:x}", Sha256::digest(&bytes))
    }
}

fn write_string(output: &mut Vec<u8>, value: &str) {
    output.extend_from_slice(&(value.len() as u32).to_le_bytes());
    output.extend_from_slice(value.as_bytes());
}

fn quantize_row(vector: &[f32; INDEX_DIM]) -> (f32, [i8; INDEX_DIM]) {
    let max_abs = vector
        .iter()
        .fold(0.0f32, |current, value| current.max(value.abs()));
    let scale = max_abs / 127.0;
    let mut quantized = [0i8; INDEX_DIM];
    if scale > 0.0 {
        for (slot, value) in quantized.iter_mut().zip(vector) {
            let scaled = (value / scale).round().clamp(-127.0, 127.0);
            *slot = scaled as i8;
        }
    }
    (scale, quantized)
}

fn dot_i32(left: &[i8; INDEX_DIM], right: &[i8; INDEX_DIM]) -> i32 {
    let mut lanes = [0i32; 8];
    for index in 0..INDEX_DIM {
        lanes[index & 7] += left[index] as i32 * right[index] as i32;
    }
    lanes.into_iter().sum()
}

fn dot_f32(left: &[f32; INDEX_DIM], right: &[f32; INDEX_DIM]) -> f32 {
    let mut lanes = [0.0f32; 8];
    for index in 0..INDEX_DIM {
        lanes[index & 7] += left[index] * right[index];
    }
    lanes.into_iter().sum()
}

struct Reader<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8], ModelError> {
        let end = self
            .position
            .checked_add(length)
            .ok_or_else(|| ModelError::IndexCorrupt("length overflow".into()))?;
        if end > self.data.len() {
            return Err(ModelError::IndexCorrupt("truncated index".into()));
        }
        let slice = &self.data[self.position..end];
        self.position = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, ModelError> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, ModelError> {
        let bytes: [u8; 4] = self
            .take(4)?
            .try_into()
            .map_err(|_| ModelError::IndexCorrupt("truncated u32".into()))?;
        Ok(u32::from_le_bytes(bytes))
    }

    fn u64(&mut self) -> Result<u64, ModelError> {
        let bytes: [u8; 8] = self
            .take(8)?
            .try_into()
            .map_err(|_| ModelError::IndexCorrupt("truncated u64".into()))?;
        Ok(u64::from_le_bytes(bytes))
    }

    fn f32(&mut self) -> Result<f32, ModelError> {
        let bytes: [u8; 4] = self
            .take(4)?
            .try_into()
            .map_err(|_| ModelError::IndexCorrupt("truncated f32".into()))?;
        Ok(f32::from_le_bytes(bytes))
    }

    fn string(&mut self) -> Result<String, ModelError> {
        let length = self.u32()? as usize;
        if length > 4096 {
            return Err(ModelError::IndexCorrupt("metadata string too long".into()));
        }
        let bytes = self.take(length)?;
        String::from_utf8(bytes.to_vec())
            .map_err(|_| ModelError::IndexCorrupt("metadata is not UTF-8".into()))
    }
}
