//! What another reader of the project finds in one file, kept beside the index: the next run reads again only
//! what changed.
use crate::store::{Key, Part, Store};
use crate::{parallel, Seen};
use serde::{de::DeserializeOwned, Serialize};
use std::path::Path;
use std::sync::Mutex;

/// Files read between two writes.
const BATCH: usize = 2000;

pub struct Aside {
    store: Store,
    /// Who reads: another build of the program may find something else.
    reader: Vec<u8>,
    /// What was asked for: the rest may go.
    live: Mutex<Vec<Seen>>,
}

impl Drop for Aside {
    fn drop(&mut self) {
        let live = std::mem::take(&mut *self.live.lock().unwrap_or_else(|e| e.into_inner()));
        let _ = self.store.compact(&live, Vec::new);
    }
}

impl Aside {
    /// `cache`: that of the engine, see [`crate::Engine::cache`]. Never fails: what cannot be kept is found again.
    pub fn open(cache: &Path, name: &str) -> Self {
        let program = std::env::current_exe().and_then(std::fs::metadata).ok();
        let written = program.as_ref().and_then(|m| m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
        let reader = format!("{name} {} {} {written}", env!("CARGO_PKG_VERSION"), program.map_or(0, |m| m.len()));
        Self { store: Store::open(&cache.join(name), None), reader: reader.into_bytes(), live: Mutex::default() }
    }

    fn key(&self, path: &str, text: &str) -> Key {
        let mut hash = blake3::Hasher::new();
        for part in [&self.reader[..], path.as_bytes(), text.as_bytes()] {
            hash.update(&(part.len() as u64).to_le_bytes());
            hash.update(part);
        }
        hash.finalize().as_bytes()[..16].try_into().expect("16 of 32 bytes")
    }

    /// What `read` finds in each file, by its path and its text.
    pub fn each<T: Serialize + DeserializeOwned + Send>(&self, files: &[(&str, &str)], read: impl Fn(&str, &str) -> T + Sync) -> Vec<T> {
        let mut out = Vec::with_capacity(files.len());
        let mut live = self.live.lock().unwrap_or_else(|e| e.into_inner());
        for batch in files.chunks(BATCH) {
            let found = parallel(batch, |(path, text)| {
                let key = self.key(path, text);
                match self.store.get(&key, Part::Aside) {
                    Some(known) => (known, Vec::new(), key),
                    None => {
                        let found = read(path, text);
                        let frame = Store::pack(&key, Part::Aside, &found);
                        (found, frame, key)
                    }
                }
            });
            let frames: Vec<u8> = found.iter().flat_map(|f| &f.1).copied().collect();
            if !frames.is_empty() {
                self.store.append(&frames);
            }
            for (found, _, key) in found {
                out.push(found);
                live.push(Seen { key, ..Seen::default() });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn a_file_is_read_again_when_it_changed() {
        let dir = tempfile::tempdir().unwrap();
        let count = AtomicUsize::new(0);
        let ask = |files: &[(&str, &str)]| {
            Aside::open(dir.path(), "sizes").each(files, |path, text| {
                count.fetch_add(1, Ordering::Relaxed);
                format!("{path} {}", text.len())
            })
        };
        assert_eq!(ask(&[("a", "one"), ("b", "two!")]), ["a 3", "b 4"]);
        assert_eq!(ask(&[("a", "one"), ("b", "three")]), ["a 3", "b 5"]);
        assert_eq!(count.load(Ordering::Relaxed), 3);
        assert_eq!(ask(&[("b", "three"), ("c", "one")]), ["b 5", "c 3"]);
        assert_eq!(count.load(Ordering::Relaxed), 4);
    }
}
