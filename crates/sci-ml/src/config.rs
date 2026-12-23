//! Versioned manifest, feature statistics and calibration contracts.

use crate::error::ModelError;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const FEATURE_DIM: usize = 328;
pub const BLAST_FEATURE_DIM: usize = 16;
pub const IR_FEATURE_DIM: usize = 24;
pub const QUALITY_FEATURE_DIM: usize = 24;
pub const MODALITY_DIM: usize = 8;
pub const EMBEDDING_DIM: usize = 768;
pub const PROJECTED_DIM: usize = 128;
pub const SITE_DIM: usize = 32;
pub const SITE_HIDDEN_DIM: usize = 64;
pub const POOLED_DIM: usize = 256;
pub const CONTEXT_DIM: usize = 8;
pub const COST_CLASSES: usize = 7;
pub const COST_QUANTILES: usize = 5;
pub const COST_FLAGS: usize = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestFile {
    pub path: String,
    pub size_bytes: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    /// Bundle ABI: 1 for historical bundles (`abi` absent or 1), 2 for v2.
    pub abi: u32,
    pub model_name: String,
    pub artifact_type: String,
    pub ir_version: String,
    pub git_commit: Option<String>,
    pub created_at_utc: Option<String>,
    pub files: Vec<ManifestFile>,
}

#[derive(Deserialize)]
struct RawManifest {
    model_name: String,
    artifact_type: String,
    ir_version: Value,
    #[serde(default)]
    git_commit: Option<String>,
    #[serde(default)]
    created_at_utc: Option<String>,
    files: Vec<RawManifestFile>,
}

#[derive(Deserialize)]
struct RawManifestFile {
    path: String,
    size_bytes: u64,
    sha256: String,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

pub fn is_sha256_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub fn parse_manifest(bytes: &[u8]) -> Result<Manifest, ModelError> {
    crate::v2::reject_duplicate_keys(bytes).map_err(ModelError::ManifestInvalid)?;
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| ModelError::ManifestInvalid(error.to_string()))?;
    match value.get("abi") {
        None => parse_manifest_v1(bytes),
        Some(abi) if abi.as_u64() == Some(1) => parse_manifest_v1(bytes),
        Some(abi) if abi.as_u64() == Some(2) => parse_manifest_v2(bytes),
        Some(abi) => Err(ModelError::ManifestInvalid(format!(
            "unsupported manifest abi {abi}"
        ))),
    }
}

fn parse_manifest_v2(bytes: &[u8]) -> Result<Manifest, ModelError> {
    let raw: crate::v2::RawManifestV2 = serde_json::from_slice(bytes)
        .map_err(|error| ModelError::ManifestInvalid(error.to_string()))?;
    let invalid = |reason: &str| Err(ModelError::ManifestInvalid(reason.to_owned()));
    if raw.abi != crate::v2::ABI_V2 || raw.ir_version != "2" {
        return invalid("an ABI v2 manifest requires abi 2 and ir_version \"2\"");
    }
    if raw.model_name.trim().is_empty()
        || raw.git_commit.trim().is_empty()
        || raw.created_at_utc.trim().is_empty()
    {
        return invalid("model_name, git_commit and created_at_utc must not be empty");
    }
    if raw.artifact_type != "onnx" {
        return invalid("artifact_type must be onnx");
    }
    let mut files = Vec::with_capacity(raw.files.len());
    for file in raw.files {
        validate_relative_path(&file.path)?;
        if file.size_bytes == 0 {
            return invalid("empty ABI v2 file");
        }
        if file.path.contains('/') {
            return Err(ModelError::PathTraversal(file.path));
        }
        if !is_sha256_hex(&file.sha256) || file.sha256.bytes().any(|b| b.is_ascii_uppercase()) {
            return Err(ModelError::ManifestInvalid(format!(
                "invalid sha256 for {}",
                file.path
            )));
        }
        files.push(ManifestFile {
            path: file.path,
            size_bytes: file.size_bytes,
            sha256: file.sha256,
        });
    }
    crate::v2::validate_v2_files(&files.iter().map(|f| f.path.clone()).collect::<Vec<_>>())?;
    Ok(Manifest {
        abi: crate::v2::ABI_V2,
        model_name: raw.model_name,
        artifact_type: raw.artifact_type,
        ir_version: raw.ir_version,
        git_commit: Some(raw.git_commit),
        created_at_utc: Some(raw.created_at_utc),
        files,
    })
}

