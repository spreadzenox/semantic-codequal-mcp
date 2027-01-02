//! The files of a jar: its table is read first, then only what is asked for.
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Bytes of a table, and of one file once open: more is not a library.
const TABLE: u64 = 32 << 20;
const LARGEST: usize = 64 << 20;

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    at: u64,
    packed: u32,
    size: u32,
    stored: bool,
}

pub enum Bytes {
    /// Opened for each reading: a system gives a program 256 open files, and a project has more jars.
    Disk(PathBuf),
    /// The jar inside an archive of Android.
    Memory(Vec<u8>),
}

pub struct Zip {
    from: Bytes,
    pub entries: Vec<Entry>,
}

fn u16_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?).into())
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

impl Bytes {
    fn len(&self) -> Option<u64> {
        match self {
            Self::Disk(p) => std::fs::metadata(p).ok().map(|m| m.len()),
            Self::Memory(b) => Some(b.len() as u64),
        }
    }

    fn read(&self, at: u64, len: usize) -> Option<Vec<u8>> {
        match self {
            Self::Disk(p) => {
                let mut f = File::open(p).ok()?;
                f.seek(SeekFrom::Start(at)).ok()?;
                let mut out = vec![0; len];
                f.read_exact(&mut out).ok()?;
                Some(out)
            }
            Self::Memory(b) => Some(b.get(at as usize..(at as usize).checked_add(len)?)?.to_vec()),
        }
    }
}

impl Zip {
    pub fn open(path: &Path) -> Option<Self> {
        let zip = Self::read_from(Bytes::Disk(path.to_owned()))?;
        if path.extension().is_some_and(|e| e == "aar") {
            let inner = zip.entries.iter().find(|e| e.name == "classes.jar")?.clone();
            return Self::read_from(Bytes::Memory(zip.get(&inner)?));
        }
        Some(zip)
    }

    pub fn read_from(from: Bytes) -> Option<Self> {
        let len = from.len()?;
        // The table ends with a mark, then a comment of 65,535 bytes at most.
        let tail = len.min(65_557);
        let end = from.read(len - tail, tail as usize)?;
        let mark = (0..end.len().saturating_sub(21)).rev().find(|i| end[*i..].starts_with(b"PK\x05\x06"))?;
        let (size, start) = (u64::from(u32_at(&end, mark + 12)?), u64::from(u32_at(&end, mark + 16)?));
        if size > TABLE || start + size > len {
            return None;
        }
        let table = from.read(start, size as usize)?;
        let (mut entries, mut at) = (Vec::new(), 0);
        while table.get(at..at + 4) == Some(b"PK\x01\x02") {
            let (name, extra, comment) = (u16_at(&table, at + 28)? as usize, u16_at(&table, at + 30)? as usize, u16_at(&table, at + 32)? as usize);
            let method = u16_at(&table, at + 10)?;
            if let (true, Ok(name)) = (method == 0 || method == 8, std::str::from_utf8(table.get(at + 46..at + 46 + name)?)) {
                entries.push(Entry {
                    name: name.to_owned(),
                    at: u32_at(&table, at + 42)?.into(),
                    packed: u32_at(&table, at + 20)?,
                    size: u32_at(&table, at + 24)?,
                    stored: method == 0,
                });
            }
            at += 46 + name + extra + comment;
        }
        Some(Self { from, entries })
    }

    pub fn get(&self, entry: &Entry) -> Option<Vec<u8>> {
        if entry.size as usize > LARGEST || entry.packed as usize > LARGEST {
            return None;
        }
        // Its own header has a name and a field of other lengths than the table.
        let head = self.from.read(entry.at, 30)?;
        let skip = 30 + u16_at(&head, 26)? + u16_at(&head, 28)?;
        let packed = self.from.read(entry.at + u64::from(skip), entry.packed as usize)?;
        if entry.stored {
            return Some(packed);
        }
        miniz_oxide::inflate::decompress_to_vec_with_limit(&packed, entry.size as usize).ok()
    }
}
