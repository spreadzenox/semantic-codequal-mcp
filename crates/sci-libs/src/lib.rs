//! What the standard library and the installed packages already do.
//!
//! An installed package is one more repository: its public functions are read
//! by the adapters of the project, indexed once per version, kept for every
//! project of the machine and never written to. Only direct dependencies are
//! read, only what they show to their users is suggested.
mod age;
pub mod answers;
pub mod api;
pub mod installed;
pub mod near;
pub mod rank;
pub mod shelf;
mod xml;

pub use xml::read as xml_read;

use api::Entry;
use installed::{Package, Places};
use sci_engine::{Engine, State};
use sci_uast::Lang;
use shelf::{Shelf, Shelves};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Changes whenever a package would be read differently.
const VERSION: u32 = 6;

/// The standard library of each language, as [`pack`] made it.
static STANDARD: &[(Lang, &[u8])] = &[
    (Lang::Python, include_bytes!("../std/python.bin")),
    (Lang::TypeScript, include_bytes!("../std/typescript.bin")),
    (Lang::Go, include_bytes!("../std/go.bin")),
    (Lang::Rust, include_bytes!("../std/rust.bin")),
    (Lang::C, include_bytes!("../std/c.bin")),
    (Lang::CSharp, include_bytes!("../std/csharp.bin")),
    // Of Kotlin too.
    (Lang::Java, include_bytes!("../std/java.bin")),
    (Lang::Ruby, include_bytes!("../std/ruby.bin")),
    (Lang::Php, include_bytes!("../std/php.bin")),
    (Lang::Swift, include_bytes!("../std/swift.bin")),
];

/// Everything a project may call without adding a dependency.
pub struct Libraries {
    pub packages: Vec<Held>,
    /// Installed, and not searched: not read yet, or nothing public found.
    pub silent: Vec<Package>,
    /// Whether time ran out with something left to read.
    pub late: bool,
    /// Newest minor version of Python 3 the project runs on.
    python: u32,
}

pub struct Held {
    pub lang: Lang,
    /// Nothing for the standard library.
    pub package: Option<Package>,
    pub shelf: Shelf,
}

/// Where the indexes of packages are kept, for all projects.
pub fn usual_cache() -> PathBuf {
    let var = |v: &str| std::env::var_os(v).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = var("XDG_CACHE_HOME").or_else(|| Some(var("HOME").or_else(|| var("USERPROFILE"))?.join(".cache")));
    base.unwrap_or_else(std::env::temp_dir).join("sci/libraries")
}

impl Libraries {
    /// The libraries of a project as last read. Packages seen for the first
    /// time are read for `patience` at most; the next call goes on from there.
    pub fn of(engine: &Engine, state: &State, places: &Places, cache: &Path, patience: Duration) -> io::Result<Self> {
        let mut files: BTreeMap<Lang, usize> = BTreeMap::new();
        let mut c = Vec::new();
        for file in &state.files {
            let known = || sci_langs::lang_of(&file.path, "");
            let script = || sci_langs::lang_of(&file.path, &sci_engine::files::text(&engine.root().join(&file.path)).ok()?);
            if let Some(lang) = known().or_else(|| script().filter(|_| sci_langs::unsure(&file.path))) {
                *files.entry(lang.family()).or_default() += 1;
                if lang.family() == Lang::C {
                    c.push(file.path.clone());
                }
            }
        }
        // A few examples in another language do not make it one of the project.
        let all: usize = files.values().sum();
        let langs = files.into_iter().filter(|f| f.1 * 20 >= all).map(|f| f.0).collect();
        Self::open(engine.root(), &langs, &c, places, cache, patience)
    }

