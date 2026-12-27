//! One index for ten languages, kept up to date file by file.
mod base;
pub mod block;
pub mod calls;
pub mod copies;
pub mod files;
pub mod helpers;
pub mod library;
mod installed;
mod names;
pub mod model;
pub mod pair;
pub mod record;
pub mod reuse;
mod store;
mod words;

use files::Skipped;
use library::Pack;
use record::Function;
use sci_find::terms::Terms;
use sci_find::Index;
use sci_meaning::{Asked, Meaning};
use sci_resolve::unit::Unit;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Instant;
use store::{Part, Seen, Store};

pub struct Engine {
    root: PathBuf,
    store: Arc<Store>,
    /// What is of this working tree alone: its files, its search.
    home: PathBuf,
    base: Mutex<Option<Arc<base::Base>>>,
    /// Other libraries than those of the binary.
    packs: Option<Vec<Pack>>,
    /// Directories of installed Python packages, besides those of the project.
    sites: Vec<PathBuf>,
    /// Where what was read of the libraries is kept.
    libraries: PathBuf,
}

/// Files of the project as they are now.
#[derive(Clone, Debug, Default)]
pub struct State {
    pub files: Vec<Seen>,
    /// Read for call targets alone.
    pub calls_only: Vec<Seen>,
    /// Left out, and why.
    pub skipped: BTreeMap<Skipped, Vec<String>>,
    /// Changed since they were read: there was no time.
    pub late: Vec<String>,
    pub report: Report,
}

impl State {
    /// Whether nothing that is searched or linked changed.
    pub fn same(&self, other: &Self) -> bool {
        let equal = |a: &[Seen], b: &[Seen]| {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.key == b.key && a.path == b.path)
        };
        equal(&self.files, &other.files) && equal(&self.calls_only, &other.calls_only) && self.late == other.late
    }
}

/// What the last refresh did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub files: usize,
    pub read: usize,
    pub seconds: f64,
    /// The index could not be written: all of this will be done again.
    pub unsaved: bool,
}

/// Functions of a file, without its call graph.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Outline {
    pub lang: sci_uast::Lang,
    pub lines: u32,
    pub unread: Vec<(u32, u32)>,
    pub functions: Vec<Function>,
}

/// Every function of the project, searchable.
pub struct Functions {
    pub files: Vec<(String, Arc<Outline>)>,
    /// `(file, function)` of each document of the index.
    pub docs: Vec<(u32, u32)>,
    pub index: Index,
    seen: Vec<Seen>,
    /// Of the functions of each file.
    terms: Vec<OnceLock<Vec<Terms>>>,
    /// Meanings of the files `base` does not hold, from their first document on.
    fresh: Vec<(sci_find::Doc, Vec<u8>)>,
    /// Number of each document of `base`.
    now: Vec<sci_find::Doc>,
    base: Arc<base::Base>,
    store: Arc<Store>,
    meanings: OnceLock<Vec<Meaning>>,
    tested: OnceLock<Vec<bool>>,
}

/// The files of a working tree, as last read.
#[derive(serde::Serialize, serde::Deserialize)]
struct Known {
    version: u32,
    root: String,
    files: Vec<Seen>,
}

impl Known {
    fn load(home: &Path) -> Option<Self> {
        let known: Self = postcard::from_bytes(&store::load(&home.join("files.bin"))?).ok()?;
        // The keys of another version lead to records that mean something else.
        (known.version == record::VERSION).then_some(known)
    }
}

/// What a likeness of meaning of 1 is worth, beside the 1 of a function that
/// says every term asked for: for a sentence and for code, learnt with the table.
const MEANING: [f32; 2] = [1.98, 1.64];

/// Functions read again, in order, before they are ranked.
const AGAIN: usize = 24;

/// What a function of the tests keeps of its score: it is rarely the one to
/// call from elsewhere.
const TEST: f32 = 0.85;

/// What a conversion keeps when the opposite one was asked for.
const OPPOSITE: f32 = 0.5;

/// What is looked for.
pub struct Question<'a> {
    pub terms: &'a Terms,
    pub text: &'a str,
    /// Code written apart, or a sentence.
    pub is_code: bool,
    /// Asked from a test: others are as welcome as the rest.
    pub for_tests: bool,
}

