//! Optional `sci-ml` adapter: ABI v1 feature builders and response enrichment.
//!
//! ML scores enrich responses but never block or replace deterministic proofs.
//! When `SCI_MODEL_DIR` is absent or invalid, `ml_available` is false and the
//! deterministic analysis result is unchanged.

pub(crate) mod device;
pub(crate) mod discover;
pub mod features;
pub mod runtime;
pub mod semantic;
use crate::compare::Resolved;
use crate::index::Corpus;
pub(crate) use device::STILL_LOADING;
pub use runtime::{Runtime, Vectors, MAX_DEPTH};
use sci_ir::{FunctionIr, Knowledge, ResolutionMetrics};
use sci_ml::{
    CostInput, CostPrediction, CostVerdict, ModelBundle, PairPrediction, PairView,
    BLAST_FEATURE_DIM, CONTEXT_DIM, COST_CLASSES, COST_QUANTILES, FEATURE_DIM, IR_FEATURE_DIM,
    MODALITY_DIM, POOLED_DIM, QUALITY_FEATURE_DIM, SITE_DIM,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// ABI label of the historical bundle format; v2 bundles report `abi-v2`.
pub const ML_ABI: &str = "abi-v1";

/// ABI label of a loaded bundle.
pub fn abi_label(bundle: &ModelBundle) -> &'static str {
    if bundle.abi() == 2 {
        "abi-v2"
    } else {
        ML_ABI
    }
}

#[derive(Clone, Debug)]
pub struct MlStatus {
    pub ml_available: bool,
    pub reason: Option<String>,
    pub model_name: Option<String>,
    pub manifest_digest: Option<String>,
    pub route: Option<String>,
    pub abi: &'static str,
}

impl MlStatus {
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            ml_available: false,
            reason: Some(reason.into()),
            model_name: None,
            manifest_digest: None,
            route: None,
            abi: ML_ABI,
        }
    }

    pub fn json(&self) -> Value {
        json!({
            "available": self.ml_available,
            "ml_available": self.ml_available,
            "reason": self.reason,
            "model_name": self.model_name,
            "manifest_digest": self.manifest_digest,
            "route": self.route,
            "abi": self.abi,
        })
    }
}

/// Why nothing learned answers when no model directory is found.
pub const NO_MODELS: &str =
    "no learned models installed: run `sci models install` or set SCI_MODEL_DIR";

pub fn status_for_dir(dir: Option<&Path>) -> MlStatus {
    let Some(dir) = dir else {
        return MlStatus::unavailable(NO_MODELS);
    };
    match ModelBundle::load(dir) {
        Ok(bundle) => MlStatus {
            ml_available: true,
            reason: None,
            model_name: Some(bundle.model_name().to_owned()),
            manifest_digest: Some(bundle.manifest_digest.clone()),
            route: Some(bundle.calibration.route_name.clone()),
            abi: abi_label(&bundle),
        },
        Err(error) => MlStatus::unavailable(error.to_string()),
    }
}

/// Where `sci models install` puts the models and where they are looked up
/// when `SCI_MODEL_DIR` is absent: `$XDG_DATA_HOME/sci/models`, else
/// `~/.local/share/sci/models`.
pub fn default_model_dir() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".local/share"))
        })?;
    Some(data.join("sci/models"))
}

/// The model directory of this process: `SCI_MODEL_DIR` when it is set (an
/// empty value turns the learned models off), else the default directory once
/// models were installed there.
pub fn model_dir_from_env() -> Option<PathBuf> {
    match std::env::var_os("SCI_MODEL_DIR") {
        Some(value) => Some(value)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from),
        None => default_model_dir().filter(|dir| dir.is_dir()),
    }
}

/// What the model directory `dir` can serve, for `sci models status`.
pub fn models_status(dir: Option<&Path>) -> Value {
    let levels: Vec<Value> = (1..=MAX_DEPTH)
        .map(|depth| {
            let runtime = Runtime::resolve_in(dir, Some(depth), MAX_DEPTH, None);
            json!({
                "depth": depth,
                "available": runtime.depth == depth && runtime.bundle.is_some()
                    && (depth < 2 || runtime.vectors.is_some()),
                "model_name": runtime.status.model_name.filter(|_| runtime.depth == depth),
                "route": runtime.status.route.filter(|_| runtime.depth == depth),
                "certified": runtime.bundle.as_ref().filter(|_| runtime.depth == depth)
                    .map(ModelBundle::certified),
                "hotspot_head": runtime.bundle.as_ref().filter(|_| runtime.depth == depth)
                    .map(|bundle| bundle.hotspot().is_some()),
                "vectors": runtime.vectors.as_ref().map(Vectors::source),
                "note": runtime.note.or(runtime.status.reason),
            })
        })
        .collect();
    json!({
        "compiled": true,
        "model_dir": dir.map(|dir| dir.display().to_string()),
        "default_model_dir": default_model_dir().map(|dir| dir.display().to_string()),
        "levels": levels,
    })
}

/// Status of the ML tier for the current environment.
pub fn status_from_env() -> MlStatus {
    load_from_env().0
}

/// The bundle the environment selects at its default depth.
pub fn load_from_env() -> (MlStatus, Option<ModelBundle>) {
    let runtime = Runtime::resolve_in(model_dir_from_env().as_deref(), None, MAX_DEPTH, None);
    (runtime.status, runtime.bundle)
}

/// The learned models of one request, resolved on first use: a tool that never
/// asks for them never loads them.
pub(crate) struct Session {
    depth: Option<u8>,
    cap: u8,
    cache: Option<PathBuf>,
    runtime: std::sync::OnceLock<Runtime>,
}

impl Session {
    /// `cap` is the policy's `max_depth`; `cache` is where vectors persist.
    pub(crate) fn new(depth: Option<u8>, cap: u8, cache: Option<&Path>) -> Self {
        Self {
            depth,
            cap,
            cache: cache.map(Path::to_owned),
            runtime: std::sync::OnceLock::new(),
        }
    }

    pub(crate) fn runtime(&self) -> &Runtime {
        self.runtime.get_or_init(|| {
            Runtime::resolve_in(
                model_dir_from_env().as_deref(),
                self.depth,
                self.cap,
                self.cache.as_deref(),
            )
        })
    }

    /// Whether the request explicitly asks for the encoder depth, known
    /// before any model is loaded: such a caller said it can wait.
    pub(crate) fn deep(depth: Option<u8>, cap: u8) -> bool {
        depth.or_else(runtime::env_depth).unwrap_or(1).min(cap) >= 2
    }
}

#[derive(Clone, Debug)]
pub struct PairFeatureVector {
    pub x: [f32; FEATURE_DIM],
    pub valid: [f32; FEATURE_DIM],
    pub modalities: [f32; MODALITY_DIM],
    pub critical_unknown_fraction: f32,
}

impl PairFeatureVector {
    pub fn to_pair_view(&self) -> PairView {
        PairView::new(self.x, self.valid, self.modalities)
    }
}

