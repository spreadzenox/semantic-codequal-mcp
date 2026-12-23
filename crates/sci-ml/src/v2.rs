//! ONNX ABI v2 contracts: `manifest.json`, `features.json` (`F2/2`) and
//! `calibration.json` as specified in
//! `docs/research/sota-v2-perf-cost-and-abi-v2.md` §4.
//!
//! Every v2 document is a closed schema: unknown and duplicate keys, missing
//! fields, wrong literals or inconsistent audits are rejected. A v2 bundle that
//! fails validation is unavailable; it never falls back to the v1 parser.

use crate::config::{is_sha256_hex, Calibration, FeatureSpec, RouteCalibration};
use crate::error::ModelError;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

pub const ABI_V2: u32 = 2;
pub const FEATURES_V2_VERSION: &str = "F2/2";
pub const SPAN_DIM: usize = 16;
pub const SPAN_CLASSES: usize = 3;
pub const COST_TARGETS: usize = 5;
pub const ALPHA_PAIR: f64 = 0.05;
pub const ALPHA_COST: f64 = 0.10;
/// Route keys allowed by the reference audit (one active route per bundle).
pub const ROUTES: [&str; 2] = ["full-fp32", "structural-fp32"];
/// The seven manifest entries of a v2 bundle, in no particular order.
pub const V2_FILES: [&str; 7] = [
    "features.json",
    "calibration.json",
    "project.onnx",
    "pair.onnx",
    "span.onnx",
    "site.onnx",
    "cost.onnx",
];

pub const MODALITIES: [&str; 8] = [
    "embeddings",
    "maxsim",
    "blast",
    "signature",
    "cfg",
    "dfg",
    "types",
    "effects",
];
pub const CLASS_ORDER: [&str; 7] = [
    "constant",
    "logarithmic",
    "linear",
    "linearithmic",
    "quadratic",
    "higher_polynomial",
    "exponential",
];
pub const TARGET_ORDER: [&str; 5] = [
    "log1p_ops",
    "log1p_peak_bytes",
    "log1p_volume_bytes",
    "log_cpu_ratio",
    "log_peak_ratio",
];
pub const FLAG_ORDER: [&str; 2] = ["optimal", "uncertain"];

/// Indices transformed once by `ln(1 + x)` before normalization (§4.2).
pub const SITE_LOG1P: [std::ops::Range<usize>; 2] = [0..16, 18..24];
pub const CONTEXT_LOG1P: std::ops::Range<usize> = 0..4;
pub const SPAN_LOG1P: std::ops::Range<usize> = 0..6;

/// Exact `dimensions` object of `features.json` v2.
pub const DIMENSIONS: [(&str, usize); 12] = [
    ("embedding", 768),
    ("projected", 128),
    ("pair", 328),
    ("modalities", 8),
    ("span", 16),
    ("site", 32),
    ("hidden", 64),
    ("pooled", 256),
    ("context", 8),
    ("classes", 7),
    ("targets", 5),
    ("flags", 2),
];

fn range(name: &str, count: usize) -> impl Iterator<Item = String> + '_ {
    (0..count).map(move |index| format!("{name}_{index}"))
}

fn product(parts: &[&[&str]]) -> Vec<String> {
    let mut names = vec![String::new()];
    for part in parts {
        names = names
            .iter()
            .flat_map(|prefix| {
                part.iter().map(move |item| {
                    if prefix.is_empty() {
                        (*item).to_owned()
                    } else {
                        format!("{prefix}_{item}")
                    }
                })
            })
            .collect();
    }
    names
}

