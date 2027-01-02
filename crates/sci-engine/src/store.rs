//! Records on disk. One append-only file, shared by every working tree of a
//! repository: a run that is cut short keeps every file it finished, and the
//! next one starts from there.
//!
//! - Whoever writes holds the lock, for the time of one write. Readers never
//!   wait and never change anything.
//! - Every frame carries its checksum: what is damaged is computed again.
//! - What cannot be written (full disk, read-only directory) stays in memory.
use crate::files::{Entry, Skipped};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

pub type Key = [u8; 16];

/// Parts of a record, read apart: a search needs no call graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Part {
    Functions = 1,
    Unit = 2,
    /// Tokens and statements, for exact copies.
    Copies = 3,
    /// What each function is about, in the order of its outline.
    Meanings = 4,
    /// What each function says, in the same order.
    Terms = 5,
    /// Constants, queries and conditions, for what is said in several files.
    Rules = 6,
    /// What another reader finds, in a store of its own: see [`crate::aside`].
    Aside = 7,
}

impl Part {
    pub const ALL: [Self; 6] =
        [Self::Functions, Self::Unit, Self::Copies, Self::Meanings, Self::Terms, Self::Rules];
}

/// The last byte is the version of the format. A number of its own follows:
/// a place in one file means nothing in the one that replaces it.
const MAGIC: &[u8; 8] = b"sciv4\0\0\x05";
const START: u64 = 16;
/// Length and checksum of the body, key, part, checksum of these four.
const HEADER: usize = 4 + 4 + 16 + 1 + 4;
/// Below this size nothing is worth cleaning.
const SMALL: u64 = 32 << 20;
/// Tries for the lock, five milliseconds apart.
const PATIENCE: usize = 1000;
/// Seconds after which a file half written belongs to nobody.
const LEFT_OVER: u64 = 600;

/// What was read of a path last time: unchanged on disk, unchanged here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    pub path: String,
    pub modified: u64,
    pub bytes: u64,
    pub key: Key,
    /// Known for its call targets, not offered for reuse: generated code, and
    /// files that name the modules of the project.
    pub calls_only: bool,
    /// Why it has no record at all.
    pub skipped: Option<Skipped>,
    /// See [`crate::broken::unsound`].
    pub broken: bool,
    /// What stopped the reading for want of fuel, empty when nothing did.
    pub limit: String,
}

impl Seen {
    pub fn still(&self, entry: &Entry) -> bool {
        self.modified == entry.modified && self.bytes == entry.bytes
    }

    pub fn parts(&self) -> &'static [Part] {
        match self {
            Self { skipped: Some(_), .. } => &[],
            Self { calls_only: true, .. } => &[Part::Unit],
            _ => &Part::ALL,
        }
    }
}

#[derive(Clone)]
enum Place {
    Disk(u64, u32),
    Memory(Arc<[u8]>),
}

#[derive(Default)]
struct Inner {
    file: Option<Arc<File>>,
    id: u64,
    at: HashMap<(Key, u8), Place>,
    /// Where the last frame known here ends.
    end: u64,
    unsaved: bool,
}

pub struct Store {
    dir: PathBuf,
    inner: Mutex<Inner>,
}

/// Where the parts of some files are, so that the frames need not be listed.
#[derive(Default, Serialize, Deserialize)]
pub struct Places {
    pub id: u64,
    pub end: u64,
    pub at: Vec<(Key, u8, u64, u32)>,
}

fn sum(parts: &[&[u8]]) -> [u8; 4] {
    let mut h = blake3::Hasher::new();
    for part in parts {
        h.update(part);
    }
    h.finalize().as_bytes()[..4].try_into().expect("4 of 32 bytes")
}

/// A number no other file has.
fn fresh() -> u64 {
    let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
    let seed = format!("{now} {} {:?}", std::process::id(), std::thread::current().id());
    u64::from_le_bytes(blake3::hash(seed.as_bytes()).as_bytes()[..8].try_into().expect("8 bytes"))
}