pub fn build_pair_features(
    left: &FunctionIr,
    right: &FunctionIr,
    comparison: &sci_blast::ChunkComparison,
) -> PairFeatureVector {
    let mut x = [0.0f32; FEATURE_DIM];
    let mut valid = [0.0f32; FEATURE_DIM];
    let mut modalities = [0.0f32; MODALITY_DIM];

    // 0..256 projected difference/product, 256..264 MaxSim: no local encoder,
    // so these slots stay masked as absent rather than fabricated.
    valid[..(256 + 8)].fill(0.0);

    let blast_offset = 256 + 8;
    let blast = blast_features(left, right, comparison);
    for (index, (value, mask)) in blast.into_iter().enumerate() {
        x[blast_offset + index] = value;
        valid[blast_offset + index] = mask;
    }

    let ir_offset = blast_offset + BLAST_FEATURE_DIM;
    let ir = ir_features(left, right);
    for (index, (value, mask)) in ir.into_iter().enumerate() {
        x[ir_offset + index] = value;
        valid[ir_offset + index] = mask;
    }

    let quality_offset = ir_offset + IR_FEATURE_DIM;
    let (quality, critical_unknown_fraction) = quality_features(left, right);
    for (index, (value, mask)) in quality.into_iter().enumerate() {
        x[quality_offset + index] = value;
        valid[quality_offset + index] = mask;
    }

    // Modalities order: embeddings, MaxSim, BLAST, signature, CFG, DFG, types, effects.
    modalities[0] = 0.0;
    modalities[1] = 0.0;
    modalities[2] = 1.0;
    modalities[3] = 1.0;
    modalities[4] = 1.0;
    modalities[5] = 1.0;
    modalities[6] = if valid[quality_offset..quality_offset + QUALITY_FEATURE_DIM]
        .iter()
        .any(|mask| *mask > 0.0)
    {
        1.0
    } else {
        0.0
    };
    modalities[7] = 1.0;

    PairFeatureVector {
        x,
        valid,
        modalities,
        critical_unknown_fraction,
    }
}

fn blast_features(
    left: &FunctionIr,
    right: &FunctionIr,
    comparison: &sci_blast::ChunkComparison,
) -> [(f32, f32); BLAST_FEATURE_DIM] {
    let left_len = instruction_count(left).max(1) as f32;
    let right_len = instruction_count(right).max(1) as f32;
    let (pair_len, left_only, right_only, gap_opens, gap_extend) = comparison
        .alignment
        .as_ref()
        .map(|alignment| {
            let mut pair_len = 0usize;
            let mut left_only = 0usize;
            let mut right_only = 0usize;
            let mut gap_opens = 0usize;
            let mut in_gap = false;
            for run in &alignment.path {
                match run.step {
                    sci_blast::Step::Pair => {
                        pair_len += run.len;
                        in_gap = false;
                    }
                    sci_blast::Step::LeftOnly => {
                        left_only += run.len;
                        if !in_gap {
                            gap_opens += 1;
                        }
                        in_gap = true;
                    }
                    sci_blast::Step::RightOnly => {
                        right_only += run.len;
                        if !in_gap {
                            gap_opens += 1;
                        }
                        in_gap = true;
                    }
                }
            }
            (
                pair_len,
                left_only,
                right_only,
                gap_opens,
                left_only + right_only,
            )
        })
        .unwrap_or_default();
    let aligned = pair_len + left_only + right_only;
    let score = comparison
        .alignment
        .as_ref()
        .map_or(0.0, |alignment| alignment.score as f32);
    let score_norm = (score / (3.0 * aligned.max(1) as f32)).clamp(0.0, 1.0);
    let max_len = left_len.max(right_len);
    let values = [
        score_norm,
        score_norm / max_len.max(1.0),
        comparison.aligned_coverage.0.clamp(0.0, 1.0) as f32,
        comparison.aligned_coverage.1.clamp(0.0, 1.0) as f32,
        (aligned as f32).ln_1p(),
        pair_len as f32,
        (pair_len.saturating_sub(0)) as f32 * 0.0,
        gap_opens as f32,
        gap_extend as f32,
        comparison.stats.hits as f32,
        comparison.stats.rescued_seeds as f32,
        0.0,
        comparison.stats.wl_neighbor_overflows as f32,
        f32::from(u8::from(comparison.partial_left)),
        f32::from(u8::from(comparison.partial_right)),
        f32::from(u8::from(comparison.stats.truncated)),
    ];
    std::array::from_fn(|index| (values[index], 1.0))
}

fn ir_features(left: &FunctionIr, right: &FunctionIr) -> [(f32, f32); IR_FEATURE_DIM] {
    let families: Vec<(BTreeMap<String, u32>, BTreeMap<String, u32>)> = vec![
        (signature_bag(left), signature_bag(right)),
        (opcode_bag(left), opcode_bag(right)),
        (cfg_bag(left), cfg_bag(right)),
        (dfg_bag(left), dfg_bag(right)),
        (type_bag(left), type_bag(right)),
        (alias_bag(left), alias_bag(right)),
        (effect_bag(left), effect_bag(right)),
        (output_bag(left), output_bag(right)),
    ];
    let mut output = [(0.0f32, 0.0f32); IR_FEATURE_DIM];
    for (family_index, (a, b)) in families.iter().enumerate() {
        let (jaccard, coverage_a, coverage_b) = multiset_similarity(a, b);
        let base = family_index * 3;
        let has_a = !a.is_empty();
        let has_b = !b.is_empty();
        output[base] = (jaccard, 1.0);
        output[base + 1] = (coverage_a, if has_a { 1.0 } else { 0.0 });
        output[base + 2] = (coverage_b, if has_b { 1.0 } else { 0.0 });
    }
    output
}

/// ABI v2 opcode, CFG, def-use and exit families (`pair[283..292]`,
/// `pair[301..304]`) from fine semantic tokens, in the v1 slot convention:
/// Jaccard always valid, coverages valid when their side is non-empty.
pub(crate) fn semantic_ir_features(
    left: &semantic::SemanticIr<'_>,
    right: &semantic::SemanticIr<'_>,
    x: &mut [f32; FEATURE_DIM],
    valid: &mut [f32; FEATURE_DIM],
) {
    let families = [
        (283, left.opcode_bag(), right.opcode_bag()),
        (286, left.cfg_bag(), right.cfg_bag()),
        (289, left.dfg_bag(), right.dfg_bag()),
        (301, left.output_bag(), right.output_bag()),
    ];
    for (base, a, b) in families {
        let (jaccard, coverage_a, coverage_b) = multiset_similarity(&a, &b);
        x[base..base + 3].copy_from_slice(&[jaccard, coverage_a, coverage_b]);
        valid[base..base + 3].copy_from_slice(&[
            1.0,
            f32::from(u8::from(!a.is_empty())),
            f32::from(u8::from(!b.is_empty())),
        ]);
    }
}

