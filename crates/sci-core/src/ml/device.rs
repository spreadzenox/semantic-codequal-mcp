//! On-device vectors of the depth 2 route: the pinned encoder and its cache.
//!
//! The encoder is loaded by a background thread, at the first text that is
//! not in the cache or when a server starts ([`Device::preload`]), and then
//! kept for the life of the process (the MCP server pays the load once). A
//! request waits for it as long as its time budget allows; past that it
//! answers without the encoder and says so ([`STILL_LOADING`]). The cache is
//! one file per encoder in the repository's `sci-v1` directory, so an indexed
//! repository answers from disk.
//!
//! A text has two views. Its exact vectors follow the campaign rule and feed
//! the learned heads. Its head view is the vector of its first
//! [`sci_ml::head_tokens`] tokens and ranks it in a search; for a short text
//! the two are one vector, and the cache then stores the head as an empty
//! record that points at the exact one.

use sci_ml::vectors::{head_digest, text_digest, VectorCache};
use sci_ml::{Encoder, EncoderMeta};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

/// Why a request answered without the encoder while it was being loaded.
pub const STILL_LOADING: &str =
    "the code encoder is still loading: this answer was computed without it, ask again in a few seconds";

enum Slot {
    Loading,
    Ready(Arc<Encoder>),
}

/// The encoders of this process, by directory and model digest.
type Loaded = Vec<(PathBuf, String, Slot)>;

fn loaded() -> &'static (Mutex<Loaded>, Condvar) {
    static LOADED: OnceLock<(Mutex<Loaded>, Condvar)> = OnceLock::new();
    LOADED.get_or_init(|| (Mutex::new(Vec::new()), Condvar::new()))
}

/// What a waiter learns when a load ends without an encoder.
fn failures() -> &'static Mutex<Vec<(PathBuf, String)>> {
    static FAILED: OnceLock<Mutex<Vec<(PathBuf, String)>>> = OnceLock::new();
    FAILED.get_or_init(|| Mutex::new(Vec::new()))
}

/// Load the encoder of `dir` on its own thread unless it is loaded or loading.
fn start_loading(dir: &Path, sha: &str) {
    let (lock, ready) = loaded();
    {
        let mut slots = lock.lock().unwrap();
        if slots
            .iter()
            .any(|(at, digest, _)| at == dir && digest == sha)
        {
            return;
        }
        // One encoder per directory: a replaced model takes the place of the old one.
        slots.retain(|(at, _, _)| at != dir);
        slots.push((dir.to_owned(), sha.to_owned(), Slot::Loading));
    }
    failures().lock().unwrap().retain(|(at, _)| at != dir);
    let (dir, sha) = (dir.to_owned(), sha.to_owned());
    std::thread::spawn(move || {
        let outcome = Encoder::load(&dir);
        let mut slots = lock.lock().unwrap();
        let mine = slots
            .iter()
            .position(|(at, digest, _)| at == &dir && digest == &sha);
        match (outcome, mine) {
            (Ok(encoder), Some(index)) => slots[index].2 = Slot::Ready(Arc::new(encoder)),
            // A failed load leaves no slot: the next request tries again.
            (Err(error), Some(index)) => {
                slots.remove(index);
                failures().lock().unwrap().push((dir, error.to_string()));
            }
            (_, None) => {}
        }
        ready.notify_all();
    });
}

pub struct Device {
    dir: PathBuf,
    meta: EncoderMeta,
    cache: Mutex<VectorCache>,
    /// First load or encoding failure of this request.
    failure: Mutex<Option<String>>,
}

impl Device {
    /// `dir` must hold the encoder `pinned` (the SHA-256 a bundle pins).
    pub fn open(dir: &Path, pinned: &str, cache: Option<&Path>) -> Result<Self, String> {
        let meta = Encoder::meta_at(dir).map_err(|error| error.to_string())?;
        if meta.encoder_sha256 != pinned {
            return Err("the encoder directory holds another encoder than the bundle pins".into());
        }
        let cache = cache
            .and_then(|dir| VectorCache::open(dir, &meta.encoder_sha256).ok())
            .unwrap_or_else(VectorCache::in_memory);
        Ok(Self {
            dir: dir.to_owned(),
            meta,
            cache: Mutex::new(cache),
            failure: Mutex::new(None),
        })
    }

    /// Start loading the encoder without waiting for it. A server calls this
    /// when it starts, so that its first request finds the encoder ready.
    pub fn preload(&self) {
        start_loading(&self.dir, &self.meta.model_sha256);
    }

