//! Analysis depth: which learned models a request may use.
//!
//! | depth | adds                                              | needs                         |
//! |-------|---------------------------------------------------|-------------------------------|
//! | 0     | nothing: deterministic analysis only              | -                             |
//! | 1     | structural duplicate cascade, cost classes, graph | `structural/` bundle          |
//! |       | hotspot head (milliseconds per function)          |                               |
//! | 2     | depth 1 over code-encoder vectors, vector search  | `full/` bundle and `encoder/` |
//!
//! `SCI_MODEL_DIR` is either that layout or one bundle (`manifest.json` at its
//! root): a bundle that pins an encoder serves depth 2, any other depth 1. The
//! `depth` argument wins over `SCI_DEPTH`, which wins over the default (1 when
//! the directory can serve it, otherwise what the directory serves). A request
//! the directory cannot serve falls back to the nearest lower depth and says
//! why: a deterministic answer is never withheld.

use super::{abi_label, MlStatus};
use sci_ml::ModelBundle;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const MAX_DEPTH: u8 = 2;
pub const DEPTH_ENV: &str = "SCI_DEPTH";
pub const STRUCTURAL_DIR: &str = "structural";
pub const FULL_DIR: &str = "full";
pub const ENCODER_DIR: &str = "encoder";

/// Source of code-encoder vectors for the depth 2 route.
pub enum Vectors {
    /// Precomputed `sci-embeddings/1` store (`SCI_EMBEDDINGS`).
    Store(sci_ml::EmbeddingStore),
    /// On-device encoder with its persistent cache.
    Device(Box<super::device::Device>),
}

impl Vectors {
    /// Vector of exactly this text when it fits the encoder whole.
    pub fn get(&self, text: &str) -> Option<Vec<f32>> {
        match self {
            Self::Store(store) => store.get(text).map(<[f32]>::to_vec),
            Self::Device(device) => device.get(text),
        }
    }

    /// One vector for a text that fits whole, its 128-token windows otherwise.
    pub fn windows(&self, text: &str) -> Vec<Vec<f32>> {
        match self {
            Self::Store(store) => store
                .windows(text)
                .into_iter()
                .map(<[f32]>::to_vec)
                .collect(),
            Self::Device(device) => device.windows(text),
        }
    }

    /// The windows of a text when they are already known: never encodes.
    pub fn cached(&self, text: &str) -> Option<Vec<Vec<f32>>> {
        match self {
            Self::Store(_) => Some(self.windows(text)).filter(|windows| !windows.is_empty()),
            Self::Device(device) => device.cached(text),
        }
    }

    /// The vector that ranks a text in a search: its head view on the device,
    /// its stored vectors in a precomputed store. Encodes when missing.
    pub fn head(&self, text: &str) -> Vec<Vec<f32>> {
        match self {
            Self::Store(_) => self.windows(text),
            Self::Device(device) => device.head(text),
        }
    }

    /// [`Self::head`] within a time budget: empty when the on-device encoder
    /// is not loaded before `keep_going` turns false.
    pub fn head_within(&self, text: &str, keep_going: &(dyn Fn() -> bool + Sync)) -> Vec<Vec<f32>> {
        match self {
            Self::Store(_) => self.windows(text),
            Self::Device(device) => device.head_within(text, keep_going),
        }
    }

    /// Why the on-device encoder did not serve this request, if it did not.
    pub fn failure(&self) -> Option<String> {
        match self {
            Self::Store(_) => None,
            Self::Device(device) => device.failure(),
        }
    }

    /// [`Self::head`] when it is already known: never encodes.
    pub fn cached_head(&self, text: &str) -> Option<Vec<Vec<f32>>> {
        match self {
            Self::Store(_) => self.cached(text),
            Self::Device(device) => device.cached_head(text),
        }
    }

    /// Encode the missing texts in one batch (a no-op for a precomputed store):
    /// their head views with `head`, their exact vectors otherwise. Returns how
    /// many texts were encoded.
    pub fn prefetch(
        &self,
        texts: &[&str],
        head: bool,
        keep_going: &(dyn Fn() -> bool + Sync),
    ) -> usize {
        match self {
            Self::Store(_) => 0,
            Self::Device(device) => device.prefetch(texts, head, keep_going),
        }
    }