/// Ordered feature names of the `pair` block (328).
pub fn pair_names() -> Vec<String> {
    let mut names: Vec<String> = range("absdiff", 128).chain(range("product", 128)).collect();
    names.extend(
        [
            "r_a",
            "r_b",
            "r_min",
            "r_max",
            "r_hmean",
            "p10",
            "p90",
            "reciprocal",
        ]
        .map(str::to_owned),
    );
    names.extend(
        [
            "score",
            "score_per_max_len",
            "cov_a",
            "cov_b",
            "aligned",
            "identities",
            "substitutions",
            "gap_open",
            "gap_extend",
            "hits",
            "anchors",
            "idf_mean",
            "wl_votes",
            "partial_a",
            "partial_b",
            "truncated",
        ]
        .map(str::to_owned),
    );
    names.extend(product(&[
        &[
            "signature",
            "opcodes",
            "cfg",
            "def_use",
            "types",
            "alias",
            "effects",
            "exits",
        ],
        &["jaccard", "cov_a", "cov_b"],
    ]));
    names.extend(product(&[
        &["a", "b"],
        &["dispatch", "types", "effects"],
        &["resolved", "partial", "unknown", "unevaluated"],
    ]));
    names
}

/// Columns nulled by the resolution view `level` (1..=3), as `(pair, span, modalities)`
/// index lists. R3 is the full view; R2 loses the type facts; R1 also loses the dispatch
/// and effect facts. Mirrors `rust_bridge.view_masks` over the two removable fact groups
/// of `sci_data_v2.schema.build_resolution_views`.
pub fn view_drop(level: usize) -> (Vec<usize>, Vec<usize>, Vec<usize>) {
    let markers: &[&str] = match level {
        1 => &["types", "dispatch", "effects"],
        2 => &["types"],
        _ => &[],
    };
    let hit = |name: &str| markers.iter().any(|marker| name.contains(marker));
    let pair = pair_names()
        .iter()
        .enumerate()
        .filter_map(|(index, name)| hit(name).then_some(index))
        .collect();
    let span = if level == 1 {
        span_names()
            .iter()
            .enumerate()
            .filter_map(|(index, name)| {
                matches!(name.as_str(), "external_jaccard" | "external_conflict").then_some(index)
            })
            .collect()
    } else {
        Vec::new()
    };
    let modalities = MODALITIES
        .iter()
        .enumerate()
        .filter_map(|(index, name)| markers.contains(name).then_some(index))
        .collect();
    (pair, span, modalities)
}