fn quality_features(
    left: &FunctionIr,
    right: &FunctionIr,
) -> ([(f32, f32); QUALITY_FEATURE_DIM], f32) {
    let left_metrics = ResolutionMetrics::for_function(left);
    let right_metrics = ResolutionMetrics::for_function(right);
    let mut output = [(0.0f32, 0.0f32); QUALITY_FEATURE_DIM];
    let mut write_group = |offset: usize, counts: &[&sci_ir::FactCounts]| {
        let applicable: u64 = counts.iter().map(|count| count.applicable).sum();
        let usable: u64 = counts.iter().map(|count| count.usable).sum();
        let exact: u64 = counts.iter().map(|count| count.exact).sum();
        let unknown: u64 = counts.iter().map(|count| count.unknown).sum();
        let evaluated: u64 = counts.iter().map(|count| count.evaluated).sum();
        if applicable == 0 {
            return 0.0f32;
        }
        let denominator = applicable as f32;
        output[offset] = (usable as f32 / denominator, 1.0);
        output[offset + 1] = (exact as f32 / denominator, 1.0);
        output[offset + 2] = (unknown as f32 / denominator, 1.0);
        output[offset + 3] = (
            (applicable.saturating_sub(evaluated)) as f32 / denominator,
            1.0,
        );
        unknown as f32 / denominator
    };
    let left_all = fact_groups(&left_metrics);
    let right_all = fact_groups(&right_metrics);
    let left_unknown = write_group(0, &left_all);
    let right_unknown = write_group(4, &right_all);
    let dispatch_unknown = write_group(8, &[&left_metrics.dispatch, &right_metrics.dispatch]);
    let _ = write_group(12, &[&left_metrics.types, &right_metrics.types]);
    let _ = write_group(16, &[&left_metrics.effects, &right_metrics.effects]);
    // Overall group is anchored by the side metrics' already-filled groups.
    let overall_left = ResolutionMetrics::for_function(left);
    let overall_right = ResolutionMetrics::for_function(right);
    let overall_counts = [&overall_left.syntax, &overall_right.syntax];
    let _ = write_group(20, &overall_counts);
    let critical = (left_unknown + right_unknown + dispatch_unknown) / 3.0;
    (output, critical.clamp(0.0, 1.0))
}

fn fact_groups(metrics: &ResolutionMetrics) -> Vec<&sci_ir::FactCounts> {
    vec![
        &metrics.dispatch,
        &metrics.types,
        &metrics.ranges,
        &metrics.aliases,
        &metrics.effects,
        &metrics.exceptions,
        &metrics.syntax,
    ]
}

fn instruction_count(function: &FunctionIr) -> usize {
    function.blocks.iter().map(|block| block.insts.len()).sum()
}

fn signature_bag(function: &FunctionIr) -> BTreeMap<String, u32> {
    let mut bag = BTreeMap::new();
    bag.insert(format!("arity:{}", function.params.len()), 1);
    for (index, param) in function.params.iter().enumerate() {
        let kind = function
            .values
            .get(*param as usize)
            .map_or_else(|| "unknown".to_owned(), |value| type_label(&value.types));
        *bag.entry(format!("param{index}:{kind}")).or_default() += 1;
    }
    bag
}

fn opcode_bag(function: &FunctionIr) -> BTreeMap<String, u32> {
    let mut bag = BTreeMap::new();
    for inst in function.blocks.iter().flat_map(|block| &block.insts) {
        *bag.entry(inst.opcode.clone()).or_default() += 1;
    }
    bag
}

fn cfg_bag(function: &FunctionIr) -> BTreeMap<String, u32> {
    let mut bag = BTreeMap::new();
    for edge in &function.cfg {
        *bag.entry(format!("{:?}", edge.kind)).or_default() += 1;
    }
    bag
}

fn dfg_bag(function: &FunctionIr) -> BTreeMap<String, u32> {
    let mut bag = BTreeMap::new();
    for edge in &function.dfg {
        *bag.entry(format!("{}:{}", edge.operand, edge.user))
            .or_default() += 1;
    }
    bag
}

fn type_bag(function: &FunctionIr) -> BTreeMap<String, u32> {
    let mut bag = BTreeMap::new();
    for value in &function.values {
        *bag.entry(type_label(&value.types)).or_default() += 1;
    }
    bag
}

fn alias_bag(function: &FunctionIr) -> BTreeMap<String, u32> {
    let mut bag = BTreeMap::new();
    for alias in &function.aliases {
        *bag.entry(format!("{:?}", alias.fact)).or_default() += 1;
    }
    bag
}

fn effect_bag(function: &FunctionIr) -> BTreeMap<String, u32> {
    let mut bag = BTreeMap::new();
    for inst in function.blocks.iter().flat_map(|block| &block.insts) {
        *bag.entry(format!("{:?}/{:?}", inst.effects.must, inst.effects.may))
            .or_default() += 1;
    }
    bag
}

fn output_bag(function: &FunctionIr) -> BTreeMap<String, u32> {
    let mut bag = BTreeMap::new();
    for inst in function.blocks.iter().flat_map(|block| &block.insts) {
        if matches!(inst.opcode.as_str(), "py.return" | "py.raise" | "py.yield") {
            *bag.entry(inst.opcode.clone()).or_default() += 1;
        }
    }
    bag
}

fn type_label(types: &Knowledge<sci_ir::TypeSet>) -> String {
    match types {
        Knowledge::Exact(types) => format!("exact:{:?}", types.atoms),
        Knowledge::Approx(types) => format!("approx:{:?}", types.atoms),
        Knowledge::Conditional(types, _) => format!("conditional:{:?}", types.atoms),
        Knowledge::Unknown(_) => "unknown".into(),
    }
}

fn multiset_similarity(
    left: &BTreeMap<String, u32>,
    right: &BTreeMap<String, u32>,
) -> (f32, f32, f32) {
    let mut intersection = 0u64;
    let mut union = 0u64;
    let mut total_left = 0u64;
    let mut total_right = 0u64;
    for (key, left_count) in left {
        let right_count = right.get(key).copied().unwrap_or(0);
        let l = u64::from(*left_count);
        let r = u64::from(right_count);
        intersection += l.min(r);
        union += l.max(r);
        total_left += l;
        total_right += r;
    }
    for (key, right_count) in right {
        if !left.contains_key(key) {
            let r = u64::from(*right_count);
            union += r;
            total_right += r;
        }
    }
    let jaccard = if union > 0 {
        intersection as f32 / union as f32
    } else {
        0.0
    };
    let coverage_a = if total_left > 0 {
        intersection as f32 / total_left as f32
    } else {
        0.0
    };
    let coverage_b = if total_right > 0 {
        intersection as f32 / total_right as f32
    } else {
        0.0
    };
    (jaccard, coverage_a, coverage_b)
}

pub struct CostFeatureVector {
    pub pooled: [f32; POOLED_DIM],
    pub context: [f32; CONTEXT_DIM],
    pub valid: [f32; CONTEXT_DIM],
    pub opaque_dominant: bool,
}