/// A function close to what is looked for.
#[derive(Debug)]
pub struct Near {
    pub doc: sci_find::Doc,
    /// From 0 to 1.
    pub score: f32,
    /// Those that hold the same code elsewhere.
    pub copies: Vec<sci_find::Doc>,
}

/// `work` on this thread and on as many others as the machine gives, up to `count`.
fn together<T: Send>(count: usize, work: impl Fn() -> T + Sync) -> Vec<T> {
    std::thread::scope(|s| {
        let spawn = |_| std::thread::Builder::new().spawn_scoped(s, &work).ok();
        let others: Vec<_> = (1..count).filter_map(spawn).collect();
        let mut out = vec![work()];
        out.extend(others.into_iter().map(|w| w.join().unwrap_or_else(|e| std::panic::resume_unwind(e))));
        out
    })
}

/// `f` of each item, on every CPU, in order.
pub fn parallel<T: Sync, U: Send>(items: &[T], f: impl Fn(&T) -> U + Sync) -> Vec<U> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(items.len());
    if threads < 2 {
        return items.iter().map(f).collect();
    }
    let step = (items.len() / threads / 8).max(1);
    let next = AtomicUsize::new(0);
    let work = || {
        let mut out = Vec::new();
        loop {
            let from = next.fetch_add(step, Ordering::Relaxed);
            let Some(items) = items.get(from..).filter(|rest| !rest.is_empty()) else { return out };
            out.push((from, items.iter().take(step).map(&f).collect::<Vec<U>>()));
        }
    };
    let mut parts: Vec<(usize, Vec<U>)> = together(threads, work).into_iter().flatten().collect();
    parts.sort_unstable_by_key(|p| p.0);
    parts.into_iter().flat_map(|p| p.1).collect()
}

/// A file that nobody could foresee costs its own answer, not the others'.
fn safely<T>(f: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).ok()
}

impl Engine {
    /// `cache` holds the index; `None` puts it in the git directory, or in the
    /// user's cache when there is none.
    pub fn open(root: &Path, cache: Option<&Path>) -> io::Result<Self> {
        let root = root.canonicalize()?;
        let dir = cache.map_or_else(|| default_cache(&root), Path::to_owned);
        let home = dir.join(&blake3::hash(root.as_os_str().as_encoded_bytes()).to_hex()[..16]);
        let (base, places) = base::Base::load(&home.join("index.bin")).unzip();
        let store = Arc::new(Store::open(&dir, places.as_ref()));
        let _ = std::fs::create_dir_all(&home);
        Ok(Self {
            store,
            root,
            home,
            base: Mutex::new(base.map(Arc::new)),
            packs: None,
            sites: Vec::new(),
            // The same for all the projects of a user.
            libraries: cache.map_or_else(user_cache, Path::to_owned),
        })
    }

    fn base(&self) -> MutexGuard<'_, Option<Arc<base::Base>>> {
        self.base.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn with_packs(self, packs: Vec<Pack>) -> Self {
        Self { packs: Some(packs), ..self }
    }

    pub fn with_sites(self, sites: Vec<PathBuf>) -> Self {
        Self { sites, ..self }
    }