/// Ordered feature names of the `span` block (16).
pub fn span_names() -> Vec<String> {
    [
        "bytes_a",
        "bytes_b",
        "stmts_a",
        "stmts_b",
        "roots_a",
        "roots_b",
        "entropy_a",
        "entropy_b",
        "external_jaccard",
        "external_conflict",
        "pdg_degree_a",
        "pdg_degree_b",
        "oo_a",
        "oo_b",
        "live_in_match",
        "live_out_match",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// Ordered feature names of the `site` block (32).
pub fn site_names() -> Vec<String> {
    let mut names: Vec<String> = range("loop", 8).chain(range("call", 8)).collect();
    names.extend(
        [
            "loop_depth",
            "call_depth",
            "intrinsic_ops",
            "amplified_ops",
            "peak_bytes",
            "volume_bytes",
            "output_bytes",
            "cardinality",
            "rank",
            "element_bytes",
            "copy",
            "escapes",
            "alias",
            "opaque_cpu",
            "opaque_ram",
            "admissible",
        ]
        .map(str::to_owned),
    );
    names
}

/// Ordered feature names of the `context` block (8).
pub fn context_names() -> Vec<String> {
    [
        "n",
        "m",
        "k",
        "site_count",
        "chunk_coverage",
        "resolved_contracts",
        "embeddings_present",
        "sites_present",
    ]
    .map(str::to_owned)
    .to_vec()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawManifestV2 {
    pub abi: u32,
    pub model_name: String,
    pub artifact_type: String,
    pub ir_version: String,
    pub git_commit: String,
    pub created_at_utc: String,
    pub files: Vec<RawFileV2>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawFileV2 {
    pub path: String,
    pub size_bytes: u64,
    pub sha256: String,
}

/// Mean/std statistics of one normalized block.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Block {
    pub names: Vec<String>,
    pub mean: Vec<f32>,
    pub std: Vec<f32>,
}

impl Block {
    fn validate(&self, label: &str, expected: &[String]) -> Result<(), ModelError> {
        let invalid = |reason: String| ModelError::FeaturesInvalid(format!("{label}: {reason}"));
        if self.names != expected {
            return Err(invalid(
                "names must follow the normative v2 order".to_owned(),
            ));
        }
        if self.mean.len() != expected.len() || self.std.len() != expected.len() {
            return Err(invalid(format!(
                "mean and std must have {} entries",
                expected.len()
            )));
        }
        if let Some(index) = self.mean.iter().position(|value| !value.is_finite()) {
            return Err(invalid(format!("mean[{index}] must be finite")));
        }
        if let Some(index) = self
            .std
            .iter()
            .position(|value| !value.is_finite() || *value <= 0.0)
        {
            return Err(invalid(format!("std[{index}] must be finite and positive")));
        }
        Ok(())
    }

    /// Apply the block transform, z-score and mask: `ln(1+x)` on `log1p`
    /// indices, `(x - mean) / std`, then 0 where `valid` is 0.
    pub fn normalize(
        &self,
        raw: &[f32],
        valid: &[f32],
        log1p: &[std::ops::Range<usize>],
    ) -> Result<Vec<f32>, ModelError> {
        if raw.len() != self.names.len() || valid.len() != self.names.len() {
            return Err(ModelError::InvalidInput(format!(
                "block needs {} raw and valid values",
                self.names.len()
            )));
        }
        let mut output = Vec::with_capacity(raw.len());
        for index in 0..raw.len() {
            match valid[index] {
                0.0 => output.push(0.0),
                1.0 => {
                    let mut value = raw[index];
                    if log1p.iter().any(|range| range.contains(&index)) {
                        if value < 0.0 {
                            return Err(ModelError::InvalidInput(format!(
                                "raw[{index}] must be non-negative before ln(1+x)"
                            )));
                        }
                        value = value.ln_1p();
                    }
                    let value = (value - self.mean[index]) / self.std[index];
                    if !value.is_finite() {
                        return Err(ModelError::InvalidInput(format!(
                            "raw[{index}] produced a non-finite normalized value"
                        )));
                    }
                    output.push(value);
                }
                _ => {
                    return Err(ModelError::InvalidInput(format!(
                        "valid[{index}] must be exactly 0 or 1"
                    )))
                }
            }
        }
        Ok(output)
    }
}

/// `features.json` v2.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FeaturesV2 {
    pub abi: u32,
    pub version: String,
    pub train_sha256: String,
    pub extractor_sha256: String,
    pub dimensions: BTreeMap<String, usize>,
    pub pair: Block,
    pub span: Block,
    pub site: Block,
    pub context: Block,
    pub modalities: Vec<String>,
    pub class_order: Vec<String>,
    pub target_order: Vec<String>,
    pub flag_order: Vec<String>,
}

impl FeaturesV2 {
    pub fn parse(bytes: &[u8]) -> Result<Self, ModelError> {
        reject_duplicate_keys(bytes).map_err(ModelError::FeaturesInvalid)?;
        let features: Self = serde_json::from_slice(bytes)
            .map_err(|error| ModelError::FeaturesInvalid(error.to_string()))?;
        let invalid = |reason: &str| Err(ModelError::FeaturesInvalid(reason.to_owned()));
        if features.abi != ABI_V2 {
            return invalid("abi must be 2");
        }
        if features.version != FEATURES_V2_VERSION {
            return invalid("version must be F2/2");
        }
        if !is_lower_sha(&features.train_sha256) || !is_lower_sha(&features.extractor_sha256) {
            return invalid("train_sha256 and extractor_sha256 must be lowercase sha256");
        }
        let expected: BTreeMap<String, usize> = DIMENSIONS
            .iter()
            .map(|(key, value)| ((*key).to_owned(), *value))
            .collect();
        if features.dimensions != expected {
            return invalid("dimensions must equal the normative v2 dimensions");
        }
        features.pair.validate("pair", &pair_names())?;
        features.span.validate("span", &span_names())?;
        features.site.validate("site", &site_names())?;
        features.context.validate("context", &context_names())?;
        for (block, indices) in [
            (&features.pair, &[277, 278, 279][..]),
            (&features.span, &[9, 12, 13, 14, 15]),
            (&features.site, &[26, 27, 28, 29, 30, 31]),
            (&features.context, &[6, 7]),
        ] {
            if indices
                .iter()
                .any(|&i| block.mean[i] != 0. || block.std[i] != 1.)
            {
                return invalid("binary feature must be unscaled");
            }
        }
        for (label, actual, expected) in [
            ("modalities", &features.modalities, &MODALITIES[..]),
            ("class_order", &features.class_order, &CLASS_ORDER[..]),
            ("target_order", &features.target_order, &TARGET_ORDER[..]),
            ("flag_order", &features.flag_order, &FLAG_ORDER[..]),
        ] {
            if actual
                .iter()
                .map(String::as_str)
                .ne(expected.iter().copied())
            {
                return Err(ModelError::FeaturesInvalid(format!(
                    "{label} must be {expected:?}"
                )));
            }
        }
        Ok(features)
    }

    /// The v1-compatible view of the pair block used by the shared pair API.
    pub(crate) fn pair_spec(&self) -> FeatureSpec {
        FeatureSpec {
            version: self.version.clone(),
            names: self.pair.names.clone(),
            dimensions: self
                .dimensions
                .iter()
                .map(|(key, value)| (key.clone(), *value))
                .chain([("x".to_owned(), crate::config::FEATURE_DIM)])
                .collect(),
            mean: self.pair.mean.clone(),
            std: self.pair.std.clone(),
        }
    }
}

/// Calibrated binary head (pair or span).
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Binary {
    pub temperature: f64,
    pub temperature_f: f64,
    pub tau: f64,
    pub max_f: f64,
    pub q_r0_r3: [f64; 4],
    pub n_r0_r3: [u64; 4],
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Audit {
    pub report_sha256: String,
    pub n_optimal: u64,
    pub fp_optimal: u64,
    pub beta_upper: f64,
    pub n_calib_cost_components: u64,
    pub coverage_pair: f64,
    pub coverage_span: f64,
    pub coverage_cost: f64,
    pub ece_pair: f64,
    pub new_high_confidence_errors: u64,
    pub dup_gates_passed: bool,
    pub cost_gates_passed: bool,
    /// Verdict of the former absolute (SOTA-v2 / W5D) gates. Informative only.
    pub preregistered_gates_passed: bool,
    pub versus_baseline: VersusBaseline,
}

/// `[served hybrid, deterministic baseline]` of every audit gate metric. A
/// route is served when the hybrid beats the baseline on each of them.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct VersusBaseline {
    pub dup: DupVersus,
    pub cost: CostVersus,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DupVersus {
    pub strict_f1: [f64; 2],
    pub type34_f1: [f64; 2],
    pub span_f1: [f64; 2],
    pub recall10: [f64; 2],
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CostVersus {
    pub action_f1: [f64; 2],
    pub cpu_macro_f1: [f64; 2],
    pub peak_macro_f1: [f64; 2],
    pub top1: [f64; 2],
}

impl VersusBaseline {
    fn pairs(&self) -> [[f64; 2]; 8] {
        let (dup, cost) = (&self.dup, &self.cost);
        [
            dup.strict_f1,
            dup.type34_f1,
            dup.span_f1,
            dup.recall10,
            cost.action_f1,
            cost.cpu_macro_f1,
            cost.peak_macro_f1,
            cost.top1,
        ]
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RouteV2 {
    pub pair: Binary,
    pub span: Binary,
    pub factor_temperature: f64,
    pub factor_tau: f64,
    pub class_temperature: [f64; 2],
    pub flag_temperature: [f64; 2],
    pub action_temperature: f64,
    pub action_tau: f64,
    pub max_optimal: f64,
    pub max_uncertain: f64,
    pub q_cost: [f64; COST_TARGETS],
    pub n_cost: [u64; COST_TARGETS],
    pub audit: Audit,
    pub audit_passed: bool,
}

/// `calibration.json` v2.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CalibrationV2 {
    pub abi: u32,
    pub opset: u32,
    pub normalizer_version: String,
    pub blast_version: u32,
    pub cost_catalog: String,
    #[serde(deserialize_with = "required")]
    pub encoder_sha256: Option<String>,
    #[serde(deserialize_with = "required")]
    pub tokenizer_sha256: Option<String>,
    pub features_sha256: String,
    pub split_sha256: String,
    pub alpha_pair: f64,
    pub alpha_cost: f64,
    pub routes: BTreeMap<String, RouteV2>,
    #[serde(skip)]
    pub route_name: String,
}

/// A nullable field that must still be present (`null` or a value).
fn required<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    de: D,
) -> Result<Option<T>, D::Error> {
    Option::<T>::deserialize(de)
}

/// Reject JSON documents that repeat a key in any object. `serde_json`
/// otherwise keeps the last occurrence for maps.
pub(crate) fn reject_duplicate_keys(bytes: &[u8]) -> Result<(), String> {
    struct Strict;
    impl<'de> serde::de::Visitor<'de> for Strict {
        type Value = ();
        fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            out.write_str("a JSON value")
        }
        fn visit_bool<E>(self, _: bool) -> Result<(), E> {
            Ok(())
        }
        fn visit_i64<E>(self, _: i64) -> Result<(), E> {
            Ok(())
        }
        fn visit_u64<E>(self, _: u64) -> Result<(), E> {
            Ok(())
        }
        fn visit_f64<E>(self, _: f64) -> Result<(), E> {
            Ok(())
        }
        fn visit_str<E>(self, _: &str) -> Result<(), E> {
            Ok(())
        }
        fn visit_unit<E>(self) -> Result<(), E> {
            Ok(())
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
            while seq.next_element::<StrictValue>()?.is_some() {}
            Ok(())
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
            let mut keys = BTreeSet::new();
            while let Some(key) = map.next_key::<String>()? {
                if !keys.insert(key.clone()) {
                    return Err(serde::de::Error::custom(format!("duplicate key {key:?}")));
                }
                map.next_value::<StrictValue>()?;
            }
            Ok(())
        }
    }
    struct StrictValue;
    impl<'de> Deserialize<'de> for StrictValue {
        fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
            de.deserialize_any(Strict).map(|()| StrictValue)
        }
    }
    serde_json::from_slice::<StrictValue>(bytes)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn is_lower_sha(text: &str) -> bool {
    is_sha256_hex(text) && !text.bytes().any(|byte| byte.is_ascii_uppercase())
}

fn probability(value: f64) -> bool {
    value.is_finite() && (0.0..=1.0).contains(&value)
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

impl CalibrationV2 {
    pub fn parse(bytes: &[u8]) -> Result<Self, ModelError> {
        reject_duplicate_keys(bytes).map_err(ModelError::CalibrationInvalid)?;
        let mut calibration: Self = serde_json::from_slice(bytes)
            .map_err(|error| ModelError::CalibrationInvalid(error.to_string()))?;
        let invalid = |reason: String| Err(ModelError::CalibrationInvalid(reason));
        if calibration.abi != ABI_V2 || calibration.opset != 17 || calibration.blast_version != 2 {
            return invalid("abi must be 2, opset 17 and blast_version 2".into());
        }
        if calibration.normalizer_version.trim().is_empty()
            || calibration.cost_catalog.trim().is_empty()
        {
            return invalid("normalizer_version and cost_catalog must not be empty".into());
        }
        if calibration.alpha_pair != ALPHA_PAIR || calibration.alpha_cost != ALPHA_COST {
            return invalid("alpha_pair must be 0.05 and alpha_cost 0.10".into());
        }
        if !is_lower_sha(&calibration.features_sha256) || !is_lower_sha(&calibration.split_sha256) {
            return invalid("features_sha256 and split_sha256 must be lowercase sha256".into());
        }
        if calibration.routes.len() != 1 {
            return invalid("exactly one active route is required".into());
        }
        let (name, route) = calibration
            .routes
            .iter()
            .next()
            .expect("one route checked above");
        if !ROUTES.contains(&name.as_str()) {
            return invalid(format!("route must be one of {ROUTES:?}"));
        }
        let structural = name == "structural-fp32";
        match (
            &calibration.encoder_sha256,
            &calibration.tokenizer_sha256,
            structural,
        ) {
            (None, None, true) => {}
            (Some(encoder), Some(tokenizer), false)
                if is_lower_sha(encoder) && is_lower_sha(tokenizer) => {}
            _ => {
                return invalid(
                    "encoder and tokenizer digests are both null on structural-fp32 only".into(),
                )
            }
        }
        route.validate(name)?;
        calibration.route_name = name.clone();
        Ok(calibration)
    }

    pub fn route(&self) -> &RouteV2 {
        &self.routes[&self.route_name]
    }

    /// The v1-compatible pair calibration used by the shared pair API.
    pub(crate) fn v1_view(&self) -> Calibration {
        let route = self.route();
        let pair = &route.pair;
        let narrow = |values: &[f64]| values.iter().map(|value| *value as f32).collect::<Vec<_>>();
        let q_pair: [f32; 4] = narrow(&pair.q_r0_r3).try_into().expect("four levels");
        let q_cost: [f32; 5] = narrow(&route.q_cost).try_into().expect("five targets");
        Calibration {
            abi: ABI_V2,
            opset: self.opset,
            normalizer_version: self.normalizer_version.clone(),
            blast_version: self.blast_version,
            cost_catalog: self.cost_catalog.clone(),
            encoder_sha256: self.encoder_sha256.clone().unwrap_or_default(),
            split_sha256: self.split_sha256.clone(),
            alpha: ALPHA_PAIR as f32,
            routes: BTreeMap::from([(
                self.route_name.clone(),
                RouteCalibration {
                    temperature: pair.temperature as f32,
                    temperature_f: pair.temperature_f as f32,
                    tau: pair.tau as f32,
                    max_f: pair.max_f as f32,
                    q_pair_r0_r3: q_pair,
                    q_cost,
                    audit_passed: route.audit_passed,
                },
            )]),
            route_name: self.route_name.clone(),
        }
    }
}

impl Binary {
    fn validate(&self, label: &str) -> Result<(), ModelError> {
        let invalid =
            |reason: &str| Err(ModelError::CalibrationInvalid(format!("{label}: {reason}")));
        if !positive(self.temperature) || !positive(self.temperature_f) {
            return invalid("temperatures must be positive");
        }
        if !probability(self.tau) || !probability(self.max_f) {
            return invalid("tau and max_f must be probabilities");
        }
        if !self.q_r0_r3.iter().all(|q| probability(*q)) {
            return invalid("q_r0_r3 must be probabilities");
        }
        if self.q_r0_r3[0] != 1.0 || self.q_r0_r3.windows(2).any(|pair| pair[1] > pair[0]) {
            return invalid("q_r0_r3 must satisfy q0 = 1 >= q1 >= q2 >= q3");
        }
        Ok(())
    }
}

impl RouteV2 {
    fn validate(&self, name: &str) -> Result<(), ModelError> {
        let invalid = |reason: &str| {
            Err(ModelError::CalibrationInvalid(format!(
                "route {name}: {reason}"
            )))
        };
        self.pair.validate(&format!("route {name} pair"))?;
        self.span.validate(&format!("route {name} span"))?;
        if !positive(self.factor_temperature)
            || !positive(self.action_temperature)
            || !self.class_temperature.iter().all(|t| positive(*t))
            || !self.flag_temperature.iter().all(|t| positive(*t))
        {
            return invalid("temperatures must be positive");
        }
        if ![
            self.factor_tau,
            self.action_tau,
            self.max_optimal,
            self.max_uncertain,
        ]
        .iter()
        .all(|value| probability(*value))
        {
            return invalid("thresholds must be probabilities");
        }
        if !self.q_cost.iter().all(|q| q.is_finite() && *q >= 0.0)
            || self.q_cost.windows(2).any(|pair| pair[0] != pair[1])
        {
            return invalid("q_cost must replicate one finite non-negative quantile");
        }
        if self.n_cost.contains(&0) {
            return invalid("every n_cost support must be positive");
        }
        let audit = &self.audit;
        if !is_lower_sha(&audit.report_sha256) {
            return invalid("audit.report_sha256 must be a lowercase sha256");
        }
        if audit.fp_optimal > audit.n_optimal {
            return invalid("audit.fp_optimal cannot exceed n_optimal");
        }
        if ![
            audit.beta_upper,
            audit.coverage_pair,
            audit.coverage_span,
            audit.coverage_cost,
            audit.ece_pair,
        ]
        .iter()
        .all(|value| probability(*value))
        {
            return invalid("audit rates must be probabilities");
        }
        let versus = audit.versus_baseline.pairs();
        if !versus.iter().flatten().all(|value| probability(*value)) {
            return invalid("audit.versus_baseline values must be probabilities");
        }
        // Minimum supports of the conformal quantiles (alpha 0.10 and 0.05).
        if audit.n_calib_cost_components < 9
            || self
                .n_cost
                .iter()
                .any(|&n| n > audit.n_calib_cost_components)
            || [&self.pair, &self.span]
                .iter()
                .any(|b| b.n_r0_r3[1..].iter().any(|&n| n < 19))
        {
            return Err(ModelError::AuditFailed(
                "insufficient support or audit thresholds".into(),
            ));
        }
        let bound = clopper_pearson_upper(audit.fp_optimal, audit.n_optimal, 0.05);
        if (bound - audit.beta_upper).abs() > 1e-6 {
            return invalid("audit.beta_upper does not match the Clopper-Pearson bound");
        }
        if !self.audit_passed {
            return Err(ModelError::AuditFailed(format!(
                "route {name} has audit_passed == false"
            )));
        }
        if versus.iter().any(|[hybrid, baseline]| hybrid <= baseline) {
            return Err(ModelError::AuditFailed(format!(
                "route {name}: the hybrid does not beat the deterministic baseline"
            )));
        }
        if !audit.dup_gates_passed || !audit.cost_gates_passed {
            return Err(ModelError::AuditFailed(format!(
                "route {name} claims audit_passed with failed gates"
            )));
        }
        Ok(())
    }
}

/// One-sided exact Clopper–Pearson upper bound for `k` errors among `n`
/// trials at level `1 - alpha`: the `U` with `P(Bin(n, U) <= k) = alpha`,
/// `1` when `k >= n` (including `n = 0`). Computed in f64 by bisection.
pub fn clopper_pearson_upper(k: u64, n: u64, alpha: f64) -> f64 {
    if k >= n {
        return 1.0;
    }
    if k == 0 {
        return 1.0 - alpha.powf(1.0 / n as f64);
    }
    let (mut low, mut high) = (0.0f64, 1.0f64);
    for _ in 0..200 {
        let middle = 0.5 * (low + high);
        if binomial_cdf(k, n, middle) > alpha {
            low = middle;
        } else {
            high = middle;
        }
    }
    0.5 * (low + high)
}

fn binomial_cdf(k: u64, n: u64, p: f64) -> f64 {
    if p <= 0.0 {
        return 1.0;
    }
    if p >= 1.0 {
        return if k >= n { 1.0 } else { 0.0 };
    }
    let (log_p, log_q) = (p.ln(), (-p).ln_1p());
    let mut log_coefficient = 0.0f64;
    let mut total = 0.0f64;
    for i in 0..=k {
        if i > 0 {
            log_coefficient += ((n - i + 1) as f64).ln() - (i as f64).ln();
        }
        total += (log_coefficient + i as f64 * log_p + (n - i) as f64 * log_q).exp();
    }
    total.min(1.0)
}

/// Validate the manifest entry list of a v2 bundle: exactly [`V2_FILES`], plus the
/// optional graph hotspot head ([`crate::hotspot::HOTSPOT_FILE`]).
pub(crate) fn validate_v2_files(paths: &[String]) -> Result<(), ModelError> {
    let mut listed: BTreeSet<&str> = paths.iter().map(String::as_str).collect();
    let optional = usize::from(listed.remove(crate::hotspot::HOTSPOT_FILE));
    let expected: BTreeSet<&str> = V2_FILES.into_iter().collect();
    if paths.len() != V2_FILES.len() + optional || listed != expected {
        return Err(ModelError::ManifestInvalid(format!(
            "an ABI v2 manifest lists exactly {V2_FILES:?}, and optionally {}",
            crate::hotspot::HOTSPOT_FILE
        )));
    }
    Ok(())
}

/// Conformal binary vote for a reproducible R1..Rr prefix. Label bits 0
/// and 1 are independent so the empty and complete sets remain distinct.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vote {
    pub confidence: f64,
    pub probability: f64,
    pub uncertainty: f64,
    pub labels: u8,
    pub decision: Option<bool>,
    pub contradiction: bool,
}

impl Binary {
    pub fn aggregate(
        &self,
        logits: &[[f32; 2]],
        previous: Option<Vote>,
        comparable: bool,
        coverage: f64,
        critical_loss: bool,
    ) -> Vote {
        let unknown = Vote {
            confidence: 0.,
            probability: 0.5,
            uncertainty: 1.,
            labels: 3,
            decision: None,
            contradiction: false,
        };
        if !(1..=3).contains(&logits.len())
            || !comparable
            || critical_loss
            || !(0.9..=1.).contains(&coverage)
        {
            return unknown;
        }
        let (mut c, mut u, mut sign) = (0_f64, 1_f64, 0_f64);
        for &[a, b] in logits {
            if !a.is_finite() || !b.is_finite() {
                return unknown;
            }
            let p = 1. / (1. + (-f64::from(a) / self.temperature).exp());
            let f = 1. / (1. + (-f64::from(b) / self.temperature_f).exp());
            let delta = 2. * p - 1.;
            if delta * sign < 0. {
                return Vote {
                    contradiction: true,
                    ..unknown
                };
            }
            if delta != 0. {
                sign = delta.signum();
            }
            c = c.max(delta.abs() * (1. - f));
            u = u.min(f);
        }
        if let Some(old) = previous {
            c = c.min(old.confidence);
        }
        let p = (1. + sign * c) / 2.;
        let q = self.q_r0_r3[logits.len()];
        let labels =
            u8::from(p <= q) | (u8::from(1. - p <= q) << 1) | previous.map_or(0, |v| v.labels);
        let decision = if u <= self.max_f && previous.is_none_or(|v| v.decision.is_some()) {
            match labels {
                1 => Some(false),
                2 if p >= self.tau => Some(true),
                _ => None,
            }
        } else {
            None
        };
        Vote {
            confidence: c,
            probability: p,
            uncertainty: u,
            labels,
            decision,
            contradiction: false,
        }
    }
}