    pub fn open(root: &Path, langs: &BTreeSet<Lang>, c: &[String], places: &Places, cache: &Path, patience: Duration) -> io::Result<Self> {
        std::fs::create_dir_all(cache)?;
        let standard: Vec<_> = STANDARD.iter().filter(|s| langs.contains(&s.0)).collect();
        let found = installed::find(root, langs, c, places);
        let start = Instant::now();
        let late = AtomicBool::new(false);
        let time = |least: Duration| {
            let time = start.elapsed() + least < patience;
            late.fetch_or(!time, Ordering::Relaxed);
            time
        };
        let next = AtomicUsize::new(0);
        let held: Mutex<Vec<(usize, Option<Shelf>)>> = Mutex::default();
        let all = standard.len() + found.len();
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(all);
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let shelf = match (standard.get(i), found.get(i.saturating_sub(standard.len()))) {
                        (Some((lang, pack)), _) => standard_shelf(*lang, pack, cache, || time(STANDARD_TIME)),
                        (None, Some(p)) => shelf_of(p, cache, || time(Duration::ZERO)),
                        (None, None) => break,
                    };
                    held.lock().unwrap_or_else(|e| e.into_inner()).push((i, shelf));
                });
            }
        });
        let mut held = held.into_inner().unwrap_or_else(|e| e.into_inner());
        held.sort_by_key(|h| h.0);
        let mut held = held.into_iter().map(|h| h.1);
        let mut packages: Vec<Held> = standard
            .iter()
            .zip(held.by_ref())
            .filter_map(|(s, shelf)| Some(Held { lang: s.0, package: None, shelf: shelf? }))
            .collect();
        let mut silent = Vec::new();
        for (shelf, p) in held.zip(found) {
            match shelf.filter(|s| !s.is_empty()) {
                Some(shelf) => packages.push(Held { lang: p.lang, package: Some(p), shelf }),
                None => silent.push(p),
            }
        }
        let python = if langs.contains(&Lang::Python) { age::newest(root) } else { u32::MAX };
        Ok(Self { packages, silent, late: late.into_inner(), python })
    }

    pub fn shelves(&self, lang: Option<Lang>) -> (Vec<&Held>, Shelves<'_>) {
        let list: Vec<&Held> = self.packages.iter().filter(|h| lang.is_none_or(|l| l.family() == h.lang)).collect();
        let shelves = Shelves::new(list.iter().map(|h| &h.shelf).collect());
        (list, shelves)
    }
}

fn name_of(parts: &[&[u8]]) -> String {
    let mut h = blake3::Hasher::new();
    h.update(&VERSION.to_le_bytes());
    for p in parts {
        h.update(&(p.len() as u64).to_le_bytes());
        h.update(p);
    }
    h.finalize().to_hex()[..24].to_string()
}

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension(format!("{}.{:?}", std::process::id(), std::thread::current().id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(tmp, path)
}

/// The index of a package: kept, or made now when there is time for it.
/// A standard library is indexed once per machine, in one go of about this long.
const STANDARD_TIME: Duration = Duration::from_secs(2);

fn standard_shelf(lang: Lang, pack: &[u8], cache: &Path, time: impl Fn() -> bool) -> Option<Shelf> {
    let path = cache.join(format!("{}-{}", lang.word(), name_of(&[pack])));
    if let Some(shelf) = Shelf::open(&path) {
        return Some(shelf);
    }
    if !time() {
        return None;
    }
    write(&path, &shelf::build(&unpack(pack)?)).ok()?;
    Shelf::open(&path)
}

fn shelf_of(p: &Package, cache: &Path, time: impl Fn() -> bool) -> Option<Shelf> {
    // What the directory held last time, without reading it again.
    let modified = std::fs::metadata(&p.mark).ok()?.modified().ok()?;
    let when = modified.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let place = cache.join("seen").join(name_of(&[p.name.as_bytes(), p.dir.to_string_lossy().as_bytes(), p.mark.to_string_lossy().as_bytes(), &when.to_le_bytes()]));
    let kept = |name: &str| Shelf::open(&cache.join(name));
    if let Some(shelf) = std::fs::read_to_string(&place).ok().and_then(|n| kept(&n)) {
        return Some(shelf);
    }
    if !time() {
        return None;
    }
    let name = format!("{}-{}", p.lang.word(), name_of(&[p.name.as_bytes(), p.version.as_bytes(), &installed::digest(p)]));
    let shelf = kept(&name).or_else(|| {
        // A package that breaks a reader is a package without functions.
        let entries = std::panic::catch_unwind(|| installed::read(p)).unwrap_or_default();
        write(&cache.join(&name), &shelf::build(&entries)).ok()?;
        kept(&name)
    })?;
    std::fs::create_dir_all(cache.join("seen")).ok()?;
    write(&place, name.as_bytes()).ok()?;
    Some(shelf)
}

/// A standard library as it is shipped: what is said of each function.
pub fn pack(entries: &[Entry]) -> Vec<u8> {
    let bare: Vec<Entry> = entries.iter().map(|e| Entry { does: vec![], does_meaning: None, file: String::new(), ..e.clone() }).collect();
    zstd::bulk::compress(&postcard::to_stdvec(&bare).expect("plain data"), 19).expect("in memory")
}

pub fn unpack(bytes: &[u8]) -> Option<Vec<Entry>> {
    postcard::from_bytes(&zstd::bulk::decompress(bytes, 64 << 20).ok()?).ok()
}