    /// The encoder, loaded if need be. Waits for a load in progress while
    /// `wait` allows it; a request that cannot wait longer records
    /// [`STILL_LOADING`] and goes on without the encoder.
    fn encoder(&self, wait: &dyn Fn() -> bool) -> Option<Arc<Encoder>> {
        if self.failure.lock().unwrap().is_some() {
            return None;
        }
        start_loading(&self.dir, &self.meta.model_sha256);
        let (lock, ready) = loaded();
        let mut slots = lock.lock().unwrap();
        loop {
            let slot = slots
                .iter()
                .find(|(dir, sha, _)| dir == &self.dir && sha == &self.meta.model_sha256)
                .map(|(_, _, slot)| slot);
            let reason = match slot {
                Some(Slot::Ready(encoder)) => return Some(encoder.clone()),
                Some(Slot::Loading) if wait() => {
                    slots = ready
                        .wait_timeout(slots, Duration::from_millis(25))
                        .unwrap()
                        .0;
                    continue;
                }
                Some(Slot::Loading) => STILL_LOADING.to_owned(),
                None => failures()
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|(dir, _)| dir == &self.dir)
                    .map_or_else(
                        || "the code encoder did not load".to_owned(),
                        |(_, reason)| reason.clone(),
                    ),
            };
            *self.failure.lock().unwrap() = Some(reason);
            return None;
        }
    }

    /// Why the encoder could not serve this request, if it could not.
    pub fn failure(&self) -> Option<String> {
        self.failure.lock().unwrap().clone()
    }

    /// Vectors known to the cache.
    pub fn len(&self) -> usize {
        self.cache.lock().unwrap().len()
    }

    /// Exact vectors of a text when they are known: never encodes.
    pub fn cached(&self, text: &str) -> Option<Vec<Vec<f32>>> {
        self.cache.lock().unwrap().get(&text_digest(text))
    }

    /// Head view of a text when it is known: never encodes.
    pub fn cached_head(&self, text: &str) -> Option<Vec<Vec<f32>>> {
        let cache = self.cache.lock().unwrap();
        match cache.get(&head_digest(text))? {
            head if head.is_empty() => cache.get(&text_digest(text)),
            head => Some(head),
        }
    }

    pub fn windows(&self, text: &str) -> Vec<Vec<f32>> {
        if let Some(windows) = self.cached(text) {
            return windows;
        }
        self.prefetch(&[text], false, &|| true);
        self.cached(text).unwrap_or_default()
    }

    pub fn head(&self, text: &str) -> Vec<Vec<f32>> {
        self.head_within(text, &|| true)
    }

    /// [`Self::head`] for a caller with a time budget: empty when the encoder
    /// is not ready before `keep_going` turns false.
    pub fn head_within(&self, text: &str, keep_going: &(dyn Fn() -> bool + Sync)) -> Vec<Vec<f32>> {
        if let Some(windows) = self.cached_head(text) {
            return windows;
        }
        self.prefetch(&[text], true, keep_going);
        self.cached_head(text).unwrap_or_default()
    }

    pub fn get(&self, text: &str) -> Option<Vec<f32>> {
        let mut windows = self.windows(text);
        (windows.len() == 1).then(|| windows.remove(0))
    }

    /// Encode the texts whose view (the head view with `head`, the exact
    /// vectors otherwise) is not cached yet. Returns how many were encoded.
    pub fn prefetch(
        &self,
        texts: &[&str],
        head: bool,
        keep_going: &(dyn Fn() -> bool + Sync),
    ) -> usize {
        let key = |text: &str| {
            if head {
                head_digest(text)
            } else {
                text_digest(text)
            }
        };
        let missing: Vec<&str> = {
            let cache = self.cache.lock().unwrap();
            let mut seen = BTreeSet::new();
            texts
                .iter()
                .copied()
                .filter(|text| {
                    let digest = key(text);
                    !cache.contains(&digest) && seen.insert(digest)
                })
                .collect()
        };
        if missing.is_empty() {
            return 0;
        }
        let Some(encoder) = self.encoder(keep_going) else {
            return 0;
        };
        let mut encoded = 0;
        // Bounded batches: a long run persists what it has done as it goes.
        for batch in missing.chunks(256) {
            if !keep_going() {
                break;
            }
            let results = encoder.encode(batch, head, keep_going);
            let mut cache = self.cache.lock().unwrap();
            for (text, result) in batch.iter().zip(results) {
                let Some(result) = result else {
                    continue;
                };
                // A short text has one vector for both views.
                let stored = if result.short {
                    cache
                        .insert(text_digest(text), &result.windows)
                        .and_then(|()| cache.insert(head_digest(text), &[]))
                } else {
                    cache.insert(key(text), &result.windows)
                };
                encoded += usize::from(stored.is_ok());
            }
            let _ = cache.flush();
        }
        encoded
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        if let Ok(mut cache) = self.cache.lock() {
            let _ = cache.flush();
        }
    }
}
