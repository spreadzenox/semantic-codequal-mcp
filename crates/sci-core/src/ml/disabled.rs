//! Deterministic build of the `ml` adapter (`sci-core` without `--features ml`).
//!
//! No `sci-ml`/`tract-onnx` code is linked. Every enrichment reports the ML
//! tier as unavailable with the same response shape as an ML build without a
//! configured `SCI_MODEL_DIR`, so deterministic results are byte-identical,
//! never blocked and never panic.

use crate::compare::Resolved;
use crate::index::Corpus;
use sci_ir::FunctionIr;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// ABI label of the historical bundle format.
pub const ML_ABI: &str = "abi-v1";

/// Reason reported when `SCI_MODEL_DIR` is set but ML support was not compiled.
pub const NOT_COMPILED: &str = "sci was built without the `ml` feature";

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
    MlStatus::unavailable(if dir.is_some() {
        NOT_COMPILED
    } else {
        NO_MODELS
    })
}

/// Build a response-ready status for tests and adapters without environment mutation.
pub fn status_for_model_dir(dir: &Path) -> MlStatus {
    status_for_dir(Some(dir))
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

/// What the model directory can serve: nothing in a deterministic build.
pub fn models_status(dir: Option<&Path>) -> Value {
    json!({
        "compiled": false,
        "model_dir": dir.map(|dir| dir.display().to_string()),
        "default_model_dir": default_model_dir().map(|dir| dir.display().to_string()),
        "levels": [],
        "note": NOT_COMPILED,
    })
}

/// Status of the ML tier for the current environment; never available here.
pub fn status_from_env() -> MlStatus {
    status_for_dir(model_dir_from_env().as_deref())
}

fn unavailable(out: &mut Value) {
    let status = status_from_env();
    out["data"]["ml_available"] = json!(false);
    out["data"]["ml"] = status.json();
    out["data"]["ml"]["abstained"] = json!(true);
}

/// Stand-in for the per-request model session: no model is ever loaded.
pub(crate) struct Session;

impl Session {
    pub(crate) fn new(_depth: Option<u8>, _cap: u8, _cache: Option<&Path>) -> Self {
        Self
    }

    /// Without models there is no encoder to wait for.
    pub(crate) fn deep(_depth: Option<u8>, _cap: u8) -> bool {
        false
    }
}

pub(crate) fn enrich_compare_chunks(
    out: &mut Value,
    _left: &Resolved<'_>,
    _right: &Resolved<'_>,
    _comparison: &sci_blast::ChunkComparison,
    _proof_unknown: bool,
    _session: &Session,
) {
    unavailable(out);
}

pub(crate) fn enrich_resource_cost(
    out: &mut Value,
    _function: &FunctionIr,
    _source: &str,
    _report: &sci_cost::ModuleCostReport,
    _session: &Session,
) {
    unavailable(out);
}

pub(crate) fn enrich_scan_repo(
    out: &mut Value,
    _corpus: &Corpus,
    _scope: &crate::contract::Scope,
    _limit: usize,
    _deadline: &crate::Deadline,
    _session: &Session,
) {
    unavailable(out);
}

/// Deterministic builds report no learned duplicate and leave `out` unchanged.
pub(crate) fn enrich_duplicates(
    _out: &mut Value,
    _corpus: &Corpus,
    _scope: &crate::contract::Scope,
    _limit: usize,
    _deadline: &crate::Deadline,
    _session: &Session,
) {
}

pub(crate) fn enrich_diff(
    _out: &mut Value,
    _corpus: &Corpus,
    _scope: &crate::contract::Scope,
    _touched: &dyn Fn(&crate::search::Entry<'_>) -> bool,
    _limit: usize,
    _deadline: &crate::Deadline,
    _session: &Session,
) {
}

/// Never produced by this build: it has no encoder to wait for.
pub(crate) const STILL_LOADING: &str = "the code encoder is still loading";

pub(crate) fn warm_up(_cap: u8) {}

pub(crate) fn warm_vectors(
    _out: &mut Value,
    _corpus: &Corpus,
    _scope: &crate::contract::Scope,
    _deadline: &crate::Deadline,
    _session: &Session,
) {
}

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

/// G3 is never available without the `ml` feature.
pub(crate) fn g3_candidates<'a>(
    _query: &crate::index::FileRecord,
    _corpus: &'a Corpus,
    _scope: &'a crate::contract::Scope,
    _k: usize,
    _deadline: &crate::Deadline,
    _session: &Session,
) -> G3Result<'a> {
    G3Result::unavailable(status_from_env().reason.unwrap_or_default())
}