    pub fn source(&self) -> &'static str {
        match self {
            Self::Store(_) => "store",
            Self::Device(_) => "device",
        }
    }
}

/// The models resolved for one request.
pub struct Runtime {
    pub requested: u8,
    pub depth: u8,
    /// Why `depth` is lower than `requested`.
    pub note: Option<String>,
    pub status: MlStatus,
    pub bundle: Option<ModelBundle>,
    pub vectors: Option<Vectors>,
    /// At depth 2, where the depth-1 bundle is, and the bundle once a tool
    /// asked for it: a deeper level also gives what the level below knows.
    shallow_dir: Option<PathBuf>,
    shallow: std::sync::OnceLock<Option<ModelBundle>>,
}

struct Layout {
    structural: Option<PathBuf>,
    full: Option<PathBuf>,
    encoder: Option<PathBuf>,
    /// One bundle at the root of the directory.
    single: bool,
}

fn bundle_at(dir: &Path) -> bool {
    dir.join("manifest.json").is_file()
}

fn pins_encoder(dir: &Path) -> bool {
    std::fs::read(dir.join("calibration.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .is_some_and(|value| value["encoder_sha256"].is_string())
}

impl Layout {
    fn probe(dir: &Path) -> Self {
        if bundle_at(dir) {
            let full = pins_encoder(dir);
            return Self {
                structural: (!full).then(|| dir.to_owned()),
                full: full.then(|| dir.to_owned()),
                encoder: None,
                single: true,
            };
        }
        let sub = |name: &str| Some(dir.join(name)).filter(|path| bundle_at(path));
        Self {
            structural: sub(STRUCTURAL_DIR),
            full: sub(FULL_DIR),
            encoder: Some(dir.join(ENCODER_DIR)).filter(|path| path.join("encoder.json").is_file()),
            single: false,
        }
    }

    fn best(&self) -> u8 {
        if self.full.is_some() {
            2
        } else {
            u8::from(self.structural.is_some())
        }
    }

    fn default_depth(&self) -> u8 {
        if self.single || self.structural.is_none() {
            self.best()
        } else {
            1
        }
    }
}

pub(crate) fn env_depth() -> Option<u8> {
    std::env::var(DEPTH_ENV)
        .ok()?
        .trim()
        .parse::<u8>()
        .ok()
        .map(|depth| depth.min(MAX_DEPTH))
}

fn load(dir: &Path) -> Result<(MlStatus, ModelBundle), String> {
    match ModelBundle::load(dir) {
        Ok(bundle) if bundle.model_name() == "synthetic-tests-only" => {
            Err("synthetic fixture is test-only".into())
        }
        Ok(bundle) => Ok((
            MlStatus {
                ml_available: true,
                reason: None,
                model_name: Some(bundle.model_name().to_owned()),
                manifest_digest: Some(bundle.manifest_digest.clone()),
                route: Some(bundle.calibration.route_name.clone()),
                abi: abi_label(&bundle),
            },
            bundle,
        )),
        Err(error) => Err(error.to_string()),
    }
}

fn vectors_for(
    bundle: &ModelBundle,
    encoder: Option<&Path>,
    cache: Option<&Path>,
) -> Result<Vectors, String> {
    let pinned = &bundle.calibration.encoder_sha256;
    if let Some(path) = std::env::var_os("SCI_EMBEDDINGS").filter(|p| !p.is_empty()) {
        let store = sci_ml::EmbeddingStore::load(Path::new(&path))
            .map_err(|e| format!("SCI_EMBEDDINGS: {e}"))?;
        if &store.encoder_sha256 != pinned {
            return Err("SCI_EMBEDDINGS was produced by another encoder".into());
        }
        return Ok(Vectors::Store(store));
    }
    let Some(encoder) = encoder else {
        return Err("SCI_EMBEDDINGS is not set".into());
    };
    super::device::Device::open(encoder, pinned, cache)
        .map(|device| Vectors::Device(Box::new(device)))
}

impl Runtime {
    /// Resolve the models of a request in the model directory `dir`. `cap` is
    /// the deepest level the repository policy allows; `cache` is where
    /// on-device vectors persist.
    pub fn resolve_in(
        dir: Option<&Path>,
        depth: Option<u8>,
        cap: u8,
        cache: Option<&Path>,
    ) -> Self {
        let none = |requested, note: String| Self {
            requested,
            depth: 0,
            status: MlStatus::unavailable(note.clone()),
            note: (requested > 0).then_some(note),
            bundle: None,
            vectors: None,
            shallow_dir: None,
            shallow: std::sync::OnceLock::new(),
        };
        let Some(dir) = dir else {
            let requested = depth.or_else(env_depth).unwrap_or(0).min(MAX_DEPTH);
            return none(requested, super::NO_MODELS.into());
        };
        let layout = Layout::probe(dir);
        let asked = depth
            .or_else(env_depth)
            .unwrap_or_else(|| layout.default_depth())
            .min(MAX_DEPTH);
        let requested = asked.min(cap);
        if requested == 0 {
            return none(
                0,
                if asked > 0 {
                    "the repository policy sets max_depth = 0".into()
                } else {
                    "depth 0: deterministic analysis only".into()
                },
            );
        }
        if layout.best() == 0 {
            // Reports the loader's own diagnosis of a directory that is not a bundle.
            let reason = load(dir).err().unwrap_or_default();
            return none(requested, reason);
        }
        let mut notes = Vec::new();
        if requested == 2 {
            match &layout.full {
                None => notes.push("depth 2 needs the `full` bundle".to_owned()),
                Some(path) => match load(path) {
                    Err(reason) => notes.push(format!("depth 2: {reason}")),
                    Ok((status, bundle)) => {
                        match vectors_for(&bundle, layout.encoder.as_deref(), cache) {
                            Ok(vectors) => {
                                return Self {
                                    requested,
                                    depth: 2,
                                    note: None,
                                    status,
                                    bundle: Some(bundle),
                                    vectors: Some(vectors),
                                    shallow_dir: layout.structural.clone(),
                                    shallow: std::sync::OnceLock::new(),
                                }
                            }
                            // One bundle: keep it loaded, its tools report the reason.
                            Err(reason) if layout.single => {
                                return Self {
                                    requested,
                                    depth: 2,
                                    note: Some(reason),
                                    status,
                                    bundle: Some(bundle),
                                    vectors: None,
                                    shallow_dir: None,
                                    shallow: std::sync::OnceLock::new(),
                                }
                            }
                            Err(reason) => notes.push(format!("depth 2: {reason}")),
                        }
                    }
                },
            }
        }
        match &layout.structural {
            None => notes.push("depth 1 needs the `structural` bundle".to_owned()),
            Some(path) => match load(path) {
                Err(reason) => notes.push(format!("depth 1: {reason}")),
                Ok((status, bundle)) => {
                    return Self {
                        requested,
                        depth: 1,
                        note: (!notes.is_empty()).then(|| notes.join("; ")),
                        status,
                        bundle: Some(bundle),
                        vectors: None,
                        shallow_dir: None,
                        shallow: std::sync::OnceLock::new(),
                    }
                }
            },
        }
        none(requested, notes.join("; "))
    }

    /// At depth 2, the audited depth-1 bundle, loaded at the first call. None
    /// at the other depths, when it is not installed or when it does not load.
    pub fn shallow(&self) -> Option<&ModelBundle> {
        self.shallow
            .get_or_init(|| {
                let (_, bundle) = load(self.shallow_dir.as_deref()?).ok()?;
                Some(bundle)
            })
            .as_ref()
    }

    /// `data.ml.depth`: what was asked, what ran, and why they differ.
    pub fn depth_json(&self) -> Value {
        let mut value = json!({"requested": self.requested, "effective": self.depth});
        if let Some(note) = &self.note {
            if self.depth < self.requested {
                value["note"] = json!(note);
            }
        }
        if let Some(vectors) = &self.vectors {
            value["vectors"] = json!(vectors.source());
        }
        value
    }

    /// The status block every enrichment starts from.
    pub fn status_json(&self) -> Value {
        let mut value = self.status.json();
        value["depth"] = self.depth_json();
        value
    }
}