/// Append to `at` the frames of `file` from `from` on; where the last whole one ends.
fn scan(file: &File, from: u64, at: &mut HashMap<(Key, u8), Place>) -> u64 {
    let size = file.metadata().map_or(0, |m| m.len());
    let mut pos = from;
    let mut head = [0; HEADER];
    while pos + HEADER as u64 <= size && file.read_exact_at(&mut head, pos).is_ok() {
        let (said, check) = head.split_at(HEADER - 4);
        let len = u32::from_le_bytes(said[..4].try_into().expect("4 bytes"));
        let start = pos + HEADER as u64;
        if sum(&[said]) != check || start + u64::from(len) > size {
            break;
        }
        at.insert((said[8..24].try_into().expect("16 bytes"), said[24]), Place::Disk(start, len));
        pos = start + u64::from(len);
    }
    pos
}

/// The number of a file of records, if it is one.
fn id_of(file: &File) -> Option<u64> {
    let mut start = [0; START as usize];
    file.read_exact_at(&mut start, 0).ok()?;
    let (magic, id) = start.split_at(MAGIC.len());
    (magic == MAGIC).then(|| u64::from_le_bytes(id.try_into().expect("8 bytes")))
}

impl Store {
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Never fails: what can be read is used, the rest is computed again.
    pub fn open(dir: &Path, known: Option<&Places>) -> Self {
        let mut inner = Inner::default();
        inner.unsaved = std::fs::create_dir_all(dir).is_err();
        if let Ok(file) = File::open(dir.join("records.bin")) {
            if let Some(id) = id_of(&file) {
                let size = file.metadata().map_or(0, |m| m.len());
                let known = known.filter(|k| k.id == id && k.end <= size);
                let places = known.map_or(&[][..], |k| &k.at);
                inner.at = places.iter().map(|(k, p, at, len)| ((*k, *p), Place::Disk(*at, *len))).collect();
                inner.end = scan(&file, known.map_or(START, |k| k.end), &mut inner.at);
                inner.id = id;
                inner.file = Some(Arc::new(file));
            }
        }
        Self { dir: dir.to_owned(), inner: Mutex::new(inner) }
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn has(&self, key: &Key, parts: &[Part]) -> bool {
        let inner = self.inner();
        parts.iter().all(|part| inner.at.contains_key(&(*key, *part as u8)))
    }

    /// Something could not be written: it will be computed again next time.
    pub fn unsaved(&self) -> bool {
        self.inner().unsaved
    }

    /// Know of what another process added since.
    pub fn follow(&self) {
        let mut inner = self.inner();
        let Some((file, id)) = File::open(self.dir.join("records.bin")).ok().and_then(|f| id_of(&f).map(|id| (f, id))) else { return };
        if inner.id != id || inner.file.is_none() {
            inner.at.retain(|_, place| matches!(place, Place::Memory(_)));
            (inner.id, inner.end) = (id, START);
        }
        inner.end = scan(&file, inner.end, &mut inner.at);
        inner.file = Some(Arc::new(file));
    }

    /// `None` when it is not there, or not as it was written.
    pub fn get<T: DeserializeOwned>(&self, key: &Key, part: Part) -> Option<T> {
        let (file, place) = {
            let inner = self.inner();
            (inner.file.clone(), inner.at.get(&(*key, part as u8))?.clone())
        };
        let read = || {
            let body = match &place {
                Place::Memory(body) => body.to_vec(),
                Place::Disk(at, len) => {
                    let mut frame = vec![0; HEADER + *len as usize];
                    file?.read_exact_at(&mut frame, at.checked_sub(HEADER as u64)?).ok()?;
                    let body = frame.split_off(HEADER);
                    let whole = frame[8..24] == *key && frame[24] == part as u8;
                    (whole && frame[4..8] == sum(&[&body])).then_some(body)?
                }
            };
            let size = u32::from_le_bytes(body.get(..4)?.try_into().ok()?) as usize;
            let bytes = zstd::bulk::decompress(&body[4..], size).ok()?;
            postcard::from_bytes(&bytes).ok()
        };
        let out = read();
        if out.is_none() {
            self.inner().at.remove(&(*key, part as u8));
        }
        out
    }

    /// Compressed form of one part, made outside the lock.
    pub fn pack<T: Serialize>(key: &Key, part: Part, value: &T) -> Vec<u8> {
        let bytes = postcard::to_stdvec(value).expect("plain data");
        let packed = zstd::bulk::compress(&bytes, 1).expect("in memory");
        let size = (bytes.len() as u32).to_le_bytes();
        let mut out = Vec::with_capacity(HEADER + 4 + packed.len());
        out.extend((packed.len() as u32 + 4).to_le_bytes());
        out.extend(sum(&[&size, &packed]));
        out.extend(key);
        out.push(part as u8);
        out.extend(sum(&[&out]));
        out.extend(size);
        out.extend(packed);
        out
    }

    /// Keep packed parts: on disk when it returns, else in memory.
    pub fn append(&self, frames: &[u8]) {
        let mut inner = self.inner();
        if self.write(&mut inner, frames).is_ok() {
            return;
        }
        inner.unsaved = true;
        let mut rest = frames;
        while rest.len() >= HEADER {
            let len = u32::from_le_bytes(rest[..4].try_into().expect("4 bytes")) as usize;
            let key = (rest[8..24].try_into().expect("16 bytes"), rest[24]);
            inner.at.insert(key, Place::Memory(rest[HEADER..HEADER + len].into()));
            rest = &rest[HEADER + len..];
        }
    }

    /// Held until dropped; released by the system if this process dies.
    fn lock(&self) -> io::Result<File> {
        let lock = OpenOptions::new().create(true).truncate(false).write(true).open(self.dir.join("lock"))?;
        // A write takes milliseconds; a stopped process must not stop the others.
        for _ in 0..PATIENCE {
            match lock.try_lock() {
                Ok(()) => return Ok(lock),
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(5)),
                Err(TryLockError::Error(e)) => return Err(e),
            }
        }
        Err(io::ErrorKind::TimedOut.into())
    }

