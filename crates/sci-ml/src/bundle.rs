//! Immutable ONNX model bundle (ABI v1 and v2), calibration and inference
//! post-processing.
//!
//! The manifest `abi` selects the parser explicitly: `abi` absent or 1 loads
//! the historical v1 bundle (six files, four graphs); `abi: 2` loads the v2
//! bundle (seven files, five graphs) of
//! `docs/research/sota-v2-perf-cost-and-abi-v2.md` §4. An invalid v2 bundle
//! never falls back to v1.
//!
//! Accepted graph signatures (batch 1, FP32, opset 17):
//!
//! | graph | inputs | outputs (v1) | outputs (v2) |
//! |---|---|---|---|
//! | `project.onnx` | `embedding[1,768]` | `projected[1,128]` | same |
//! | `pair.onnx` | `x[1,328]`, `valid[1,328]`, `modalities[1,8]` | `logits[1,2]` | same |
//! | `span.onnx` (v2) | pair inputs + `span[1,16]`, `span_valid[1,16]` | — | `span_logits[1,3]` |
//! | `site.onnx` | `site[1,32]`, `valid[1,32]` | `hidden[1,64]` | `hidden[1,64]`, `hotspot_logit[1,1]` |
//! | `cost.onnx` | `pooled[1,256]`, `context[1,8]`, `valid[1,8]` | `classes[1,2,7]`, `quantiles[1,5,3]`, `flags[1,2]` | v1 outputs + `action_logit[1,1]` |
//!
//! In v2, `flags` must depend on `pooled` (the v1 flag head only read the
//! masked context): at load, every flag row must react to at least one pooled
//! coordinate, and a masked context (`valid = 0`) must not change any output.

use crate::config::{
    parse_manifest, sha256_hex, Calibration, FeatureSpec, Manifest, BLAST_FEATURE_DIM, CONTEXT_DIM,
    COST_CLASSES, COST_FLAGS, COST_QUANTILES, EMBEDDING_DIM, FEATURE_DIM, IR_FEATURE_DIM,
    MODALITY_DIM, POOLED_DIM, PROJECTED_DIM, QUALITY_FEATURE_DIM, SITE_DIM, SITE_HIDDEN_DIM,
};
use crate::error::ModelError;
use crate::onnx::{
    validate_onnx, ModelAbi, OnnxGraph, COST_ABI, COST_V2_ABI, PAIR_ABI, PROJECT_ABI, SITE_ABI,
    SITE_V2_ABI, SPAN_ABI,
};
use crate::v2::{CalibrationV2, FeaturesV2, SPAN_CLASSES, SPAN_DIM, SPAN_LOG1P, V2_FILES};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const DEFAULT_BUNDLE_BUDGET_BYTES: u64 = 128 * 1024 * 1024;
const MANIFEST_LIMIT_BYTES: u64 = 4 * 1024 * 1024;
const REQUIRED_FILES: [&str; 6] = [
    "features.json",
    "calibration.json",
    "project.onnx",
    "pair.onnx",
    "site.onnx",
    "cost.onnx",
];

#[derive(Clone)]
pub struct ModelBundle {
    pub manifest: Manifest,
    pub features: FeatureSpec,
    pub calibration: Calibration,
    pub manifest_digest: String,
    pub file_digests: BTreeMap<String, String>,
    project: OnnxGraph,
    pair: OnnxGraph,
    site: OnnxGraph,
    cost: OnnxGraph,
    v2: Option<V2Parts>,
}

/// Graphs and documents that only exist in an ABI v2 bundle.
#[derive(Clone)]
struct V2Parts {
    features: FeaturesV2,
    calibration: CalibrationV2,
    span: OnnxGraph,
    /// Graph hotspot head, when the bundle ships `hotspot.bin`.
    hotspot: Option<crate::hotspot::HotspotModel>,
}

/// Calibrated output of `span.onnx` (ABI v2).
#[derive(Clone, Debug, PartialEq)]
pub struct SpanPrediction {
    pub logits: [f32; SPAN_CLASSES],
    pub p_local: f32,
    pub p_indeterminate: f32,
    /// Ranking score only: it never lifts a Rust factorization ineligibility.
    pub p_factorizable: f32,
    pub local_match: Option<bool>,
    pub factorizable_rank: bool,
    pub digest: String,
}

/// One head of the served ABI v2 cascade over the resolution views R1..R3.
#[derive(Clone, Debug, PartialEq)]
pub struct HeadDecision {
    /// Aggregated calibrated probability (clone for the pair head, local match for span).
    pub p: f32,
    pub confidence: f32,
    /// Smallest indeterminate probability across the views.
    pub u: f32,
    /// Guaranteed verdict, `None` when the cascade abstains.
    pub decision: Option<bool>,
    pub contradiction: bool,
    /// Why the cascade abstains; `None` when it decides.
    pub reason: Option<String>,
}

impl HeadDecision {
    fn new(vote: &crate::v2::Vote, policy: &crate::v2::Binary, what: &str) -> Self {
        let (p, u) = (vote.probability, vote.uncertainty);
        let q = policy.q_r0_r3[3];
        let reason = if vote.decision.is_some() {
            None
        } else if vote.contradiction {
            Some("the resolution views disagree on the direction of the verdict".to_owned())
        } else if u > policy.max_f {
            Some(format!(
                "indeterminate probability {u:.3} exceeds the limit {:.3}",
                policy.max_f
            ))
        } else if vote.labels == 2 {
            Some(format!(
                "{what} probability {p:.3} is under the alert threshold {:.3}",
                policy.tau
            ))
        } else {
            Some(format!(
                "{what} probability {p:.3} is between the guaranteed bounds {q:.3} and {:.3}",
                1. - q
            ))
        };
        Self {
            p: p as f32,
            confidence: vote.confidence as f32,
            u: u as f32,
            decision: vote.decision,
            contradiction: vote.contradiction,
            reason,
        }
    }
}