    /// Where to keep what was read of the libraries.
    pub fn with_libraries(self, dir: &Path) -> Self {
        Self { libraries: dir.to_owned(), ..self }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Where the index is, and where its users may keep their own state.
    pub fn cache(&self) -> &Path {
        self.store.dir()
    }

    pub fn index_bytes(&self) -> usize {
        self.store.bytes()
    }

    /// Read again what changed since last time. `tell(done, total)` as it goes.
    pub fn refresh(&self, tell: impl Fn(usize, usize) + Sync) -> io::Result<State> {
        self.refresh_until(None, tell)
    }

    /// The same, for as long as `until`: what is left is searched as it was
    /// last read, named in [`State::late`], and read by the next one.
    pub fn refresh_until(&self, until: Option<Instant>, tell: impl Fn(usize, usize) + Sync) -> io::Result<State> {
        let start = Instant::now();
        let (entries, mut skipped) = files::list(&self.root, &self.home.join("names.bin"))?;
        let known = Known::load(&self.home).map_or_else(Vec::new, |k| k.files);
        let before: HashMap<&str, &Seen> = known.iter().map(|s| (s.path.as_str(), s)).collect();
        let held = |s: &&&Seen| self.store.has(&s.key, s.parts());
        let mut out: Vec<Option<Seen>> = Vec::with_capacity(entries.len());
        let mut todo = Vec::new();
        for (i, entry) in entries.iter().enumerate() {
            let ready = before.get(entry.path.as_str()).filter(|s| s.still(entry)).filter(held);
            if ready.is_none() {
                todo.push(i);
            }
            out.push(ready.map(|s| (*s).clone()));
        }
        match until {
            // Largest first: the last thread never waits on one big file.
            None => todo.sort_by_key(|i| std::cmp::Reverse(entries[*i].bytes)),
            // What was just written is what the question is about.
            Some(_) => todo.sort_by_key(|i| std::cmp::Reverse(entries[*i].modified)),
        }
        let (next, done, read) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(todo.len());
        let work = || {
            let (mut out, mut frames, mut flushed) = (Vec::new(), Vec::new(), Instant::now());
            while until.is_none_or(|until| Instant::now() < until) {
                let Some(i) = todo.get(next.fetch_add(1, Ordering::Relaxed)) else { break };
                let size = frames.len();
                out.push((*i, self.read(&entries[*i], &mut frames)));
                read.fetch_add(usize::from(frames.len() > size), Ordering::Relaxed);
                done.fetch_add(1, Ordering::Relaxed);
                if frames.len() > 1 << 20 || flushed.elapsed().as_millis() > 100 {
                    self.store.append(&frames);
                    frames.clear();
                    flushed = Instant::now();
                    tell(done.load(Ordering::Relaxed), todo.len());
                }
            }
            if !frames.is_empty() {
                self.store.append(&frames);
            }
            out
        };
        for (i, seen) in together(threads, work).into_iter().flatten() {
            out[i] = Some(seen);
        }
        let mut late = Vec::new();
        for i in todo.iter().filter(|_| until.is_some()) {
            if out[*i].is_none() {
                let path = &entries[*i].path;
                late.push(path.clone());
                // Never taken for what is there now.
                let old = before.get(path.as_str()).filter(held);
                out[*i] = old.map(|s| Seen { modified: 0, ..(*s).clone() });
            }
        }
        let all: Vec<Seen> = out.into_iter().flatten().collect();
        let mut unsaved = false;
        if all != known {
            let list = Known { version: record::VERSION, root: self.root.to_string_lossy().into_owned(), files: all };
            let bytes = postcard::to_stdvec(&list).expect("plain data");
            unsaved = store::save(&self.home.join("files.bin"), &bytes).is_err();
            // A cleaning that fails leaves the store as it was.
            let _ = self.store.compact(&list.files, || self.elsewhere());
            return Ok(self.state(list.files, skipped, late, unsaved, read.into_inner(), start));
        }
        skipped.values_mut().for_each(|list| list.sort_unstable());
        Ok(self.state(all, skipped, late, unsaved, read.into_inner(), start))
    }

    fn state(
        &self,
        all: Vec<Seen>,
        mut skipped: BTreeMap<Skipped, Vec<String>>,
        late: Vec<String>,
        unsaved: bool,
        read: usize,
        start: Instant,
    ) -> State {
        let (mut files, mut calls_only) = (Vec::with_capacity(all.len()), Vec::new());
        for seen in all {
            let source = sci_langs::lang_of(&seen.path, "").is_some();
            let why = seen.skipped.or((seen.calls_only && source).then_some(Skipped::Generated));
            if let Some(why) = why {
                skipped.entry(why).or_default().push(seen.path.clone());
            }
            match (seen.skipped, seen.calls_only) {
                (Some(_), _) => {}
                (None, true) => calls_only.push(seen),
                (None, false) => files.push(seen),
            }
        }
        let report = Report {
            files: files.len(),
            read,
            seconds: start.elapsed().as_secs_f64(),
            unsaved: unsaved || self.store.unsaved(),
        };
        State { files, calls_only, skipped, late, report }
    }

    /// What the other working trees use; those that are gone are forgotten.
    fn elsewhere(&self) -> Vec<Seen> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(self.store.dir()).into_iter().flatten().flatten() {
            let Some(known) = Known::load(&entry.path()) else { continue };
            if Path::new(&known.root).exists() {
                out.extend(known.files);
            } else {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
        out
    }

    /// What a file is. Never fails, never waits: a pipe, a file no one may
    /// read or that makes a reader fall is skipped, and said to be.
    fn read(&self, entry: &files::Entry, frames: &mut Vec<u8>) -> Seen {
        let mut seen = Seen {
            path: entry.path.clone(),
            modified: entry.settled(),
            bytes: entry.bytes,
            key: store::Key::default(),
            calls_only: false,
            skipped: None,
        };
        let bytes = match files::read(&self.root.join(&entry.path)) {
            Ok(bytes) => bytes,
            Err(why) => return Seen { skipped: Some(why), ..seen },
        };
        seen.key = store::key(&entry.path, &bytes);
        let source = String::from_utf8_lossy(&bytes);
        let name = entry.path.rsplit('/').next().unwrap_or(&entry.path);
        let manifest = sci_resolve::is_manifest(name);
        // `.install` is PHP for some, and a list of files for others.
        let code = manifest || sci_langs::lang_of(&entry.path, &source).is_some();
        if !code || bytes.iter().take(8000).any(|b| *b == 0) || source.starts_with("<?xml") {
            return Seen { skipped: Some(Skipped::NotText), ..seen };
        }
        seen.calls_only = manifest || files::generated(&source);
        if self.store.has(&seen.key, seen.parts()) {
            return seen;
        }
        // Of these only the calls count: what a bundle of a megabyte on one line
        // says would take longer to read than the rest of the project.
        if seen.calls_only {
            let unit = || match manifest {
                true => Some(sci_resolve::manifest(&entry.path, &source)),
                false => record::unit(&entry.path, &source),
            };
            match safely(unit).flatten() {
                Some(unit) => frames.extend(Store::pack(&seen.key, Part::Unit, &unit)),
                None => seen.skipped = Some(Skipped::Failed),
            }
            return seen;
        }
        let Some(Some(record)) = safely(|| record::compute(&entry.path, &source, "")) else {
            return Seen { skipped: Some(Skipped::Failed), ..seen };
        };
        let outline = Outline {
            lang: record.lang,
            lines: record.lines,
            unread: record.unread,
            functions: record.functions,
        };
        frames.extend(Store::pack(&seen.key, Part::Unit, &record.unit));
        frames.extend(Store::pack(&seen.key, Part::Functions, &outline));
        frames.extend(Store::pack(&seen.key, Part::Copies, &record.copies));
        frames.extend(Store::pack(&seen.key, Part::Meanings, &record.meanings));
        frames.extend(Store::pack(&seen.key, Part::Terms, &record.terms));
        seen
    }

    /// The functions closest to a text, by its terms and by its meaning, with
    /// how close from 0 to 1.
    pub fn near(
        &self,
        functions: &Functions,
        asked: &Question,
        limit: usize,
        keep: impl Fn(sci_find::Doc) -> bool,
    ) -> Vec<Near> {
        let meanings = functions.meanings();
        let query = Meaning::of(asked.text).query();
        let own = functions.index.most(asked.terms).max(f32::MIN_POSITIVE);
        let share = MEANING[usize::from(asked.is_code)];
        let terms = functions.index.scores(asked.terms);
        let mut scores: Vec<f32> = terms
            .iter()
            .zip(meanings)
            .map(|(terms, meaning)| (terms / own).min(1.0) + share * query.alike(meaning).max(0.0))
            .collect();
        let tested = functions.tested();
        let rare = |doc: sci_find::Doc| {
            let test = !asked.for_tests && tested[doc as usize];
            if test {
                TEST
            } else {
                1.0
            }
        };
        for (doc, score) in (0..).zip(&mut scores) {
            *score *= rare(doc);
        }
        let mut out = sci_find::best(scores, limit.max(AGAIN), |doc, score| {
            score > 0.0 && keep(doc)
        });
        let rest = out.split_off(out.len().min(AGAIN));
        let mut reader = Asked::new(asked.text, asked.is_code);
        let mut sources: HashMap<&str, String> = HashMap::new();
        for (doc, _) in &out {
            sources
                .entry(functions.get(*doc).0)
                .or_insert_with_key(|path| {
                    let bytes = files::read(&self.root.join(path)).unwrap_or_default();
                    String::from_utf8_lossy(&bytes).into_owned()
                });
        }
        let parts = |doc: sci_find::Doc| {
            let (path, _, function) = functions.get(doc);
            function.parts(path, &sources[path])
        };
        for (doc, score) in &mut out {
            let terms = (terms[*doc as usize] / own).min(1.0);
            let alike = query.alike(&meanings[*doc as usize]);
            let more = reader
                .as_mut()
                .map(|r| r.correction(&parts(*doc), terms, alike));
            *score += rare(*doc) * more.unwrap_or(0.0);
            if !asked.is_code && sci_find::way::opposite(asked.text, &functions.get(*doc).2.name) {
                *score *= OPPOSITE;
            }
        }
        out.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut near: Vec<Near> = Vec::with_capacity(limit);
        let mut known: HashMap<String, usize> = HashMap::new();
        for (doc, score) in out {
            let code: String = parts(doc).code.split_whitespace().collect();
            match known.get(&code) {
                Some(first) if !code.is_empty() => near[*first].copies.push(doc),
                _ => {
                    known.insert(code, near.len());
                    near.push(Near {
                        doc,
                        score,
                        copies: Vec::new(),
                    });
                }
            }
        }
        // Those not read again come after.
        let last = near.last().map_or(0.0, |n| n.score);
        near.extend(rest.into_iter().map(|(doc, score)| Near {
            doc,
            score: score.min(last),
            copies: Vec::new(),
        }));
        near.truncate(limit);
        for n in &mut near {
            n.score = (n.score / (1.0 + share)).clamp(0.0, 1.0);
        }
        near
    }

    /// Call graph inputs, module names filled in.
    pub fn units(&self, state: &State) -> Vec<Unit> {
        self.units_that(state, |_| true)
    }

    /// Those that `keep` wants; the others are held a few hundred at a time.
    fn units_that(&self, state: &State, keep: impl Fn(&Unit) -> bool) -> Vec<Unit> {
        let all: Vec<Seen> = state
            .files
            .iter()
            .chain(&state.calls_only)
            .cloned()
            .collect();
        let paths: HashSet<&str> = all.iter().map(|f| f.path.as_str()).collect();
        let some = |files| self.load(files, Part::Unit).into_iter().flatten().filter(&keep).collect::<Vec<Unit>>();
        let mut units: Vec<Unit> = all.chunks(512).flat_map(some).collect();
        // A manifest says itself what it names.
        for unit in units.iter_mut().filter(|u| !u.manifest) {
            unit.module = (sci_resolve::rules::of(unit.lang).module_of)(&unit.path, &paths).into();
        }
        units
    }
}

/// Shared by the working trees of a repository; the user's cache when there is
/// no repository or nothing can be written there.
fn default_cache(root: &Path) -> PathBuf {
    let writable = |dir: PathBuf| {
        let lock = std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::File::options().create(true).append(true).open(dir.join("lock")));
        lock.is_ok().then_some(dir)
    };
    let git = || {
        let out = files::git(root, &["rev-parse", "--git-common-dir", "--show-prefix"])?;
        let out = String::from_utf8_lossy(&out);
        let (git, prefix) = out.split_once('\n')?;
        // One index per directory it was opened on.
        let prefix = prefix.trim().trim_end_matches('/').replace('/', "+");
        writable(root.join(git).join("sci-v4").join(if prefix.is_empty() { "all" } else { &prefix }))
    };
    let id = || blake3::hash(root.as_os_str().as_encoded_bytes()).to_hex()[..16].to_string();
    git().unwrap_or_else(|| user_cache().join(id()))
}

fn user_cache() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")));
    base.unwrap_or_else(std::env::temp_dir).join("sci")
}