    /// The file as it is now, with what others added; to be called under the lock.
    fn catch_up(&self, inner: &mut Inner) -> io::Result<File> {
        let path = self.dir.join("records.bin");
        let open = || OpenOptions::new().read(true).append(true).open(&path);
        let (file, id) = match open().ok().and_then(|f| id_of(&f).map(|id| (f, id))) {
            Some(found) => found,
            None => {
                let id = fresh();
                replace(&path, |f| f.write_all(&[&MAGIC[..], &id.to_le_bytes()].concat()))?;
                (open()?, id)
            }
        };
        if inner.id != id || inner.file.is_none() {
            inner.at.retain(|_, place| matches!(place, Place::Memory(_)));
            (inner.id, inner.end) = (id, START);
        }
        inner.end = scan(&file, inner.end, &mut inner.at);
        inner.file = Some(Arc::new(file.try_clone()?));
        if file.metadata()?.len() > inner.end {
            // The write that a dead process left half done.
            file.set_len(inner.end)?;
        }
        Ok(file)
    }

    fn write(&self, inner: &mut Inner, frames: &[u8]) -> io::Result<()> {
        let _lock = self.lock()?;
        let mut file = self.catch_up(inner)?;
        if let Err(e) = file.write_all(frames) {
            let _ = file.set_len(inner.end);
            return Err(e);
        }
        inner.end = scan(&file, inner.end, &mut inner.at);
        Ok(())
    }