fn parse_manifest_v1(bytes: &[u8]) -> Result<Manifest, ModelError> {
    let raw: RawManifest = serde_json::from_slice(bytes)
        .map_err(|error| ModelError::ManifestInvalid(error.to_string()))?;
    if raw.model_name.trim().is_empty() {
        return Err(ModelError::ManifestInvalid(
            "model_name must not be empty".into(),
        ));
    }
    if raw.artifact_type != "onnx" {
        return Err(ModelError::ManifestInvalid(
            "artifact_type must be onnx".into(),
        ));
    }
    let ir_version = match raw.ir_version {
        Value::String(text) => text,
        Value::Number(number) => number.to_string(),
        _ => {
            return Err(ModelError::ManifestInvalid(
                "ir_version must be a string or integer".into(),
            ))
        }
    };
    if ir_version != "1" {
        return Err(ModelError::ManifestInvalid(format!(
            "unsupported artifact ir_version {ir_version}"
        )));
    }
    if raw.files.is_empty() {
        return Err(ModelError::ManifestInvalid(
            "manifest must list model files".into(),
        ));
    }
    let mut seen = BTreeSet::new();
    let mut files = Vec::with_capacity(raw.files.len());
    for file in raw.files {
        validate_relative_path(&file.path)?;
        if !seen.insert(file.path.clone()) {
            return Err(ModelError::ManifestInvalid(format!(
                "duplicate manifest entry {}",
                file.path
            )));
        }
        if !is_sha256_hex(&file.sha256) {
            return Err(ModelError::ManifestInvalid(format!(
                "invalid sha256 for {}",
                file.path
            )));
        }
        files.push(ManifestFile {
            path: file.path,
            size_bytes: file.size_bytes,
            sha256: file.sha256.to_ascii_lowercase(),
        });
    }
    Ok(Manifest {
        abi: 1,
        model_name: raw.model_name,
        artifact_type: raw.artifact_type,
        ir_version,
        git_commit: raw.git_commit,
        created_at_utc: raw.created_at_utc,
        files,
    })
}