/// The sci-cost part of `opaque_dominant`: an opaque dependency of the
/// function, an opaque symbol in its summary, or an unknown CPU cost whose
/// reasons name an opaque call.
pub fn sci_cost_opaque(function: &FunctionIr, report: &sci_cost::ModuleCostReport) -> bool {
    report
        .opaque_dependencies
        .iter()
        .any(|dependency| dependency.function == function.id)
        || report.function(function.id).is_some_and(|summary| {
            !summary.opaque_symbols.is_empty()
                || summary.cpu.status == sci_cost::CostStatus::Unknown
                    && !summary.unknown_reasons.is_empty()
                    && summary
                        .unknown_reasons
                        .iter()
                        .any(|reason| reason.contains("opaque"))
        })
}

/// Static ABI v2 `opaque_dominant` of [`build_cost_features`], without the
/// bundle-dependent site failure: the sci-cost rule, an opaque symbol at any
/// region site (nested functions included), or no site at all.
///
/// Admissibility (`site[31]`) is a model input, not an abstention rule: most
/// measured actionable functions have no catalogued alternative, and forcing
/// UNKNOWN on them also dropped their CPU / RAM classes.
pub fn static_opaque_dominant(function: &FunctionIr, report: &sci_cost::ModuleCostReport) -> bool {
    let sites = features::region_sites(report, function.id, &function.span);
    sci_cost_opaque(function, report) || v2_sites_opaque(&sites)
}

fn v2_sites_opaque(sites: &[sci_cost::SiteCost]) -> bool {
    sites.is_empty()
        || sites
            .iter()
            .any(|site| features::site_row(site)[29] == Some(1.))
}

/// Encoder vectors of the route: `None` for a route that reads no embedding,
/// an error when the route needs vectors that the runtime could not provide.
pub(crate) fn route_vectors(runtime: &Runtime) -> Result<Option<&Vectors>, String> {
    let Some(bundle) = &runtime.bundle else {
        return Ok(None);
    };
    if bundle.calibration.encoder_sha256.is_empty() {
        return Ok(None);
    }
    runtime.vectors.as_ref().map(Some).ok_or_else(|| {
        runtime
            .note
            .clone()
            .unwrap_or_else(|| "SCI_EMBEDDINGS is not set".into())
    })
}

pub(crate) fn project_source_windows(
    source: &str,
    span: &sci_ir::Span,
    bundle: &ModelBundle,
    vectors: &Vectors,
) -> Vec<[f32; 128]> {
    let Some(text) = source.get(span.start as usize..span.end as usize) else {
        return Vec::new();
    };
    vectors
        .windows(text)
        .iter()
        .filter_map(|v| bundle.project(v))
        .collect()
}

/// [`route_vectors`] of an audited ABI v2 bundle; ABI v1 reads no vector.
fn runtime_store(runtime: &Runtime) -> Result<Option<&Vectors>, String> {
    let Some(bundle) = &runtime.bundle else {
        return Ok(None);
    };
    if bundle.abi() != 2 {
        return Ok(None);
    }
    if !bundle.certified() {
        return Err("audit_passed is false".into());
    }
    route_vectors(runtime)
}

/// Start `data.ml` from the runtime status; `None` when no bundle serves the request.
fn begin<'a>(out: &mut Value, session: &'a Session) -> Option<(&'a Runtime, &'a ModelBundle)> {
    let runtime = session.runtime();
    out["data"]["ml_available"] = json!(runtime.status.ml_available);
    out["data"]["ml"] = runtime.status_json();
    let Some(bundle) = &runtime.bundle else {
        out["data"]["ml"]["abstained"] = json!(true);
        return None;
    };
    Some((runtime, bundle))
}

fn abstain(out: &mut Value, reason: impl Into<String>) {
    out["data"]["ml_available"] = json!(false);
    let depth = out["data"]["ml"]["depth"].take();
    let ml = &mut out["data"]["ml"];
    if !depth.is_null() {
        ml["depth"] = depth;
    }
    ml["available"] = json!(false);
    ml["ml_available"] = json!(false);
    ml["abstained"] = json!(true);
    ml["reason"] = json!(reason.into());
}

pub fn build_cost_features(
    function: &FunctionIr,
    report: &sci_cost::ModuleCostReport,
    bundle: &ModelBundle,
) -> CostFeatureVector {
    build_cost_features_with_embeddings(function, report, bundle, "", None)
}

fn build_cost_features_with_embeddings(
    function: &FunctionIr,
    report: &sci_cost::ModuleCostReport,
    bundle: &ModelBundle,
    source: &str,
    store: Option<&Vectors>,
) -> CostFeatureVector {
    let summary = report.function(function.id);
    let v2 = bundle.abi() == 2;
    // ABI v2 also sees the sites of nested functions (closures, recursive
    // helpers); ABI v1 keeps its historical own-sites input.
    let region;
    let sites = if v2 {
        region = features::region_sites(report, function.id, &function.span);
        region.as_slice()
    } else {
        summary
            .map(|summary| summary.sites.as_slice())
            .unwrap_or(&[])
    };
    let mut mean_hidden = [0.0f64; 64];
    let mut max_hidden = [0.0f32; 64];
    let mut site_count = 0usize;
    let mut failed = false;
    for site in sites.iter().take(if v2 { sites.len() } else { 64 }) {
        let (features, valid) = if v2 {
            let row = features::site_row(site);
            (
                row.map(Option::unwrap_or_default),
                row.map(|x| f32::from(x.is_some())),
            )
        } else {
            site_features(site)
        };
        if let Some(hidden) = bundle.site(&features, &valid) {
            site_count += 1;
            for index in 0..64 {
                mean_hidden[index] += hidden[index] as f64;
                if hidden[index] > max_hidden[index] {
                    max_hidden[index] = hidden[index];
                }
            }
        } else {
            failed = true;
        }
    }
    if site_count > 0 {
        for value in &mut mean_hidden {
            *value /= site_count as f64;
        }
    }
    let mut pooled = [0.0f32; POOLED_DIM];
    // Mean and max of hidden (128), then masked chunk-projection mean (128).
    pooled[0..64].copy_from_slice(&mean_hidden.map(|x| x as f32));
    pooled[64..128].copy_from_slice(&max_hidden);
    let opaque_dominant = sci_cost_opaque(function, report);
    let context = [
        0.0,
        0.0,
        0.0,
        site_count as f32,
        1.0,
        1.0,
        0.0,
        f32::from(u8::from(site_count > 0)),
    ];
    let valid = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0];
    let (mut context, mut valid) = if v2 {
        let row = features::context_row(sites);
        (
            row.map(Option::unwrap_or_default),
            row.map(|x| f32::from(x.is_some())),
        )
    } else {
        (context, valid)
    };
    if v2 {
        if let Some(store) = store {
            let projections = project_source_windows(source, &function.span, bundle, store);
            if !projections.is_empty() {
                for (i, x) in pooled[128..256].iter_mut().enumerate() {
                    *x = (projections.iter().map(|v| f64::from(v[i])).sum::<f64>()
                        / projections.len() as f64) as f32;
                }
                context[6] = 1.;
                valid[6] = 1.;
            }
        }
    }
    let opaque_dominant = opaque_dominant || (v2 && (failed || v2_sites_opaque(sites)));
    let _ = COST_CLASSES;
    let _ = COST_QUANTILES;
    let _ = SITE_DIM;
    let _ = CONTEXT_DIM;
    CostFeatureVector {
        pooled,
        context,
        valid,
        opaque_dominant,
    }
}

