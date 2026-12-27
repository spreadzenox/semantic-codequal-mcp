//! Records on disk, keyed by content. One file, only ever appended to: what
//! was finished before an interruption is there at the next start.
use crate::record::{Record, VERSION};
use std::collections::HashMap;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{BufReader, Read, Result, Write};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::Mutex;

pub type Key = [u8; 16];

/// Same bytes read by the same adapter give the same record, wherever they are.
pub fn key(path: &str, source: &str) -> Key {
    let extension = path.rsplit(['/', '\\']).next().and_then(|f| f.rsplit_once('.')).map_or("", |(_, e)| e);
    let mut h = blake3::Hasher::new();
    h.update(&VERSION.to_le_bytes()).update(extension.as_bytes()).update(&[0]).update(source.as_bytes());
    h.finalize().as_bytes()[..16].try_into().expect("16 of 32 bytes")
}

/// Frame: length, checksum, key, record.
const HEAD: usize = 4 + 4 + 16;

struct Inner {
    at: HashMap<Key, (u64, u32)>,
    end: u64,
}

pub struct Log {
    file: File,
    /// Another process holds the file: read it, add nothing.
    pub read_only: bool,
    inner: Mutex<Inner>,
}

fn sum(key: &[u8], body: &[u8]) -> [u8; 4] {
    let mut h = blake3::Hasher::new();
    h.update(key).update(body);
    h.finalize().as_bytes()[..4].try_into().expect("4 of 32 bytes")
}

impl Log {
    pub fn open(path: &Path) -> Result<Self> {
        let file = OpenOptions::new().read(true).append(true).create(true).open(path)?;
        let read_only = match file.try_lock() {
            Ok(()) => false,
            Err(TryLockError::WouldBlock) => true,
            Err(TryLockError::Error(e)) => return Err(e),
        };
        let size = file.metadata()?.len();
        let mut from = BufReader::with_capacity(1 << 20, &file);
        let (mut at, mut end) = (HashMap::new(), 0u64);
        let mut head = [0u8; HEAD];
        let mut body = Vec::new();
        while end + HEAD as u64 <= size {
            from.read_exact(&mut head)?;
            let len = u32::from_le_bytes(head[..4].try_into().expect("4 bytes"));
            if end + HEAD as u64 + u64::from(len) > size {
                break;
            }
            body.resize(len as usize, 0);
            from.read_exact(&mut body)?;
            if sum(&head[8..], &body) != head[4..8] {
                break;
            }
            at.insert(head[8..].try_into().expect("16 bytes"), (end + HEAD as u64, len));
            end += HEAD as u64 + u64::from(len);
        }
        drop(from);
        if !read_only && end < size {
            // The frame an interruption cut short.
            file.set_len(end)?;
        }
        Ok(Self { file, read_only, inner: Mutex::new(Inner { at, end }) })
    }

    pub fn get(&self, key: &Key) -> Option<Record> {
        let (from, len) = *self.inner.lock().ok()?.at.get(key)?;
        let mut body = vec![0; len as usize];
        self.file.read_exact_at(&mut body, from).ok()?;
        Record::decode(&body)
    }

    pub fn put(&self, key: Key, record: &Record) -> Result<()> {
        if self.read_only {
            return Ok(());
        }
        let body = record.encode();
        let mut frame = Vec::with_capacity(HEAD + body.len());
        frame.extend((body.len() as u32).to_le_bytes());
        frame.extend(sum(&key, &body));
        frame.extend(key);
        frame.extend(&body);
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.at.contains_key(&key) {
            return Ok(());
        }
        // One write per frame, so that a cut can only fall inside the last.
        (&self.file).write_all(&frame)?;
        let from = inner.end + HEAD as u64;
        inner.at.insert(key, (from, body.len() as u32));
        inner.end += frame.len() as u64;
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.inner.lock().map_or(0, |i| i.at.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn bytes(&self) -> u64 {
        self.inner.lock().map_or(0, |i| i.end)
    }
}