    /// Drop what no working tree uses any more, once it is most of the store.
    /// `live`: what this one uses; `others`: what the rest do.
    pub fn compact(&self, live: &[Seen], others: impl Fn() -> Vec<Seen>) -> io::Result<bool> {
        let mut inner = self.inner();
        if inner.end < SMALL {
            return Ok(false);
        }
        let size = |inner: &Inner, live: &HashSet<Key>| -> u64 {
            let frames = inner.at.iter().filter(|((k, _), _)| live.contains(k));
            frames.map(|(_, p)| if let Place::Disk(_, len) = p { u64::from(*len) + HEADER as u64 } else { 0 }).sum()
        };
        let mut keys: HashSet<Key> = live.iter().map(|s| s.key).collect();
        if size(&inner, &keys) * 2 > inner.end {
            return Ok(false);
        }
        let _lock = self.lock()?;
        let file = self.catch_up(&mut inner)?;
        keys.extend(others().iter().map(|s| s.key));
        if size(&inner, &keys) * 2 > inner.end {
            return Ok(false);
        }
        let mut spans: Vec<(u64, u32)> = Vec::new();
        for ((key, _), place) in &inner.at {
            if let (true, Place::Disk(at, len)) = (keys.contains(key), place) {
                spans.push((*at - HEADER as u64, len + HEADER as u32));
            }
        }
        spans.sort_unstable();
        let path = self.dir.join("records.bin");
        replace(&path, |to| {
            let mut to = io::BufWriter::with_capacity(1 << 20, to);
            to.write_all(&[&MAGIC[..], &fresh().to_le_bytes()].concat())?;
            let mut frame = Vec::new();
            for (at, len) in &spans {
                frame.resize(*len as usize, 0);
                file.read_exact_at(&mut frame, *at)?;
                to.write_all(&frame)?;
            }
            to.flush()
        })?;
        self.catch_up(&mut inner)?;
        Ok(true)
    }

    pub fn bytes(&self) -> usize {
        self.inner().end as usize
    }

    /// Where the parts of these files are; `None` when some are not on disk.
    pub fn places<'a>(&self, files: impl Iterator<Item = &'a Seen>) -> Option<Places> {
        let inner = self.inner();
        let mut at = Vec::new();
        for seen in files {
            for part in seen.parts() {
                match inner.at.get(&(seen.key, *part as u8))? {
                    Place::Disk(from, len) => at.push((seen.key, *part as u8, *from, *len)),
                    Place::Memory(_) => return None,
                }
            }
        }
        Some(Places { id: inner.id, end: inner.end, at })
    }

    /// The number of the file in use.
    pub fn id(&self) -> u64 {
        self.inner().id
    }
}

/// Write a file whole or not at all.
fn replace(path: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    // What killed processes were writing.
    for entry in path.parent().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten() {
        let old = || entry.metadata().ok()?.modified().ok()?.elapsed().ok();
        if entry.path().extension().is_some_and(|e| e == "tmp") && old().is_some_and(|t| t.as_secs() > LEFT_OVER) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let tmp = path.with_extension(format!("{:x}.tmp", fresh()));
    let done = File::create(&tmp).and_then(|mut f| write(&mut f)).and_then(|()| std::fs::rename(&tmp, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// Write `value` with its checksum, whole or not at all.
pub fn save(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace(path, |f| {
        f.write_all(bytes)?;
        f.write_all(blake3::hash(bytes).as_bytes())
    })
}

/// What [`save`] wrote; `None` when it is not there or was damaged.
pub fn load(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = std::fs::read(path).ok()?;
    let said = bytes.split_off(bytes.len().checked_sub(32)?);
    (blake3::hash(&bytes).as_bytes()[..] == said).then_some(bytes)
}

pub fn key(path: &str, content: &[u8]) -> Key {
    let mut h = blake3::Hasher::new();
    h.update(&crate::record::VERSION.to_le_bytes());
    h.update(path.as_bytes());
    h.update(&[0]);
    h.update(content);
    h.finalize().as_bytes()[..16].try_into().expect("16 bytes")
}