fn site_features(site: &sci_cost::SiteCost) -> ([f32; SITE_DIM], [f32; SITE_DIM]) {
    let mut features = [0.0f32; SITE_DIM];
    let mut valid = [1.0f32; SITE_DIM];
    let loop_factors = site
        .factors
        .iter()
        .filter(|factor| factor.kind == sci_cost::AmplificationKind::Loop)
        .count();
    let call_factors = site
        .factors
        .iter()
        .filter(|factor| factor.kind == sci_cost::AmplificationKind::Call)
        .count();
    features[0] = (loop_factors as f32).ln_1p();
    features[8] = (call_factors as f32).ln_1p();
    features[16] = (site.loop_path.len() as f32).ln_1p();
    features[17] = (site.call_path.len() as f32).ln_1p();
    features[18] = symbolic_magnitude(&site.intrinsic.cpu);
    features[19] = symbolic_magnitude(&site.amplified.cpu);
    features[20] = symbolic_magnitude(&site.amplified.peak_extra_bytes);
    features[21] = symbolic_magnitude(&site.amplified.cumulative_alloc_bytes);
    features[22] = site
        .intrinsic
        .output_bytes
        .as_ref()
        .map_or(0.0, symbolic_magnitude);
    features[23] = site.loop_bounds.len() as f32;
    features[24] = 0.0;
    features[25] = 8.0;
    features[26] = f32::from(u8::from(site.retained_peak));
    features[27] = f32::from(u8::from(site.retained_peak));
    features[28] = 0.0;
    features[29] = f32::from(u8::from(site.opaque_symbol.is_some()));
    features[30] = f32::from(u8::from(site.opaque_symbol.is_some()));
    features[31] = f32::from(u8::from(
        site.catalog_target.is_some() && !site.optimality_gap.is_no_proven_gain(),
    ));
    valid[0] = f32::from(u8::from(loop_factors > 0));
    valid[8] = f32::from(u8::from(call_factors > 0));
    (features, valid)
}

fn symbolic_magnitude(cost: &sci_cost::SymbolicCost) -> f32 {
    if let Some(value) = cost.constant_value() {
        return (value as f32).ln_1p();
    }
    let text = cost.to_string();
    let variables = text
        .matches(|character: char| character.is_ascii_alphabetic())
        .count();
    (variables.max(1) as f32).ln_1p()
}

/// Instructions and dependences of `function` as the graph hotspot head reads them: the
/// `inspect_semantic_ir` graph of the whole function, in instruction order, with the
/// source span of every kept node.
pub fn hotspot_graph(function: &FunctionIr) -> (sci_ml::HotspotGraph, Vec<sci_ir::Span>) {
    let insts: Vec<_> = function
        .blocks
        .iter()
        .flat_map(|block| &block.insts)
        .filter(|inst| function.span.intersects(&inst.span))
        .collect();
    let index: BTreeMap<_, _> = insts
        .iter()
        .enumerate()
        .map(|(position, inst)| (inst.id, position))
        .collect();
    let opcodes: Vec<&str> = insts.iter().map(|inst| inst.opcode.as_str()).collect();
    let edges: Vec<(usize, usize, &str)> = function
        .pdg
        .iter()
        .filter_map(|edge| {
            use sci_ir::Dependence::*;
            let kind = match edge.kind {
                Data => "data",
                Control => "control",
                Memory => "memory",
                Effect => "effect",
                Exception => "exception",
            };
            Some((*index.get(&edge.from)?, *index.get(&edge.to)?, kind))
        })
        .collect();
    let graph = sci_ml::HotspotGraph::new(&opcodes, &edges);
    let spans = insts
        .iter()
        .take(graph.len())
        .map(|inst| inst.span.clone())
        .collect();
    (graph, spans)
}

/// The instruction span the graph head ranks first in `function`, with the calibrated
/// probability mass of every node sharing that span. `None` without a graph head or
/// without a located instruction.
pub fn hotspot_json(bundle: &ModelBundle, function: &FunctionIr, source: &str) -> Option<Value> {
    let model = bundle.hotspot()?;
    let (graph, spans) = hotspot_graph(function);
    let output = model.run(&graph, &[0.; sci_ml::hotspot::CONTEXT])?;
    let top = output
        .ranking()
        .into_iter()
        .find(|&node| spans[node].start < spans[node].end)?;
    let span = &spans[top];
    let p: f32 = spans
        .iter()
        .zip(&output.probabilities)
        .filter(|(other, _)| other.start == span.start && other.end == span.end)
        .map(|(_, p)| p)
        .sum();
    let line = |byte: u64| {
        let end = usize::try_from(byte).map_or(source.len(), |b| b.min(source.len()));
        source.as_bytes()[..end]
            .iter()
            .filter(|&&c| c == b'\n')
            .count()
            + 1
    };
    let text = source
        .get(span.start as usize..span.end as usize)
        .map(|text| text.chars().take(160).collect::<String>());
    Some(json!({
        "start_byte": span.start,
        "end_byte": span.end,
        "start_line": line(span.start),
        "end_line": line(span.end.saturating_sub(1).max(span.start)),
        "p": p.min(1.),
        "text": text,
        "nodes": graph.len(),
        "source": "graph",
    }))
}

pub fn pair_prediction_json(prediction: &PairPrediction) -> Value {
    json!({
        "abstained": prediction.abstained,
        "reason": prediction.reason,
        "level": prediction.level,
        "p": prediction.p,
        "confidence": prediction.confidence,
        "p_indeterminate": prediction.p_indeterminate,
        "u": prediction.u,
        "sign": prediction.sign,
        "contradiction": prediction.contradiction,
        "similarity_pct": prediction.similarity_pct,
        "is_duplicate": prediction.is_duplicate,
        "audit_passed": prediction.audit_passed,
        "confidences": prediction.confidences,
        "digest": prediction.digest,
    })
}

fn head_decision_json(head: &sci_ml::HeadDecision) -> Value {
    json!({
        "p": head.p,
        "confidence": head.confidence,
        "p_indeterminate": head.u,
        "decision": head.decision,
        "abstained": head.decision.is_none(),
        "reason": head.reason,
        "contradiction": head.contradiction,
    })
}

/// Agent-facing JSON of the ABI v2 cascade. The calibrated probabilities are always
/// present; `abstained` and `reason` say whether they carry a guaranteed verdict.
pub fn views_decision_json(
    bundle: &ModelBundle,
    decision: &sci_ml::ViewsDecision,
    features: &PairFeatureVector,
) -> Value {
    let pair = &decision.pair;
    json!({
        "available": true,
        "ml_available": true,
        "abi": abi_label(bundle),
        "model_name": bundle.model_name(),
        "manifest_digest": bundle.manifest_digest,
        "route": bundle.calibration.route_name,
        "p_duplicate": pair.p,
        "is_duplicate": pair.decision,
        "abstained": pair.decision.is_none(),
        "reason": pair.reason,
        "prediction": head_decision_json(pair),
        "local": head_decision_json(&decision.span),
        "p_factorizable": decision.p_factorizable,
        "factorizable": decision.factorizable,
        "critical_unknown_fraction": features.critical_unknown_fraction,
        "p_clone": decision.pair_view.p_clone,
        "p_indeterminate": decision.pair_view.p_indeterminate,
        "confidence": decision.pair_view.confidence,
        "p_local": decision.span_view.p_local,
        "span_p_indeterminate": decision.span_view.p_indeterminate,
        "span_rank": decision.span_view.p_local * (1. - decision.span_view.p_indeterminate),
        "digest": decision.digest,
    })
}