/// Served decision of an ABI v2 bundle for one compared pair of fragments.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewsDecision {
    pub pair: HeadDecision,
    pub span: HeadDecision,
    /// Calibrated factorization probability of the full view.
    pub p_factorizable: f32,
    /// Local match decided and factorization probability over its threshold.
    pub factorizable: bool,
    /// Full-view (R3) outputs, before the cascade.
    pub pair_view: PairViewOutput,
    pub span_view: SpanPrediction,
    pub digest: String,
}

impl std::fmt::Debug for ModelBundle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelBundle")
            .field("model_name", &self.manifest.model_name)
            .field("manifest_digest", &self.manifest_digest)
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProjectionResult {
    pub raw: [f32; 128],
    pub projected: Option<[f32; 128]>,
    pub norm: f32,
    pub digest: String,
    pub reason: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PairView {
    pub x: [f32; FEATURE_DIM],
    pub valid: [f32; FEATURE_DIM],
    pub modalities: [f32; MODALITY_DIM],
}

impl PairView {
    pub fn new(
        x: [f32; FEATURE_DIM],
        valid: [f32; FEATURE_DIM],
        modalities: [f32; MODALITY_DIM],
    ) -> Self {
        Self {
            x,
            valid,
            modalities,
        }
    }

    pub fn zero() -> Self {
        Self {
            x: [0.0; FEATURE_DIM],
            valid: [0.0; FEATURE_DIM],
            modalities: [0.0; MODALITY_DIM],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PairViewOutput {
    pub logits: [f32; 2],
    pub p_clone: f32,
    pub p_indeterminate: f32,
    pub confidence: f32,
    pub digest: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PairPrediction {
    pub views: Vec<PairViewOutput>,
    pub level: usize,
    pub confidences: Vec<f32>,
    pub p: Option<f32>,
    pub confidence: f32,
    pub p_indeterminate: f32,
    pub u: f32,
    pub sign: Option<i8>,
    pub contradiction: bool,
    pub similarity_pct: Option<f32>,
    pub is_duplicate: Option<bool>,
    pub abstained: bool,
    pub reason: Option<String>,
    pub digest: String,
    pub audit_passed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CostInput {
    pub pooled: [f32; POOLED_DIM],
    pub context: [f32; CONTEXT_DIM],
    pub valid: [f32; CONTEXT_DIM],
    pub opaque_dominant: bool,
}

impl CostInput {
    pub fn new(
        pooled: [f32; POOLED_DIM],
        context: [f32; CONTEXT_DIM],
        valid: [f32; CONTEXT_DIM],
        opaque_dominant: bool,
    ) -> Self {
        Self {
            pooled,
            context,
            valid,
            opaque_dominant,
        }
    }

    pub fn zero() -> Self {
        Self {
            pooled: [0.0; POOLED_DIM],
            context: [0.0; CONTEXT_DIM],
            valid: [0.0; CONTEXT_DIM],
            opaque_dominant: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuantileEstimate {
    pub median: f32,
    pub lower: f32,
    pub upper: f32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CostVerdict {
    Unknown,
    AlreadyOptimal,
    ImprovementCandidate,
}

impl CostVerdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "UNKNOWN",
            Self::AlreadyOptimal => "ALREADY_OPTIMAL",
            Self::ImprovementCandidate => "IMPROVEMENT_CANDIDATE",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CostPrediction {
    pub classes: Option<[[f32; COST_CLASSES]; 2]>,
    pub cpu_class: Option<usize>,
    pub peak_class: Option<usize>,
    pub quantiles: Option<[QuantileEstimate; COST_QUANTILES]>,
    pub prob_already_optimal: f32,
    pub uncertainty: f32,
    pub verdict: CostVerdict,
    /// Calibrated `action_logit` probability (ABI v2 only).
    pub prob_action: Option<f32>,
    pub eligible_alert: bool,
    pub opaque_dominant: bool,
    pub recommendation: Option<String>,
    pub digest: String,
    pub reason: Option<String>,
}

impl ModelBundle {
    pub fn load(dir: &Path) -> Result<Self, ModelError> {
        Self::load_with_budget(dir, DEFAULT_BUNDLE_BUDGET_BYTES)
    }

    pub fn load_with_budget(dir: &Path, max_total_bytes: u64) -> Result<Self, ModelError> {
        if !dir.exists() {
            return Err(ModelError::Unavailable(format!(
                "model directory {} does not exist",
                dir.display()
            )));
        }
        if !dir.is_dir() {
            return Err(ModelError::Unavailable(format!(
                "model path {} is not a directory",
                dir.display()
            )));
        }
        let root = dir
            .canonicalize()
            .map_err(|error| ModelError::Unavailable(format!("{}: {error}", dir.display())))?;
        let manifest_path = root.join("manifest.json");
        let manifest_meta = std::fs::symlink_metadata(&manifest_path)
            .map_err(|error| ModelError::Unavailable(format!("missing manifest.json: {error}")))?;
        if manifest_meta.file_type().is_symlink() {
            return Err(ModelError::SymlinkEscape("manifest.json".into()));
        }
        if manifest_meta.len() > MANIFEST_LIMIT_BYTES {
            return Err(ModelError::BudgetExceeded(
                "manifest.json exceeds the manifest budget".into(),
            ));
        }
        let manifest_bytes = std::fs::read(&manifest_path)
            .map_err(|error| ModelError::ManifestInvalid(error.to_string()))?;
        let manifest = parse_manifest(&manifest_bytes)?;
        let v2 = manifest.abi == crate::v2::ABI_V2;
        let required: &[&str] = if v2 { &V2_FILES } else { &REQUIRED_FILES };
        let listed: BTreeSet<&str> = manifest
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        for &required in required {
            if !listed.contains(required) {
                return Err(ModelError::ManifestInvalid(format!(
                    "manifest is missing required file {required}"
                )));
            }
        }
        let max_total_bytes = if v2 {
            max_total_bytes.min(DEFAULT_BUNDLE_BUDGET_BYTES)
        } else {
            max_total_bytes
        };
        let mut declared_total = 0u64;
        for file in &manifest.files {
            declared_total = declared_total
                .checked_add(file.size_bytes)
                .ok_or_else(|| ModelError::BudgetExceeded("size sum overflow".into()))?;
            if declared_total > max_total_bytes {
                return Err(ModelError::BudgetExceeded(format!(
                    "declared bundle size {declared_total} exceeds budget {max_total_bytes}"
                )));
            }
        }
        let mut contents: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut file_digests = BTreeMap::new();
        for file in &manifest.files {
            if v2 && root.join(&file.path).is_symlink() {
                return Err(ModelError::SymlinkEscape(file.path.clone()));
            }
            let path = secure_join(&root, &file.path)?;
            let meta = std::fs::metadata(&path)
                .map_err(|error| ModelError::ManifestInvalid(format!("{}: {error}", file.path)))?;
            if !meta.is_file() {
                return Err(ModelError::ManifestInvalid(format!(
                    "{} is not a regular file",
                    file.path
                )));
            }
            let actual_size = meta.len();
            if actual_size != file.size_bytes {
                return Err(ModelError::SizeMismatch {
                    path: file.path.clone(),
                    expected: file.size_bytes,
                    actual: actual_size,
                });
            }
            if actual_size > max_total_bytes {
                return Err(ModelError::BudgetExceeded(format!(
                    "{} exceeds bundle budget",
                    file.path
                )));
            }
            let bytes = std::fs::read(&path)
                .map_err(|error| ModelError::ManifestInvalid(format!("{}: {error}", file.path)))?;
            if bytes.len() as u64 != file.size_bytes {
                return Err(ModelError::SizeMismatch {
                    path: file.path.clone(),
                    expected: file.size_bytes,
                    actual: bytes.len() as u64,
                });
            }
            let digest = sha256_hex(&bytes);
            if digest != file.sha256 {
                return Err(ModelError::DigestMismatch {
                    path: file.path.clone(),
                    expected: file.sha256.clone(),
                    actual: digest,
                });
            }
            file_digests.insert(file.path.clone(), digest);
            if required.contains(&file.path.as_str())
                || (v2 && file.path == crate::hotspot::HOTSPOT_FILE)
            {
                contents.insert(file.path.clone(), bytes);
            }
        }
        let features_bytes = contents
            .get("features.json")
            .ok_or_else(|| ModelError::ManifestInvalid("features.json missing".into()))?;
        let calibration_bytes = contents
            .get("calibration.json")
            .ok_or_else(|| ModelError::ManifestInvalid("calibration.json missing".into()))?;
        let (features, calibration, documents) = if v2 {
            let features = FeaturesV2::parse(features_bytes)?;
            let calibration = CalibrationV2::parse(calibration_bytes)?;
            if calibration.features_sha256 != sha256_hex(features_bytes) {
                return Err(ModelError::CalibrationInvalid(
                    "features_sha256 does not match features.json".into(),
                ));
            }
            (
                features.pair_spec(),
                calibration.v1_view(),
                Some((features, calibration)),
            )
        } else {
            (
                FeatureSpec::parse(features_bytes)?,
                Calibration::parse(calibration_bytes)?,
                None,
            )
        };
        let load_graph = |name: &str, abi: &ModelAbi| -> Result<OnnxGraph, ModelError> {
            let bytes = contents
                .get(name)
                .ok_or_else(|| ModelError::ManifestInvalid(format!("{name} missing")))?;
            // Validate once with a readable error before tract consumes bytes.
            validate_onnx(bytes, abi)?;
            if v2 {
                crate::onnx::canonical_v2(bytes, name).map_err(ModelError::OnnxInvalid)?;
            }
            OnnxGraph::load(bytes, abi)
        };
        let project = load_graph("project.onnx", &PROJECT_ABI)?;
        let pair = load_graph("pair.onnx", &PAIR_ABI)?;
        let site = load_graph("site.onnx", if v2 { &SITE_V2_ABI } else { &SITE_ABI })?;
        let cost = load_graph("cost.onnx", if v2 { &COST_V2_ABI } else { &COST_ABI })?;
        let v2 = match documents {
            Some((features, calibration)) => {
                check_cost_v2(&cost)?;
                Some(V2Parts {
                    features,
                    calibration,
                    span: load_graph("span.onnx", &SPAN_ABI)?,
                    hotspot: contents
                        .get(crate::hotspot::HOTSPOT_FILE)
                        .map(|bytes| crate::hotspot::HotspotModel::parse(bytes))
                        .transpose()?,
                })
            }
            None => None,
        };
        let manifest_digest = blake3::hash(&manifest_bytes).to_hex().to_string();
        Ok(Self {
            manifest,
            features,
            calibration,
            manifest_digest,
            file_digests,
            project,
            pair,
            site,
            cost,
            v2,
        })
    }

    /// Bundle ABI version (1 or 2).
    pub fn abi(&self) -> u32 {
        self.manifest.abi
    }

    /// `features.json` v2, for ABI v2 bundles.
    pub fn features_v2(&self) -> Option<&FeaturesV2> {
        self.v2.as_ref().map(|parts| &parts.features)
    }

    /// `calibration.json` v2, for ABI v2 bundles.
    pub fn calibration_v2(&self) -> Option<&CalibrationV2> {
        self.v2.as_ref().map(|parts| &parts.calibration)
    }

    /// Graph hotspot head of an ABI v2 bundle that ships `hotspot.bin`.
    pub fn hotspot(&self) -> Option<&crate::hotspot::HotspotModel> {
        self.v2.as_ref()?.hotspot.as_ref()
    }

    /// The active route passed its audit. Loading already refuses any other
    /// bundle; callers may still check before relying on an ML signal.
    pub fn certified(&self) -> bool {
        self.route().audit_passed
    }

    /// Execute an audited ABI v2 graph on normalized rows in contract order.
    /// Returns flattened raw FP32 outputs, before any policy decisions.
    pub fn run_v2(&self, name: &str, rows: &[Vec<f32>]) -> Result<Vec<Vec<f32>>, ModelError> {
        let parts = self
            .v2
            .as_ref()
            .ok_or_else(|| ModelError::Unavailable("requires ABI v2".into()))?;
        let (graph, abi) = match name {
            "project" => (&self.project, PROJECT_ABI),
            "pair" => (&self.pair, PAIR_ABI),
            "span" => (&parts.span, SPAN_ABI),
            "site" => (&self.site, SITE_V2_ABI),
            "cost" => (&self.cost, COST_V2_ABI),
            _ => return Err(ModelError::InvalidInput("unknown graph".into())),
        };
        if rows.len() != abi.inputs.len() {
            return Err(ModelError::InvalidInput("input count".into()));
        }
        for ((key, _), row) in abi.inputs.iter().zip(rows) {
            if matches!(*key, "valid" | "modalities" | "span_valid")
                && row.iter().any(|&v| v != 0. && v != 1.)
            {
                return Err(ModelError::InvalidInput("nonbinary mask".into()));
            }
        }
        let inputs = abi
            .inputs
            .iter()
            .zip(rows)
            .map(|((_, shape), row)| (*shape, row.as_slice()))
            .collect::<Vec<_>>();
        graph.run(&inputs)
    }

    /// Site hidden state and hotspot logit (ABI v2 only).
    pub fn site_v2_checked(
        &self,
        site: &[f32; SITE_DIM],
        valid: &[f32; SITE_DIM],
    ) -> Result<([f32; SITE_HIDDEN_DIM], f32), ModelError> {
        if self.v2.is_none() {
            return Err(ModelError::Unavailable(
                "hotspot_logit requires an ABI v2 bundle".into(),
            ));
        }
        let normalized = self
            .features_v2()
            .map(|f| f.site.normalize(site, valid, &crate::v2::SITE_LOG1P))
            .transpose()?;
        let outputs = self.site.run(&[
            (&[1, SITE_DIM], normalized.as_deref().unwrap_or(site)),
            (&[1, SITE_DIM], valid),
        ])?;
        let hidden = outputs[0]
            .as_slice()
            .try_into()
            .map_err(|_| ModelError::OnnxInvalid("site hidden length mismatch".into()))?;
        Ok((hidden, outputs[1][0]))
    }

    /// Re-classify one aligned span pair with `span.onnx` (ABI v2 only).
    /// `view` holds raw pair features; `span` raw span features. Both are
    /// normalized with the v2 block statistics before inference.
    pub fn predict_span_checked(
        &self,
        view: &PairView,
        span: &[f32; SPAN_DIM],
        span_valid: &[f32; SPAN_DIM],
    ) -> Result<SpanPrediction, ModelError> {
        let parts = self
            .v2
            .as_ref()
            .ok_or_else(|| ModelError::Unavailable("span.onnx requires an ABI v2 bundle".into()))?;
        if view.modalities.iter().any(|&v| v != 0. && v != 1.) {
            return Err(ModelError::InvalidInput("nonbinary modalities".into()));
        }
        let x = parts.features.pair.normalize(&view.x, &view.valid, &[])?;
        let s = parts
            .features
            .span
            .normalize(span, span_valid, &[SPAN_LOG1P])?;
        let outputs = parts.span.run(&[
            (&[1, FEATURE_DIM], x.as_slice()),
            (&[1, FEATURE_DIM], view.valid.as_slice()),
            (&[1, MODALITY_DIM], view.modalities.as_slice()),
            (&[1, SPAN_DIM], s.as_slice()),
            (&[1, SPAN_DIM], span_valid.as_slice()),
        ])?;
        let logits: [f32; SPAN_CLASSES] = outputs[0]
            .as_slice()
            .try_into()
            .map_err(|_| ModelError::OnnxInvalid("span logits length mismatch".into()))?;
        let route = parts.calibration.route();
        let p_local = sigmoid(logits[0] / route.span.temperature as f32);
        let p_indeterminate = sigmoid(logits[1] / route.span.temperature_f as f32);
        let p_factorizable = sigmoid(logits[2] / route.factor_temperature as f32);
        // This is a ranking call on a single span. Only a reproducible
        // R1..Rr prefix can produce a calibrated decision via Binary::aggregate.
        let local_match = None;
        let digest = self.digest("span", &[logits[0], logits[1], logits[2]]);
        Ok(SpanPrediction {
            logits,
            p_local,
            p_indeterminate,
            p_factorizable,
            local_match,
            factorizable_rank: p_factorizable >= route.factor_tau as f32,
            digest,
        })
    }

    /// Served ABI v2 decision for one pair: the audited cascade over the resolution
    /// views R1..R3. The views are the full features with the type facts (R2), then also
    /// the dispatch and effect facts (R1), masked as `v2::view_drop` describes; this is
    /// how the training and audit rows were built.
    pub fn decide_views(
        &self,
        full: &PairView,
        span: &[f32; SPAN_DIM],
        span_valid: &[f32; SPAN_DIM],
    ) -> Result<ViewsDecision, ModelError> {
        let parts = self
            .v2
            .as_ref()
            .ok_or_else(|| ModelError::Unavailable("requires an ABI v2 bundle".into()))?;
        let mut pair_logits = Vec::with_capacity(3);
        let mut span_logits = Vec::with_capacity(3);
        let mut last = None;
        for level in 1..=3 {
            let (drop_pair, drop_span, drop_modalities) = crate::v2::view_drop(level);
            let mut view = *full;
            let (mut s, mut sv) = (*span, *span_valid);
            for i in drop_pair {
                view.x[i] = 0.;
                view.valid[i] = 0.;
            }
            for i in drop_span {
                s[i] = 0.;
                sv[i] = 0.;
            }
            for i in drop_modalities {
                view.modalities[i] = 0.;
            }
            let normalized = self.normalize_pair_features(&view.x, &view.valid)?;
            let normalized: [f32; FEATURE_DIM] = normalized
                .try_into()
                .map_err(|_| ModelError::InvalidInput("pair width".into()))?;
            let pair =
                self.predict_pair_view_normalized(&normalized, &view.valid, &view.modalities)?;
            let span_out = self.predict_span_checked(&view, &s, &sv)?;
            pair_logits.push(pair.logits);
            span_logits.push([span_out.logits[0], span_out.logits[1]]);
            last = Some((pair, span_out));
        }
        let (pair_view, span_view) = last.expect("three views");
        let route = parts.calibration.route();
        let pair_vote = route.pair.aggregate(&pair_logits, None, true, 1., false);
        let span_vote = route.span.aggregate(&span_logits, None, true, 1., false);
        let pair = HeadDecision::new(&pair_vote, &route.pair, "duplicate");
        let span = HeadDecision::new(&span_vote, &route.span, "local match");
        let factorizable = span.decision == Some(true) && span_view.factorizable_rank;
        let digest = self.digest(
            "views",
            &[
                pair.p,
                pair.u,
                f32::from(u8::from(pair.decision == Some(true))),
                span.p,
                span.u,
                f32::from(u8::from(span.decision == Some(true))),
            ],
        );
        Ok(ViewsDecision {
            pair,
            span,
            p_factorizable: span_view.p_factorizable,
            factorizable,
            pair_view,
            span_view,
            digest,
        })
    }

    pub fn load_optional(dir: &Path) -> Option<Self> {
        Self::load(dir).ok()
    }

    pub fn ml_available(&self) -> bool {
        true
    }

    pub fn model_name(&self) -> &str {
        &self.manifest.model_name
    }

    pub fn route(&self) -> &crate::config::RouteCalibration {
        self.calibration.route()
    }

    pub fn project_checked(&self, embedding: &[f32]) -> Result<ProjectionResult, ModelError> {
        if embedding.len() != EMBEDDING_DIM {
            return Err(ModelError::InvalidInput(format!(
                "embedding must have {EMBEDDING_DIM} values, got {}",
                embedding.len()
            )));
        }
        let normalized;
        let embedding = if self.v2.is_some() {
            let norm = embedding.iter().map(|x| x * x).sum::<f32>().sqrt();
            if !norm.is_finite() || norm <= 1e-12 {
                return Err(ModelError::InvalidInput("absent embedding".into()));
            }
            normalized = embedding.iter().map(|x| x / norm).collect::<Vec<_>>();
            normalized.as_slice()
        } else {
            embedding
        };
        let outputs = self.project.run(&[(&[1, EMBEDDING_DIM], embedding)])?;
        let raw: [f32; PROJECTED_DIM] = outputs[0]
            .as_slice()
            .try_into()
            .map_err(|_| ModelError::OnnxInvalid("projected output length mismatch".into()))?;
        let norm = raw.iter().map(|value| value * value).sum::<f32>().sqrt();
        let digest = self.digest("project", &raw);
        if !norm.is_finite()
            || norm
                <= if self.v2.is_some() {
                    1e-12
                } else {
                    f32::EPSILON
                }
        {
            return Ok(ProjectionResult {
                raw,
                projected: None,
                norm: if norm.is_finite() { norm } else { 0.0 },
                digest,
                reason: Some("zero L2 norm projection is absent".into()),
            });
        }
        let mut projected = [0.0f32; PROJECTED_DIM];
        for (slot, value) in projected.iter_mut().zip(&raw) {
            *slot = value / norm;
        }
        Ok(ProjectionResult {
            raw,
            projected: Some(projected),
            norm,
            digest,
            reason: None,
        })
    }

    pub fn project(&self, embedding: &[f32]) -> Option<[f32; 128]> {
        self.project_checked(embedding).ok()?.projected
    }

    pub fn site_checked(
        &self,
        site: &[f32; SITE_DIM],
        valid: &[f32; SITE_DIM],
    ) -> Result<[f32; SITE_HIDDEN_DIM], ModelError> {
        let normalized = self
            .features_v2()
            .map(|f| f.site.normalize(site, valid, &crate::v2::SITE_LOG1P))
            .transpose()?;
        let outputs = self.site.run(&[
            (&[1, SITE_DIM], normalized.as_deref().unwrap_or(site)),
            (&[1, SITE_DIM], valid),
        ])?;
        outputs[0]
            .as_slice()
            .try_into()
            .map_err(|_| ModelError::OnnxInvalid("site hidden length mismatch".into()))
    }

    pub fn site(&self, site: &[f32; SITE_DIM], valid: &[f32; SITE_DIM]) -> Option<[f32; 64]> {
        self.site_checked(site, valid).ok()
    }

    pub fn predict_pair_view_normalized(
        &self,
        normalized: &[f32; FEATURE_DIM],
        valid: &[f32; FEATURE_DIM],
        modalities: &[f32; MODALITY_DIM],
    ) -> Result<PairViewOutput, ModelError> {
        if self.v2.is_some() && valid.iter().chain(modalities).any(|&v| v != 0. && v != 1.) {
            return Err(ModelError::InvalidInput("nonbinary mask".into()));
        }
        let outputs = self.pair.run(&[
            (&[1, FEATURE_DIM], normalized.as_slice()),
            (&[1, FEATURE_DIM], valid.as_slice()),
            (&[1, MODALITY_DIM], modalities.as_slice()),
        ])?;
        let logits: [f32; 2] = outputs[0]
            .as_slice()
            .try_into()
            .map_err(|_| ModelError::OnnxInvalid("pair logits length mismatch".into()))?;
        let route = self.route();
        let p_clone = sigmoid(logits[0] / route.temperature);
        let p_indeterminate = sigmoid(logits[1] / route.temperature_f);
        let confidence = (2.0 * p_clone - 1.0).abs() * (1.0 - p_indeterminate);
        let digest = self.digest(
            "pair-view",
            &[logits[0], logits[1], p_clone, p_indeterminate, confidence],
        );
        Ok(PairViewOutput {
            logits,
            p_clone,
            p_indeterminate,
            confidence,
            digest,
        })
    }

    pub fn predict_pair(&self, view: &PairView) -> Option<PairViewOutput> {
        let normalized = self.normalize_pair_features(&view.x, &view.valid).ok()?;
        let normalized: [f32; FEATURE_DIM] = normalized.try_into().ok()?;
        self.predict_pair_view_normalized(&normalized, &view.valid, &view.modalities)
            .ok()
    }

    pub fn predict_pair_views(&self, views: &[PairView; 4]) -> Option<PairPrediction> {
        self.predict_pair_views_with_unknowns(views, 0.0)
    }

    pub fn predict_pair_views_with_unknowns(
        &self,
        views: &[PairView; 4],
        critical_unknown_fraction: f32,
    ) -> Option<PairPrediction> {
        let mut outputs = Vec::with_capacity(4);
        for (level, view) in views.iter().enumerate() {
            if self.v2.is_some() && level == 0 {
                outputs.push(PairViewOutput {
                    logits: [0.; 2],
                    p_clone: 0.5,
                    p_indeterminate: 1.,
                    confidence: 0.,
                    digest: self.digest("R0", &[]),
                });
                continue;
            }
            outputs.push(self.predict_pair(view)?);
        }
        let route = self.route();
        let audit_passed = route.audit_passed;
        if let Some(cal) = self.calibration_v2() {
            let logits: Vec<_> = outputs[1..].iter().map(|o| o.logits).collect();
            let policy = &cal.route().pair;
            let mut confidences = vec![0.];
            let mut vote = policy.aggregate(&[], None, true, 1., false);
            for end in 1..=3 {
                vote = policy.aggregate(
                    &logits[..end],
                    None,
                    true,
                    if (0.0..=0.1).contains(&critical_unknown_fraction) {
                        1.
                    } else {
                        0.
                    },
                    false,
                );
                confidences.push(vote.confidence as f32);
            }
            let p = vote.probability as f32;
            let u = vote.uncertainty as f32;
            let confidence = vote.confidence as f32;
            let abstained = vote.decision.is_none();
            return Some(PairPrediction {
                views: outputs,
                level: 3,
                confidences,
                p: Some(p),
                confidence,
                p_indeterminate: u,
                u,
                sign: if p == 0.5 {
                    None
                } else {
                    Some(if p > 0.5 { 1 } else { -1 })
                },
                contradiction: vote.contradiction,
                similarity_pct: vote.decision.map(|_| 100. * p),
                is_duplicate: vote.decision,
                abstained,
                reason: abstained.then(|| {
                    "insufficient coverage, contradiction or inconclusive conformal vote".into()
                }),
                digest: self.digest("pair-views", &[p, confidence, u, f32::from(abstained)]),
                audit_passed,
            });
        }
        let mut c0 = 0.0f32;
        let mut confidences = Vec::with_capacity(4);
        confidences.push(0.0f32);
        let mut p_indeterminate = 1.0f32;
        let mut indeterminate_by_level = Vec::with_capacity(4);
        indeterminate_by_level.push(1.0f32);
        let mut sign: Option<i8> = None;
        let mut contradiction = false;
        for (level, output) in outputs.iter().enumerate() {
            if level > 0 {
                let sign_now = if output.p_clone > 0.5 + 1e-6 {
                    Some(1i8)
                } else if output.p_clone < 0.5 - 1e-6 {
                    Some(-1i8)
                } else {
                    None
                };
                if let Some(observed) = sign_now {
                    match sign {
                        None => sign = Some(observed),
                        Some(previous) if previous != observed => contradiction = true,
                        Some(_) => {}
                    }
                }
                let c = (2.0 * output.p_clone - 1.0).abs() * (1.0 - output.p_indeterminate);
                c0 = c0.max(c);
                p_indeterminate = p_indeterminate.min(output.p_indeterminate);
                confidences.push(c0);
                indeterminate_by_level.push(p_indeterminate);
            }
        }
        let level = outputs.len() - 1;
        let confidence_final = confidences[level];
        let u = indeterminate_by_level[level];
        let p = sign.map_or(0.5, |sign| (1.0 + sign as f32 * confidence_final) / 2.0);
        let p = p.clamp(0.0, 1.0);
        let q = route.q_pair_r0_r3[level.min(3)];
        let in_zero = p <= q;
        let in_one = p >= 1.0 - q;
        let class = if in_one && !in_zero {
            Some(1u8)
        } else if in_zero && !in_one {
            Some(0u8)
        } else {
            None
        };
        let mut reason: Option<String> = None;
        let mut abstained = false;
        if !audit_passed {
            abstained = true;
            reason = Some("audit_passed is false".into());
        } else if contradiction {
            abstained = true;
            reason = Some("contradictory signs across views".into());
        } else if !critical_unknown_fraction.is_finite() || critical_unknown_fraction > 0.40 {
            abstained = true;
            reason = Some("more than 40% critical unknowns".into());
        } else if u > route.max_f {
            abstained = true;
            reason = Some(format!(
                "indeterminate probability {u:.4} exceeds max_f {:.4}",
                route.max_f
            ));
        } else if class.is_none() {
            abstained = true;
            reason = Some("conformal predictive set is not a singleton".into());
        }
        let mut is_duplicate = None;
        let mut similarity_pct = None;
        if !abstained {
            match class {
                Some(1) if p >= route.tau => {
                    is_duplicate = Some(true);
                    similarity_pct = Some((100.0 * p).clamp(0.0, 100.0));
                }
                Some(0) if p < route.tau => {
                    is_duplicate = Some(false);
                    similarity_pct = Some((100.0 * p).clamp(0.0, 100.0));
                }
                _ => {
                    abstained = true;
                    reason = Some("tau decision rule abstains".into());
                }
            }
        }
        let digest = self.digest(
            "pair-views",
            &[
                p,
                confidence_final,
                u,
                f32::from(sign.unwrap_or(0)),
                f32::from(u8::from(contradiction)),
                f32::from(u8::from(abstained)),
            ],
        );
        Some(PairPrediction {
            views: outputs,
            level,
            confidences,
            p: Some(p),
            confidence: confidence_final,
            p_indeterminate,
            u,
            sign,
            contradiction,
            similarity_pct,
            is_duplicate,
            abstained,
            reason,
            digest,
            audit_passed,
        })
    }

    pub fn predict_cost_checked(&self, input: &CostInput) -> Result<CostPrediction, ModelError> {
        let context = self
            .features_v2()
            .map(|f| {
                f.context
                    .normalize(&input.context, &input.valid, &[crate::v2::CONTEXT_LOG1P])
            })
            .transpose()?;
        let outputs = self.cost.run(&[
            (&[1, POOLED_DIM], input.pooled.as_slice()),
            (
                &[1, CONTEXT_DIM],
                context.as_deref().unwrap_or(&input.context),
            ),
            (&[1, CONTEXT_DIM], input.valid.as_slice()),
        ])?;
        let route_v2 = self.calibration_v2().map(CalibrationV2::route);
        if outputs.len() != 3 + usize::from(route_v2.is_some())
            || outputs[0].len() != 2 * COST_CLASSES
            || outputs[1].len() != COST_QUANTILES * 3
            || outputs[2].len() != COST_FLAGS
        {
            return Err(ModelError::OnnxInvalid(
                "cost graph returned unexpected output layout".into(),
            ));
        }
        let mut raw = [[0.0f32; COST_CLASSES]; 2];
        for axis in 0..2 {
            let temperature = route_v2.map_or(1.0, |route| route.class_temperature[axis] as f32);
            let slice: Vec<f32> = outputs[0][axis * COST_CLASSES..(axis + 1) * COST_CLASSES]
                .iter()
                .map(|logit| logit / temperature)
                .collect();
            let probabilities = softmax(&slice);
            raw[axis].copy_from_slice(&probabilities);
        }
        let route = self.route();
        let mut quantile_estimates = [QuantileEstimate {
            median: 0.0,
            lower: 0.0,
            upper: 0.0,
        }; COST_QUANTILES];
        for slot in 0..COST_QUANTILES {
            let base = outputs[1][slot * 3];
            let lower_spread = softplus(outputs[1][slot * 3 + 1]) + route.q_cost[slot];
            let upper_spread = softplus(outputs[1][slot * 3 + 2]) + route.q_cost[slot];
            let lower = base - lower_spread;
            let upper = base + upper_spread;
            quantile_estimates[slot] = QuantileEstimate {
                median: base,
                lower: lower.min(base),
                upper: upper.max(base),
            };
        }
        let flag_temperature = route_v2.map_or([1.0, 1.0], |route| {
            [
                route.flag_temperature[0] as f32,
                route.flag_temperature[1] as f32,
            ]
        });
        let prob_already_optimal = sigmoid(outputs[2][0] / flag_temperature[0]);
        let uncertainty = sigmoid(outputs[2][1] / flag_temperature[1]);
        let prob_action =
            route_v2.map(|route| sigmoid(outputs[3][0] / route.action_temperature as f32));
        if input.opaque_dominant {
            let digest = self.digest("cost-opaque", &[prob_already_optimal, uncertainty, 1.0]);
            return Ok(CostPrediction {
                classes: None,
                cpu_class: None,
                peak_class: None,
                quantiles: None,
                prob_already_optimal: 0.0,
                uncertainty: 1.0,
                verdict: CostVerdict::Unknown,
                prob_action: None,
                eligible_alert: false,
                opaque_dominant: true,
                recommendation: None,
                digest,
                reason: Some("opaque_dominant forces UNKNOWN".into()),
            });
        }
        let cpu_class = argmax(&raw[0]);
        let peak_class = argmax(&raw[1]);
        // v2 alert rule (§4.3 step 5); the static proof preconditions are
        // checked by sci-cost, never by the model. v2 never concludes
        // optimality from the absence of an alert.
        let eligible_alert = match (route_v2, prob_action) {
            (Some(route), Some(action)) => {
                let cpu = quantile_estimates[3].lower;
                let ram = quantile_estimates[4].lower;
                cpu.min(ram) >= 0.
                    && (cpu >= std::f32::consts::LN_2 || ram >= -0.7_f32.ln())
                    && action >= route.action_tau as f32
                    && prob_already_optimal < route.max_optimal as f32
                    && uncertainty <= route.max_uncertain as f32
            }
            _ => prob_already_optimal < 0.05 && uncertainty <= 0.10,
        };
        if route_v2.is_some() {
            for (i, q) in quantile_estimates.iter_mut().enumerate() {
                for value in [&mut q.lower, &mut q.median, &mut q.upper] {
                    *value = if i < 3 {
                        value.exp_m1().max(0.)
                    } else {
                        value.exp()
                    };
                    if !value.is_finite() {
                        return Err(ModelError::InvalidInput("cost overflow".into()));
                    }
                }
            }
        }
        let verdict = if eligible_alert {
            CostVerdict::ImprovementCandidate
        } else if route_v2.is_none() && prob_already_optimal >= 0.5 {
            CostVerdict::AlreadyOptimal
        } else {
            CostVerdict::Unknown
        };
        let recommendation = eligible_alert.then(|| {
            "Verify preconditions and gaps before recommending the documented alternative.".into()
        });
        let digest = self.digest(
            "cost",
            &[
                raw[0][cpu_class],
                raw[1][peak_class],
                prob_already_optimal,
                uncertainty,
                quantile_estimates[0].median,
            ],
        );
        Ok(CostPrediction {
            classes: Some(raw),
            cpu_class: Some(cpu_class),
            peak_class: Some(peak_class),
            quantiles: Some(quantile_estimates),
            prob_already_optimal,
            uncertainty,
            verdict,
            prob_action,
            eligible_alert,
            opaque_dominant: false,
            recommendation,
            digest,
            reason: None,
        })
    }

    pub fn predict_cost(&self, input: &CostInput) -> Option<CostPrediction> {
        self.predict_cost_checked(input).ok()
    }

    pub fn normalize_pair_features(
        &self,
        raw: &[f32],
        valid: &[f32],
    ) -> Result<Vec<f32>, ModelError> {
        if let Some(f) = self.features_v2() {
            return f.pair.normalize(raw, valid, &[]);
        }
        self.features.normalize(raw, valid)
    }

    /// ABI v1 ordered layout constants re-exported for adapter builders.
    pub fn feature_dimensions() -> (usize, usize, usize, usize, usize) {
        (
            BLAST_FEATURE_DIM,
            IR_FEATURE_DIM,
            QUALITY_FEATURE_DIM,
            FEATURE_DIM,
            EMBEDDING_DIM,
        )
    }

    pub fn digest(&self, domain: &str, values: &[f32]) -> String {
        let mut hasher = blake3::Hasher::new();
        hasher.update(self.manifest_digest.as_bytes());
        hasher.update(domain.as_bytes());
        for value in values {
            hasher.update(&value.to_le_bytes());
        }
        hasher.finalize().to_hex().to_string()
    }
}

/// Behavioural contract of the v2 cost head (§4.4 "Régression flags"):
/// each flag row must react to at least one pooled coordinate, and a masked
/// context must not change any output.
fn check_cost_v2(cost: &OnnxGraph) -> Result<(), ModelError> {
    let run = |pooled: &[f32], context: &[f32], valid: &[f32]| {
        cost.run(&[
            (&[1, POOLED_DIM], pooled),
            (&[1, CONTEXT_DIM], context),
            (&[1, CONTEXT_DIM], valid),
        ])
    };
    let zero_pooled = [0.0f32; POOLED_DIM];
    let zero_context = [0.0f32; CONTEXT_DIM];
    let base = run(&zero_pooled, &zero_context, &zero_context)?;
    let masked = run(&zero_pooled, &[1.0f32; CONTEXT_DIM], &zero_context)?;
    if masked != base {
        return Err(ModelError::OnnxInvalid(
            "cost.onnx: a masked context (valid = 0) changes the outputs".into(),
        ));
    }
    let mut reacts = [false; COST_FLAGS];
    let mut pooled = [0.0f32; POOLED_DIM];
    for index in 0..POOLED_DIM {
        pooled[index] = 2.0;
        let flags = run(&pooled, &zero_context, &zero_context)?.swap_remove(2);
        pooled[index] = 0.0;
        for (row, seen) in reacts.iter_mut().enumerate() {
            *seen |= flags[row] != base[2][row];
        }
        if reacts.iter().all(|seen| *seen) {
            return Ok(());
        }
    }
    Err(ModelError::OnnxInvalid(
        "cost.onnx: a flags row has no effective pooled[0..256] weight".into(),
    ))
}

fn secure_join(root: &Path, relative: &str) -> Result<PathBuf, ModelError> {
    crate::config::validate_relative_path(relative)?;
    let mut path = root.to_path_buf();
    for component in relative.split('/') {
        path.push(component);
    }
    let canonical = path
        .canonicalize()
        .map_err(|error| ModelError::ManifestInvalid(format!("{relative}: {error}")))?;
    if !canonical.starts_with(root) {
        return Err(ModelError::SymlinkEscape(relative.to_owned()));
    }
    Ok(canonical)
}

fn sigmoid(value: f32) -> f32 {
    if value >= 0.0 {
        1.0 / (1.0 + (-value).exp())
    } else {
        let exp = value.exp();
        exp / (1.0 + exp)
    }
}

fn softplus(value: f32) -> f32 {
    if value > 20.0 {
        value
    } else {
        value.exp().ln_1p()
    }
}

fn softmax(values: &[f32]) -> Vec<f32> {
    let max = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let exps: Vec<f32> = values.iter().map(|value| (value - max).exp()).collect();
    let sum: f32 = exps.iter().sum();
    if sum > 0.0 && sum.is_finite() {
        exps.into_iter().map(|value| value / sum).collect()
    } else {
        vec![1.0 / values.len() as f32; values.len()]
    }
}

fn argmax(values: &[f32]) -> usize {
    let mut best = 0usize;
    for (index, value) in values.iter().enumerate().skip(1) {
        if *value > values[best] {
            best = index;
        }
    }
    best
}