pub fn validate_relative_path(path: &str) -> Result<(), ModelError> {
    if path.is_empty() || path.starts_with('/') || path.starts_with('\\') {
        return Err(ModelError::PathTraversal(path.to_owned()));
    }
    if path.contains('\\') || path.contains('\0') {
        return Err(ModelError::PathTraversal(path.to_owned()));
    }
    let mut depth = 0usize;
    for component in path.split('/') {
        match component {
            "" | "." | ".." => return Err(ModelError::PathTraversal(path.to_owned())),
            part if part.starts_with('/') => {
                return Err(ModelError::PathTraversal(path.to_owned()))
            }
            _ => depth += 1,
        }
    }
    if depth == 0 {
        return Err(ModelError::PathTraversal(path.to_owned()));
    }
    // Reject drive-letter or URLs disguised as relative names.
    if path.contains(':') {
        return Err(ModelError::PathTraversal(path.to_owned()));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub struct FeatureSpec {
    pub version: String,
    pub names: Vec<String>,
    pub dimensions: BTreeMap<String, usize>,
    pub mean: Vec<f32>,
    pub std: Vec<f32>,
}

impl FeatureSpec {
    pub fn parse(bytes: &[u8]) -> Result<Self, ModelError> {
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|error| ModelError::FeaturesInvalid(error.to_string()))?;
        let object = value
            .as_object()
            .ok_or_else(|| ModelError::FeaturesInvalid("expected an object".into()))?;
        let version = object
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("F1/1")
            .to_owned();
        let names = match object
            .get("feature_names")
            .or_else(|| object.get("names"))
            .or_else(|| object.get("order"))
        {
            Some(Value::Array(items)) => {
                let mut names = Vec::with_capacity(items.len());
                for item in items {
                    let name = item.as_str().ok_or_else(|| {
                        ModelError::FeaturesInvalid("feature names must be strings".into())
                    })?;
                    if name.is_empty() {
                        return Err(ModelError::FeaturesInvalid(
                            "feature name must not be empty".into(),
                        ));
                    }
                    names.push(name.to_owned());
                }
                names
            }
            Some(_) => {
                return Err(ModelError::FeaturesInvalid(
                    "feature_names must be an array".into(),
                ))
            }
            None => (0..FEATURE_DIM).map(|index| format!("f{index}")).collect(),
        };
        if names.len() != FEATURE_DIM {
            return Err(ModelError::FeaturesInvalid(format!(
                "expected {FEATURE_DIM} feature names, got {}",
                names.len()
            )));
        }
        let mut dimensions = BTreeMap::new();
        let expected = [
            ("x", FEATURE_DIM),
            ("embeddings", EMBEDDING_DIM),
            ("projected", PROJECTED_DIM),
            ("maxsim", 8),
            ("blast", BLAST_FEATURE_DIM),
            ("ir", IR_FEATURE_DIM),
            ("quality", QUALITY_FEATURE_DIM),
            ("modalities", MODALITY_DIM),
            ("site", SITE_DIM),
            ("hidden", SITE_HIDDEN_DIM),
            ("pooled", POOLED_DIM),
            ("context", CONTEXT_DIM),
            ("classes", COST_CLASSES),
            ("quantiles", COST_QUANTILES),
            ("flags", COST_FLAGS),
        ];
        if let Some(raw_dimensions) = object.get("dimensions").or_else(|| object.get("dims")) {
            let map = raw_dimensions.as_object().ok_or_else(|| {
                ModelError::FeaturesInvalid("dimensions must be an object".into())
            })?;
            for (key, value) in map {
                let dimension = value
                    .as_u64()
                    .and_then(|value| usize::try_from(value).ok())
                    .ok_or_else(|| {
                        ModelError::FeaturesInvalid(format!(
                            "dimension {key} must be a non-negative integer"
                        ))
                    })?;
                if dimension == 0 {
                    return Err(ModelError::FeaturesInvalid(format!(
                        "dimension {key} must be positive"
                    )));
                }
                dimensions.insert(key.clone(), dimension);
            }
            for (key, required) in expected {
                if let Some(actual) = dimensions.get(key) {
                    if *actual != required {
                        return Err(ModelError::FeaturesInvalid(format!(
                            "dimension {key} must be {required}, got {actual}"
                        )));
                    }
                }
            }
            if !dimensions.contains_key("x") {
                return Err(ModelError::FeaturesInvalid(
                    "dimensions must include x".into(),
                ));
            }
        } else {
            for (key, required) in expected {
                dimensions.insert(key.to_owned(), required);
            }
        }
        let mean = parse_float_vector(
            object
                .get("mean")
                .or_else(|| object.get("means"))
                .or_else(|| object.get("train_mean")),
            "mean",
            FEATURE_DIM,
        )?;
        let std = parse_float_vector(
            object
                .get("std")
                .or_else(|| object.get("stds"))
                .or_else(|| object.get("stddev"))
                .or_else(|| object.get("train_std")),
            "std",
            FEATURE_DIM,
        )?;
        for (index, value) in std.iter().enumerate() {
            if !value.is_finite() || *value <= 0.0 {
                return Err(ModelError::FeaturesInvalid(format!(
                    "std[{index}] must be finite and positive"
                )));
            }
        }
        Ok(Self {
            version,
            names,
            dimensions,
            mean,
            std,
        })
    }

    /// Deterministic z-score normalization followed by zeroing masked slots.
    pub fn normalize(&self, raw: &[f32], valid: &[f32]) -> Result<Vec<f32>, ModelError> {
        if raw.len() != FEATURE_DIM || valid.len() != FEATURE_DIM {
            return Err(ModelError::InvalidInput(format!(
                "pair features require {FEATURE_DIM} raw and valid entries"
            )));
        }
        let mut normalized = Vec::with_capacity(FEATURE_DIM);
        for index in 0..FEATURE_DIM {
            let mask = valid[index];
            if !mask.is_finite() {
                return Err(ModelError::InvalidInput(format!(
                    "valid[{index}] must be finite"
                )));
            }
            if mask <= 0.0 {
                normalized.push(0.0);
                continue;
            }
            let value = (raw[index] - self.mean[index]) / self.std[index];
            if !value.is_finite() {
                return Err(ModelError::InvalidInput(format!(
                    "raw[{index}] produced a non-finite normalized value"
                )));
            }
            normalized.push(value);
        }
        Ok(normalized)
    }
}

fn parse_float_vector(
    value: Option<&Value>,
    name: &str,
    expected: usize,
) -> Result<Vec<f32>, ModelError> {
    let items = value
        .and_then(Value::as_array)
        .ok_or_else(|| ModelError::FeaturesInvalid(format!("{name} must be an array")))?;
    if items.len() != expected {
        return Err(ModelError::FeaturesInvalid(format!(
            "{name} must have {expected} entries, got {}",
            items.len()
        )));
    }
    let mut output = Vec::with_capacity(expected);
    for (index, item) in items.iter().enumerate() {
        let number = item.as_f64().ok_or_else(|| {
            ModelError::FeaturesInvalid(format!("{name}[{index}] must be a number"))
        })?;
        let value = number as f32;
        if !value.is_finite() {
            return Err(ModelError::FeaturesInvalid(format!(
                "{name}[{index}] must be finite"
            )));
        }
        output.push(value);
    }
    Ok(output)
}

#[derive(Clone, Debug, PartialEq)]
pub struct RouteCalibration {
    pub temperature: f32,
    pub temperature_f: f32,
    pub tau: f32,
    pub max_f: f32,
    pub q_pair_r0_r3: [f32; 4],
    pub q_cost: [f32; 5],
    pub audit_passed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Calibration {
    pub abi: u32,
    pub opset: u32,
    pub normalizer_version: String,
    pub blast_version: u32,
    pub cost_catalog: String,
    pub encoder_sha256: String,
    pub split_sha256: String,
    pub alpha: f32,
    pub routes: BTreeMap<String, RouteCalibration>,
    pub route_name: String,
}

#[derive(Deserialize)]
struct RawCalibration {
    abi: u32,
    opset: u32,
    normalizer_version: String,
    blast_version: u32,
    cost_catalog: String,
    encoder_sha256: String,
    split_sha256: String,
    alpha: f32,
    routes: BTreeMap<String, RawRoute>,
}

#[derive(Deserialize)]
struct RawRoute {
    temperature: f32,
    temperature_f: f32,
    tau: f32,
    max_f: f32,
    q_pair_r0_r3: Vec<f32>,
    q_cost: Vec<f32>,
    audit_passed: bool,
}

impl Calibration {
    pub fn parse(bytes: &[u8]) -> Result<Self, ModelError> {
        let raw: RawCalibration = serde_json::from_slice(bytes)
            .map_err(|error| ModelError::CalibrationInvalid(error.to_string()))?;
        if raw.abi != 1 {
            return Err(ModelError::CalibrationInvalid(format!(
                "abi must be 1, got {}",
                raw.abi
            )));
        }
        if raw.opset != 17 {
            return Err(ModelError::CalibrationInvalid(format!(
                "opset must be 17, got {}",
                raw.opset
            )));
        }
        for (name, value) in [
            ("normalizer_version", &raw.normalizer_version),
            ("cost_catalog", &raw.cost_catalog),
        ] {
            if value.trim().is_empty() {
                return Err(ModelError::CalibrationInvalid(format!(
                    "{name} must not be empty"
                )));
            }
        }
        if raw.blast_version == 0 {
            return Err(ModelError::CalibrationInvalid(
                "blast_version must be positive".into(),
            ));
        }
        for (name, digest) in [
            ("encoder_sha256", &raw.encoder_sha256),
            ("split_sha256", &raw.split_sha256),
        ] {
            if !is_sha256_hex(digest) {
                return Err(ModelError::CalibrationInvalid(format!(
                    "{name} must be a 64-hex digest"
                )));
            }
        }
        if !raw.alpha.is_finite() || raw.alpha <= 0.0 || raw.alpha >= 1.0 {
            return Err(ModelError::CalibrationInvalid(
                "alpha must be in (0, 1)".into(),
            ));
        }
        if raw.routes.is_empty() {
            return Err(ModelError::CalibrationInvalid(
                "at least one route is required".into(),
            ));
        }
        let mut routes = BTreeMap::new();
        for (name, route) in raw.routes {
            if !route.temperature.is_finite() || route.temperature <= 0.0 {
                return Err(ModelError::CalibrationInvalid(format!(
                    "route {name}: temperature must be positive"
                )));
            }
            if !route.temperature_f.is_finite() || route.temperature_f <= 0.0 {
                return Err(ModelError::CalibrationInvalid(format!(
                    "route {name}: temperature_f must be positive"
                )));
            }
            if !route.tau.is_finite() || route.tau <= 0.0 || route.tau >= 1.0 {
                return Err(ModelError::CalibrationInvalid(format!(
                    "route {name}: tau must be in (0, 1)"
                )));
            }
            if !route.max_f.is_finite() || !(0.0..=1.0).contains(&route.max_f) {
                return Err(ModelError::CalibrationInvalid(format!(
                    "route {name}: max_f must be in [0, 1]"
                )));
            }
            if route.q_pair_r0_r3.len() != 4 {
                return Err(ModelError::CalibrationInvalid(format!(
                    "route {name}: q_pair_r0_r3 must have 4 entries"
                )));
            }
            let mut q_pair = [0.0f32; 4];
            for (slot, value) in route.q_pair_r0_r3.iter().enumerate() {
                if !value.is_finite() || !(0.0..=1.0).contains(value) {
                    return Err(ModelError::CalibrationInvalid(format!(
                        "route {name}: q_pair_r0_r3[{slot}] must be in [0, 1]"
                    )));
                }
                q_pair[slot] = *value;
            }
            if route.q_cost.len() != 5 {
                return Err(ModelError::CalibrationInvalid(format!(
                    "route {name}: q_cost must have 5 entries"
                )));
            }
            let mut q_cost = [0.0f32; 5];
            for (slot, value) in route.q_cost.iter().enumerate() {
                if !value.is_finite() || *value < 0.0 {
                    return Err(ModelError::CalibrationInvalid(format!(
                        "route {name}: q_cost[{slot}] must be finite and non-negative"
                    )));
                }
                q_cost[slot] = *value;
            }
            routes.insert(
                name,
                RouteCalibration {
                    temperature: route.temperature,
                    temperature_f: route.temperature_f,
                    tau: route.tau,
                    max_f: route.max_f,
                    q_pair_r0_r3: q_pair,
                    q_cost,
                    audit_passed: route.audit_passed,
                },
            );
        }
        let route_name = if routes.contains_key("full-fp32") {
            "full-fp32".to_owned()
        } else if routes.len() == 1 {
            routes.keys().next().expect("non-empty routes").clone()
        } else {
            return Err(ModelError::CalibrationInvalid(
                "route full-fp32 is required when multiple routes exist".into(),
            ));
        };
        let selected = &routes[&route_name];
        if !selected.audit_passed {
            return Err(ModelError::AuditFailed(format!(
                "route {route_name} has audit_passed == false"
            )));
        }
        Ok(Self {
            abi: raw.abi,
            opset: raw.opset,
            normalizer_version: raw.normalizer_version,
            blast_version: raw.blast_version,
            cost_catalog: raw.cost_catalog,
            encoder_sha256: raw.encoder_sha256.to_ascii_lowercase(),
            split_sha256: raw.split_sha256.to_ascii_lowercase(),
            alpha: raw.alpha,
            routes,
            route_name,
        })
    }

    pub fn route(&self) -> &RouteCalibration {
        &self.routes[&self.route_name]
    }
}