pub fn cost_prediction_json(prediction: &CostPrediction) -> Value {
    json!({
        "cpu_class": prediction.cpu_class,
        "peak_class": prediction.peak_class,
        "prob_already_optimal": prediction.prob_already_optimal,
        "uncertainty": prediction.uncertainty,
        "verdict": prediction.verdict.as_str(),
        "eligible_alert": prediction.eligible_alert,
        "opaque_dominant": prediction.opaque_dominant,
        "recommendation": prediction.recommendation,
        "reason": prediction.reason,
        "digest": prediction.digest,
        "quantiles": prediction.quantiles.map(|quantiles| {
            quantiles
                .iter()
                .map(|quantile| {
                    json!({
                        "median": quantile.median,
                        "lower": quantile.lower,
                        "upper": quantile.upper,
                    })
                })
                .collect::<Vec<_>>()
        }),
    })
}

pub(crate) fn enrich_compare_chunks(
    out: &mut Value,
    left: &Resolved<'_>,
    right: &Resolved<'_>,
    comparison: &sci_blast::ChunkComparison,
    proof_unknown: bool,
    session: &Session,
) {
    let Some((runtime, bundle)) = begin(out, session) else {
        return;
    };
    let features = if bundle.abi() == 2 {
        use features::{local_features, Fragment};
        let store = match runtime_store(runtime) {
            Ok(store) => store,
            Err(e) => return abstain(out, e),
        };
        let project = |source: &str, span: &sci_ir::Span| {
            store
                .map(|store| project_source_windows(source, span, bundle, store))
                .unwrap_or_default()
        };
        let x = project(left.source, &comparison.requested_left);
        let y = project(right.source, &comparison.requested_right);
        if store.is_some() && (x.is_empty() || y.is_empty()) {
            return abstain(
                out,
                "missing or invalid stored embedding for comparison span",
            );
        }
        let raw = local_features(
            Fragment {
                ir: left.function(),
                source: left.source,
                span: &comparison.requested_left,
                projections: &x,
            },
            Fragment {
                ir: right.function(),
                source: right.source,
                span: &comparison.requested_right,
                projections: &y,
            },
            comparison,
        );
        let view = raw.pair.to_pair_view();
        let decision = match bundle.decide_views(&view, &raw.span, &raw.valid) {
            Ok(decision) => decision,
            Err(e) => return abstain(out, e.to_string()),
        };
        out["data"]["ml"] = views_decision_json(bundle, &decision, &raw.pair);
        out["data"]["ml"]["depth"] = runtime.depth_json();
        // Where the depth-2 model abstains, the depth-1 model, which reads no
        // code vector, may still answer. Its answer is given beside the
        // abstention, under its own name: the two are not merged.
        let shallow = (decision.pair.decision.is_none() && store.is_some())
            .then(|| runtime.shallow())
            .flatten()
            .and_then(|shallow| {
                let raw = local_features(
                    Fragment {
                        ir: left.function(),
                        source: left.source,
                        span: &comparison.requested_left,
                        projections: &[],
                    },
                    Fragment {
                        ir: right.function(),
                        source: right.source,
                        span: &comparison.requested_right,
                        projections: &[],
                    },
                    comparison,
                );
                let view = raw.pair.to_pair_view();
                let decision = shallow.decide_views(&view, &raw.span, &raw.valid).ok()?;
                Some((shallow, decision.pair))
            });
        if let Some((shallow, pair)) = &shallow {
            out["data"]["ml"]["depth1"] = json!({
                "p_duplicate": pair.p,
                "is_duplicate": pair.decision,
                "abstained": pair.decision.is_none(),
                "reason": pair.reason,
                "model_name": shallow.model_name(),
                "manifest_digest": shallow.manifest_digest,
                "route": shallow.calibration.route_name,
                "reading": "The depth-2 model abstained on this pair. This is the answer of the depth-1 model, which reads the engine's measurements and no code vector. It is given beside the abstention, not in place of it.",
            });
        }
        if proof_unknown {
            // The sentence the reader sees first says what the models said.
            let p = decision.pair.p;
            out["reason"]["message"] = json!(match (decision.pair.decision, &shallow) {
                (Some(true), _) => format!(
                    "No deterministic proof. The learned model scores the pair as a duplicate (p = {p:.2}): a lead to open, not a proof."
                ),
                (Some(false), _) => format!(
                    "No deterministic proof. The learned model scores the pair as not a duplicate (p = {p:.2}): it recognises copies, not two writings of one purpose."
                ),
                (None, Some((_, pair))) if pair.decision == Some(true) => format!(
                    "No deterministic proof. The depth-2 model abstains ({}); the depth-1 model scores the pair as a duplicate (p = {:.2}): a lead to open, not a proof.",
                    decision.pair.reason.as_deref().unwrap_or("low confidence"),
                    pair.p
                ),
                (None, _) => format!(
                    "No deterministic proof, and the learned model abstains ({}).",
                    decision.pair.reason.as_deref().unwrap_or("low confidence")
                ),
            });
            if let Some(duplicate) = decision.pair.decision {
                out["similarity_pct"] = json!(100. * decision.pair.p);
                out["is_duplicate"] = json!(duplicate);
            }
        }
        return;
    } else {
        build_pair_features(left.function(), right.function(), comparison)
    };
    let full = features.to_pair_view();
    let r0 = PairView::new(
        [0.0f32; FEATURE_DIM],
        [0.0f32; FEATURE_DIM],
        [0.0f32; MODALITY_DIM],
    );
    let mut r1 = features.to_pair_view();
    let blast_start = 256 + 8;
    let blast_end = blast_start + BLAST_FEATURE_DIM;
    for index in (blast_start..blast_end).chain(blast_end + IR_FEATURE_DIM..FEATURE_DIM) {
        r1.valid[index] = 0.0;
        r1.x[index] = 0.0;
    }
    r1.modalities[3..].fill(0.0);
    let mut r2 = full;
    for index in (blast_start + BLAST_FEATURE_DIM + IR_FEATURE_DIM)..FEATURE_DIM {
        r2.valid[index] = 0.0;
        r2.x[index] = 0.0;
    }
    r2.modalities[6] = 0.0;
    r2.modalities[7] = 0.0;
    let views = [r0, r1, r2, full];
    if let Some(prediction) =
        bundle.predict_pair_views_with_unknowns(&views, features.critical_unknown_fraction)
    {
        let prediction_json = pair_prediction_json(&prediction);
        out["data"]["ml"] = json!({
            "available": true,
            "ml_available": true,
            "abi": abi_label(bundle),
            "model_name": bundle.model_name(),
            "manifest_digest": bundle.manifest_digest,
            "route": bundle.calibration.route_name,
            "critical_unknown_fraction": features.critical_unknown_fraction,
            "prediction": prediction_json,
            "depth": runtime.depth_json(),
        });
        if proof_unknown {
            if let Some(similarity) = prediction.similarity_pct {
                out["similarity_pct"] = json!(similarity);
            }
            if let Some(duplicate) = prediction.is_duplicate {
                out["is_duplicate"] = json!(duplicate);
            }
        }
    }
}

fn runtime_cost(
    function: &FunctionIr,
    report: &sci_cost::ModuleCostReport,
    bundle: &ModelBundle,
    source: &str,
    store: Option<&Vectors>,
) -> Result<CostPrediction, String> {
    let features = build_cost_features_with_embeddings(function, report, bundle, source, store);
    if store.is_some() && features.context[6] != 1. {
        return Err(format!(
            "missing or invalid stored embedding for function {}",
            function.id
        ));
    }
    let input = CostInput::new(
        features.pooled,
        features.context,
        features.valid,
        features.opaque_dominant,
    );
    bundle
        .predict_cost_checked(&input)
        .map_err(|e| e.to_string())
}

pub(crate) fn enrich_resource_cost(
    out: &mut Value,
    function: &FunctionIr,
    source: &str,
    report: &sci_cost::ModuleCostReport,
    session: &Session,
) {
    let Some((runtime, bundle)) = begin(out, session) else {
        return;
    };
    let store = match runtime_store(runtime) {
        Ok(store) => store,
        Err(e) => return abstain(out, e),
    };
    match runtime_cost(function, report, bundle, source, store) {
        Err(e) => abstain(out, e),
        Ok(prediction) => {
            out["data"]["ml"] = json!({
                "available": true,
                "ml_available": true,
                "abi": abi_label(bundle),
                "model_name": bundle.model_name(),
                "manifest_digest": bundle.manifest_digest,
                "route": bundle.calibration.route_name,
                "opaque_dominant": prediction.opaque_dominant,
                "cost": cost_prediction_json(&prediction),
                "hotspot": hotspot_json(bundle, function, source),
                "depth": runtime.depth_json(),
            });
        }
    }
}

pub(crate) fn enrich_scan_repo(
    out: &mut Value,
    corpus: &Corpus,
    scope: &crate::contract::Scope,
    limit: usize,
    deadline: &crate::Deadline,
    session: &Session,
) {
    let Some((runtime, bundle)) = begin(out, session) else {
        return;
    };
    let store = match runtime_store(runtime) {
        Ok(store) => store,
        Err(e) => return abstain(out, e),
    };
    let mut cost_models = Vec::new();
    for (path, file) in corpus.files.iter() {
        if cost_models.len() >= 16 {
            break;
        }
        let Some(source) = file.source.as_deref() else {
            continue;
        };
        let module = file.lower_shared(path);
        let Some(module) = (*module).as_ref() else {
            continue;
        };
        let report = sci_cost::ModuleCostAnalyzer::with_source_text(module, source).analyze();
        for function in &module.functions {
            if function.id == 0 || cost_models.len() >= 16 {
                continue;
            }
            match runtime_cost(function, &report, bundle, source, store) {
                Err(e) => return abstain(out, format!("{path}: {e}")),
                Ok(prediction) => cost_models.push(json!({
                    "path": path,
                    "function_id": function.id,
                    "opaque_dominant": prediction.opaque_dominant,
                    "cost": cost_prediction_json(&prediction),
                })),
            }
        }
    }
    out["data"]["ml"] = json!({
        "available": true,
        "ml_available": true,
        "abi": abi_label(bundle),
        "model_name": bundle.model_name(),
        "manifest_digest": bundle.manifest_digest,
        "route": bundle.calibration.route_name,
        "cost_models": cost_models,
        "depth": runtime.depth_json(),
    });
    discover::enrich(out, corpus, scope, None, limit, deadline, session);
}

/// `find_duplicates`: probable duplicates among all the functions in scope.
pub(crate) fn enrich_duplicates(
    out: &mut Value,
    corpus: &Corpus,
    scope: &crate::contract::Scope,
    limit: usize,
    deadline: &crate::Deadline,
    session: &Session,
) {
    if begin(out, session).is_some() {
        discover::enrich(out, corpus, scope, None, limit, deadline, session);
    }
}

/// `check_diff`: probable duplicates of the functions the diff touched. An
/// advisory next to the gate report, never part of it.
pub(crate) fn enrich_diff(
    out: &mut Value,
    corpus: &Corpus,
    scope: &crate::contract::Scope,
    touched: &dyn Fn(&crate::search::Entry<'_>) -> bool,
    limit: usize,
    deadline: &crate::Deadline,
    session: &Session,
) {
    if begin(out, session).is_some() {
        discover::enrich(out, corpus, scope, Some(touched), limit, deadline, session);
        discover::recommend(out);
    }
}

/// A server that starts: when the configured depth is 2 (`SCI_DEPTH`, under
/// the policy's `max_depth`), load the code encoder in the background so that
/// the first request finds it ready instead of paying for it.
pub(crate) fn warm_up(cap: u8) {
    if !Session::deep(None, cap) {
        return;
    }
    let runtime = Runtime::resolve_in(model_dir_from_env().as_deref(), None, cap, None);
    if let Some(Vectors::Device(device)) = &runtime.vectors {
        device.preload();
    }
}

/// `index_repository` / `update_index` at depth 2: encode the functions that
/// are not in the vector cache yet, within the time budget. Later requests
/// answer from the cache; an interrupted run resumes where it stopped.
pub(crate) fn warm_vectors(
    out: &mut Value,
    corpus: &Corpus,
    scope: &crate::contract::Scope,
    deadline: &crate::Deadline,
    session: &Session,
) {
    let runtime = session.runtime();
    if runtime.requested < 2 {
        return;
    }
    out["data"]["ml"] = runtime.status_json();
    let Ok(Some(vectors)) = route_vectors(runtime) else {
        return;
    };
    let texts: Vec<&str> = crate::search::entries(corpus, scope)
        .into_iter()
        .filter(|entry| entry.path.ends_with(".py"))
        .filter_map(|entry| {
            function_text(
                corpus.files[entry.path].source.as_deref(),
                &entry.function.span,
            )
        })
        .collect();
    let begin = std::time::Instant::now();
    let encoded = vectors.prefetch(&texts, true, &|| deadline.remaining_fraction() > 0.05);
    let indexed = texts
        .iter()
        .filter(|text| vectors.cached_head(text).is_some())
        .count();
    out["data"]["ml"]["vectors"] = json!({
        "functions": texts.len(),
        "indexed": indexed,
        "encoded_now": encoded,
        "complete": indexed == texts.len(),
        "seconds": begin.elapsed().as_secs_f64(),
        "source": vectors.source(),
        "head_tokens": sci_ml::head_tokens(),
    });
    if indexed < texts.len() {
        out["data"]["ml"]["vectors"]["next"] =
            json!("Run the same call again: encoding resumes from the cache.");
    }
}

/// Build a response-ready status for tests and adapters without environment mutation.
pub fn status_for_model_dir(dir: &Path) -> MlStatus {
    status_for_dir(Some(dir))
}

/// Optional helper used by cost adapters/tests; returns `Unknown` when opaque dominates.
pub fn cost_verdict_is_unknown(prediction: &CostPrediction) -> bool {
    prediction.verdict == CostVerdict::Unknown
}

/// Return the ABI v1 feature vector dimensions as a JSON descriptor.
pub fn feature_layout_json() -> Value {
    json!({
        "abi": ML_ABI,
        "x": FEATURE_DIM,
        "projected": 256,
        "maxsim": 8,
        "blast": BLAST_FEATURE_DIM,
        "ir": IR_FEATURE_DIM,
        "quality": QUALITY_FEATURE_DIM,
        "modalities": MODALITY_DIM,
        "site": SITE_DIM,
        "context": CONTEXT_DIM,
        "pooled": POOLED_DIM,
    })
}

/// Minimum cosine between encoder vectors for a G3 candidate.
pub const G3_MIN_COSINE: f32 = 0.35;
/// G3 scores are `G3_SCORE_BASE + G3_SCORE_SPAN * cosine`: above the shape and
/// vocabulary heuristics of `find_existing_implementation`, never above a
/// normalized fingerprint match (0.9 and more).
pub const G3_SCORE_BASE: f64 = 0.8;
pub const G3_SCORE_SPAN: f64 = 0.1;

/// Outcome of the optional G3 vector stage.
pub(crate) struct G3Result<'a> {
    pub status: Value,
    pub hits: Vec<(crate::search::Entry<'a>, f64)>,
}

impl G3Result<'_> {
    pub(crate) fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            status: json!({"available": false, "reason": reason.into()}),
            hits: Vec::new(),
        }
    }
}

fn function_text<'a>(source: Option<&'a str>, span: &crate::index::Interval) -> Option<&'a str> {
    source?.get(span.0 as usize..span.1 as usize)
}

/// Unit vector of a text: its own vector, or the mean of its windows.
pub(crate) fn unit_vector(windows: &[Vec<f32>]) -> Option<Vec<f32>> {
    let first = windows.first()?;
    let mut sum = vec![0f64; first.len()];
    for window in windows {
        let norm = window
            .iter()
            .map(|x| f64::from(*x).powi(2))
            .sum::<f64>()
            .sqrt();
        if !(norm.is_finite() && norm > 1e-12) || window.len() != sum.len() {
            return None;
        }
        for (slot, x) in sum.iter_mut().zip(window) {
            *slot += f64::from(*x) / norm;
        }
    }
    let norm = sum.iter().map(|x| x * x).sum::<f64>().sqrt();
    (norm.is_finite() && norm > 1e-12).then(|| sum.iter().map(|x| (x / norm) as f32).collect())
}

pub(crate) fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// G3: rank indexed functions by the cosine of their encoder vectors against
/// the functions of the query. Only a strictly certified bundle
/// (`audit_passed == true`) whose pinned encoder provides the vectors (depth 2:
/// the on-device encoder, or a `SCI_EMBEDDINGS` store) enables it; otherwise
/// the deterministic result is returned unchanged. Vector proximity is never a
/// proof.
pub(crate) fn g3_candidates<'a>(
    query: &crate::index::FileRecord,
    corpus: &'a Corpus,
    scope: &'a crate::contract::Scope,
    k: usize,
    deadline: &crate::Deadline,
    session: &Session,
) -> G3Result<'a> {
    let runtime = session.runtime();
    let Some(bundle) = &runtime.bundle else {
        return G3Result::unavailable(runtime.status.reason.clone().unwrap_or_default());
    };
    if bundle.abi() != 2 || !bundle.certified() {
        return G3Result::unavailable("audit_passed is false");
    }
    let vectors = match route_vectors(runtime) {
        Ok(Some(vectors)) => vectors,
        Ok(None) => return G3Result::unavailable("depth 1 reads no encoder vector"),
        Err(e) => return G3Result::unavailable(e),
    };
    let queries: Vec<_> = query
        .functions
        .iter()
        .filter_map(|function| function_text(query.source.as_deref(), &function.span))
        .filter_map(|text| {
            // Most of the budget may go to an encoder that is still loading
            // (a cold load takes several seconds); the search that follows
            // reads stored vectors and needs a fraction of a second.
            unit_vector(&vectors.head_within(text, &|| deadline.remaining_fraction() > 0.2))
        })
        .collect();
    if queries.is_empty() {
        return G3Result::unavailable(
            vectors
                .failure()
                .unwrap_or_else(|| "no encoder vector for the query".into()),
        );
    }
    // The Python ML ABI only embeds conforming Python sources.
    let entries: Vec<_> = crate::search::entries(corpus, scope)
        .into_iter()
        .filter(|entry| entry.path.ends_with(".py"))
        .filter_map(|entry| {
            let text = function_text(
                corpus.files[entry.path].source.as_deref(),
                &entry.function.span,
            )?;
            Some((entry, text))
        })
        .take(sci_ml::MAX_VECTORS)
        .collect();
    let texts: Vec<&str> = entries.iter().map(|(_, text)| *text).collect();
    let encoded = vectors.prefetch(&texts, true, &|| deadline.remaining_fraction() > 0.25);
    let mut indexed = 0usize;
    let mut hits: Vec<(crate::search::Entry<'a>, f32)> = Vec::new();
    for (entry, text) in &entries {
        let Some(vector) = vectors.cached_head(text).and_then(|w| unit_vector(&w)) else {
            continue;
        };
        indexed += 1;
        let best = queries
            .iter()
            .map(|query| cosine(query, &vector))
            .fold(f32::MIN, f32::max);
        if best >= G3_MIN_COSINE {
            hits.push((*entry, best));
        }
    }
    hits.sort_by(|a, b| b.1.total_cmp(&a.1));
    hits.truncate(k);
    let hits: Vec<_> = hits
        .into_iter()
        .map(|(entry, cosine)| {
            let score = G3_SCORE_BASE + G3_SCORE_SPAN * f64::from(cosine.clamp(0., 1.));
            (entry, (score * 10_000.0).round() / 10_000.0)
        })
        .collect();
    let complete = indexed == entries.len();
    let mut status = json!({
            "available": true,
            "abi": abi_label(bundle),
            "model_name": bundle.model_name(),
            "manifest_digest": bundle.manifest_digest,
            "route": bundle.calibration.route_name,
            "metric": "cosine",
            "vectors": vectors.source(),
            "functions": entries.len(),
            "indexed_vectors": indexed,
            "encoded_now": encoded,
            "complete": complete,
            "hits": hits.len(),
            "depth": runtime.depth_json(),
    });
    if !complete {
        status["next"] = json!(
            "Only the indexed functions were searched. Run index_repository with depth 2 to encode the others; later calls answer from the cache."
        );
    }
    G3Result { status, hits }
}
