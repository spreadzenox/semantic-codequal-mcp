//! One index for every language, kept up to date file by file.
pub mod around;
pub mod aside;
mod base;
pub mod block;
pub mod broken;
pub mod calls;
pub mod copies;
pub mod files;
pub mod helpers;
mod closest;
mod either;
pub mod kin;
pub mod library;
pub mod lines;
pub mod list;
mod imposed;
mod installed;
mod jars;
mod laid;
mod names;
pub mod once;
pub mod model;
mod modules;
pub mod pair;
mod parts;
pub mod record;
pub mod reuse;
mod rules;
mod store;
pub mod theirs;
pub mod twins;
mod untyped;
mod words;
pub mod wrote;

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
use std::time::{Duration, Instant};
pub use store::Seen;
use store::{Part, Store};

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
    texts: Mutex<Texts>,
    /// What was seen when two functions of them were run.
    tried: Mutex<reuse::Tried>,
}

/// Files read to be compared, those last asked for at the end: a server is asked about the same ones again.
type Texts = Vec<Arc<pair::Text>>;
/// Bytes of them kept: what is read of a file takes some twenty times its size.
const TEXTS: usize = 4 << 20;

/// Files of the project as they are now.
#[derive(Clone, Debug, Default)]
pub struct State {
    pub files: Vec<Seen>,
    /// Read for call targets alone.
    pub calls_only: Vec<Seen>,
    /// Left out, and why.
    pub skipped: BTreeMap<Skipped, Vec<String>>,
    /// Files of code in languages that are not read, by language: a clean answer says nothing of them.
    pub other: BTreeMap<String, usize>,
    /// Changed since they were read: there was no time.
    pub late: Vec<String>,
    pub report: Report,
}

/// Whose turn it is to read a project for the first time.
pub enum Turn {
    /// Ours, for as long as this is held.
    Ours(std::fs::File),
    Taken,
    /// Nothing can be written there: everyone reads for himself.
    Nowhere,
}

impl State {
    /// Files of which only the scripts are read: HTML, Vue and Svelte.
    pub fn pages(&self) -> usize {
        self.files.iter().filter(|f| sci_langs::is_page(&f.path)).count()
    }

    /// What no answer knows: see [`files::unread`].
    pub fn unread(&self) -> Option<String> {
        self.unread_except(&[])
    }

    /// The same, leaving out languages the caller reads another way.
    pub fn unread_except(&self, read: &[&str]) -> Option<String> {
        let broken = self.files.iter().filter(|f| f.broken && f.limit.is_empty()).map(|f| f.path.as_str());
        let limited = self.files.iter().filter(|f| f.broken && !f.limit.is_empty()).map(|f| (f.path.as_str(), f.limit.as_str()));
        if read.is_empty() {
            return files::unread(&self.other, &self.skipped, broken, limited);
        }
        let other: BTreeMap<String, usize> = self.other.iter().filter(|(l, _)| !read.contains(&l.as_str())).map(|(l, n)| (l.clone(), *n)).collect();
        files::unread(&other, &self.skipped, broken, limited)
    }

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
    /// What stopped the reading for want of fuel, empty when nothing did.
    pub limit: String,
    pub functions: Vec<Function>,
}

/// Every function of the project, searchable. Cheap to clone.
#[derive(Clone)]
pub struct Functions {
    held: Arc<Listed>,
    pub index: Index,
}

impl Functions {
    /// The same as if one of them, that says `terms`, were not written yet. How rare its
    /// words are makes most of a chance: once it is in the index they are one function
    /// less rare, and the same pair would be told less likely than before it was written.
    /// Of two functions both there, the one asked about is the one left out.
    pub fn without(&self, terms: &Terms) -> Self {
        Self { held: self.held.clone(), index: self.index.without(terms) }
    }

    /// The function `name` of `path`, that now says `terms`: it may be written already, as
    /// asked or as it was. For a `path` that is no file of the project but a language,
    /// `draft.py`, the function that says exactly this under this name.
    pub(crate) fn written(&self, path: &str, name: &str, terms: &Terms) -> Option<(u32, u32)> {
        let named = |i: usize| self.files[i].1.functions.iter().enumerate().filter(|(_, f)| f.name == name).map(move |(j, _)| (i, j));
        let says = |(i, j): &(usize, usize)| self.terms_in(*i).get(*j) == Some(terms);
        let found = match self.files.iter().position(|f| f.0 == path) {
            Some(i) => named(i).find(says).or_else(|| named(i).next()),
            None if path.starts_with("draft.") => (0..self.files.len()).flat_map(named).find(says),
            None => None,
        };
        found.map(|(i, j)| (i as u32, j as u32))
    }

    /// As if this one were not written yet.
    pub(crate) fn before(&self, own: Option<(u32, u32)>) -> Self {
        let said = own.and_then(|(i, j)| self.terms_in(i as usize).get(j as usize));
        said.map_or_else(|| self.clone(), |terms| self.without(terms))
    }
}

impl std::ops::Deref for Functions {
    type Target = Listed;

    fn deref(&self) -> &Listed {
        &self.held
    }
}

/// What [`Functions`] holds beside the index.
pub struct Listed {
    pub files: Vec<(String, Arc<Outline>)>,
    /// `(file, function)` of each document of the index.
    pub docs: Vec<(u32, u32)>,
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
            texts: Mutex::default(),
            tried: Mutex::default(),
        })
    }

    /// A file of the project as it is now; `None` when it cannot be read.
    fn text(&self, path: &str) -> Option<Arc<pair::Text>> {
        self.text_of(path, &files::read(&self.root.join(path)).ok()?)
    }

    fn text_of(&self, path: &str, bytes: &[u8]) -> Option<Arc<pair::Text>> {
        let key = store::key(path, bytes);
        let texts = || self.texts.lock().unwrap_or_else(|e| e.into_inner());
        let known = |texts: &mut Texts| {
            let text = texts.iter().rposition(|t| t.key == Some(key)).map(|i| texts.remove(i))?;
            texts.push(text.clone());
            Some(text)
        };
        if let Some(text) = known(&mut texts()) {
            return Some(text);
        }
        let text = Arc::new(pair::Text { key: Some(key), ..pair::Text::of(path, bytes)? });
        let mut texts = texts();
        texts.push(text.clone());
        let mut left = TEXTS;
        let kept = texts.iter().rev().take_while(|t| {
            let fits = t.source.len() <= left;
            left = left.saturating_sub(t.source.len());
            fits
        });
        let old = texts.len() - kept.count();
        texts.drain(..old);
        Some(text)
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

    /// The same for this folder alone: worktrees of a repository share the index.
    pub fn own(&self) -> &Path {
        &self.home
    }

    pub fn index_bytes(&self) -> usize {
        self.store.bytes()
    }

    /// Wait until nobody else reads the project for the first time, until `until` at
    /// most: two that do it at once take twice as long.
    pub fn turn(&self, until: Option<Instant>) -> Turn {
        let open = || std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(self.home.join("reading"));
        let Ok(file) = open() else { return Turn::Nowhere };
        loop {
            match file.try_lock() {
                Ok(()) => break,
                Err(std::fs::TryLockError::WouldBlock) if until.is_none_or(|u| Instant::now() < u) => std::thread::sleep(Duration::from_millis(20)),
                Err(std::fs::TryLockError::WouldBlock) => return Turn::Taken,
                Err(std::fs::TryLockError::Error(_)) => return Turn::Nowhere,
            }
        }
        // What the one before did is done.
        self.follow();
        Turn::Ours(file)
    }

    /// Take what another process kept of the project since this one began.
    fn follow(&self) {
        self.store.follow();
        let mut base = self.base();
        if base.is_none() {
            *base = base::Base::load(&self.home.join("index.bin")).map(|b| Arc::new(b.0));
        }
    }

    /// The project as far as another process has read it, looked at until `until`: nothing is
    /// read here that is not kept, and nothing is written.
    pub fn refresh_kept(&self, until: Instant) -> io::Result<State> {
        self.store.follow();
        self.refresh_as(Some(until), true, |_, _| {})
    }

    /// Read again what changed since last time. `tell(done, total)` as it goes.
    pub fn refresh(&self, tell: impl Fn(usize, usize) + Sync) -> io::Result<State> {
        self.refresh_until(None, tell)
    }

    /// The same, for as long as `until`: what is left is searched as it was
    /// last read, named in [`State::late`], and read by the next one.
    pub fn refresh_until(&self, until: Option<Instant>, tell: impl Fn(usize, usize) + Sync) -> io::Result<State> {
        self.refresh_as(until, false, tell)
    }

    /// `kept`: only what is kept already counts, the rest is late.
    fn refresh_as(&self, until: Option<Instant>, kept: bool, tell: impl Fn(usize, usize) + Sync) -> io::Result<State> {
        let start = Instant::now();
        let files::Listed { files: entries, mut skipped, other } = files::list(&self.root, &self.home.join("names.bin"))?;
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
                if let Some(seen) = self.read(&entries[*i], kept, &mut frames) {
                    out.push((*i, seen));
                }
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
        if all != known && !kept {
            let list = Known { version: record::VERSION, root: self.root.to_string_lossy().into_owned(), files: all };
            let bytes = postcard::to_stdvec(&list).expect("plain data");
            unsaved = store::save(&self.home.join("files.bin"), &bytes).is_err();
            // A cleaning that fails leaves the store as it was.
            let _ = self.store.compact(&list.files, || self.elsewhere());
            return Ok(State { other, ..self.state(list.files, skipped, late, unsaved, read.into_inner(), start) });
        }
        skipped.values_mut().for_each(|list| list.sort_unstable());
        Ok(State { other, ..self.state(all, skipped, late, unsaved, read.into_inner(), start) })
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
            let name = seen.path.rsplit('/').next().unwrap_or("");
            let source = sci_langs::lang_of(&seen.path, "").is_some() || sci_langs::unsure(&seen.path) && !sci_resolve::is_manifest(name);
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
        State { files, calls_only, skipped, other: BTreeMap::new(), late, report }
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
    /// `kept`: `None` for what would have to be computed.
    fn read(&self, entry: &files::Entry, kept: bool, frames: &mut Vec<u8>) -> Option<Seen> {
        let mut seen = Seen {
            path: entry.path.clone(),
            modified: entry.settled(),
            bytes: entry.bytes,
            key: store::Key::default(),
            calls_only: false,
            skipped: None,
            broken: false,
            limit: String::new(),
        };
        let bytes = match files::read(&self.root.join(&entry.path)) {
            Ok(bytes) => bytes,
            Err(why) => return Some(Seen { skipped: Some(why), ..seen }),
        };
        seen.key = store::key(&entry.path, &bytes);
        let spaced = files::spaced(&bytes);
        let source = String::from_utf8_lossy(&spaced);
        let name = entry.path.rsplit('/').next().unwrap_or(&entry.path);
        let manifest = sci_resolve::is_manifest(name);
        // `.install` is PHP for some, and a list of files for others.
        let code = manifest || sci_langs::lang_of(&entry.path, &source).is_some();
        if !code || files::binary(&bytes) || source.starts_with("<?xml") {
            return Some(Seen { skipped: Some(Skipped::NotText), ..seen });
        }
        seen.calls_only = manifest || files::generated(&source);
        if self.store.has(&seen.key, seen.parts()) {
            let outline: Option<Outline> = self.store.get(&seen.key, Part::Functions).filter(|_| !seen.calls_only);
            if let Some(outline) = outline {
                seen.broken = broken::unsound(outline.lang, &outline.unread, source.len());
                seen.limit.clone_from(&outline.limit);
            }
            return Some(seen);
        }
        if kept {
            return None;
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
            return Some(seen);
        }
        let Some(Some(record)) = safely(|| record::compute(&entry.path, &source, "")) else {
            return Some(Seen { skipped: Some(Skipped::Failed), ..seen });
        };
        seen.broken = broken::unsound(record.lang, &record.unread, source.len());
        seen.limit.clone_from(&record.limit);
        let outline = Outline {
            lang: record.lang,
            lines: record.lines,
            unread: record.unread,
            limit: record.limit,
            functions: record.functions,
        };
        frames.extend(Store::pack(&seen.key, Part::Unit, &record.unit));
        frames.extend(Store::pack(&seen.key, Part::Functions, &outline));
        frames.extend(Store::pack(&seen.key, Part::Copies, &record.copies));
        frames.extend(Store::pack(&seen.key, Part::Meanings, &record.meanings));
        frames.extend(Store::pack(&seen.key, Part::Terms, &record.terms));
        frames.extend(Store::pack(&seen.key, Part::Rules, &record.rules));
        Some(seen)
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
                    sci_langs::code(path, &String::from_utf8_lossy(&bytes)).into_owned()
                });
        }
        let parts = |doc: sci_find::Doc| {
            let (path, _, function) = functions.get(doc);
            function.parts(path, &sources[path])
        };
        let mut trees: HashMap<&str, Option<sci_uast::Tree>> = HashMap::new();
        for (doc, score) in &mut out {
            let terms = (terms[*doc as usize] / own).min(1.0);
            let alike = query.alike(&meanings[*doc as usize]);
            // The re-reading hears the words of the object as the terms do.
            let (path, _, function) = functions.get(*doc);
            let mut part = function.parts(path, &sources[path]);
            let owned;
            let tree = trees.entry(path).or_insert_with(|| sci_langs::read(path, &sources[path]));
            if let Some(tree) = tree {
                if let Some(f) = tree.functions().find(|&n| tree.node(n).start == function.start) {
                    let (held, values) = sci_find::terms::object_words(tree, f);
                    if !held.is_empty() || !values.is_empty() {
                        owned = format!("{} {held} {}", part.comment, values.join(" ")).trim().to_owned();
                        part.comment = &owned;
                    }
                }
            }
            let more = reader.as_mut().map(|r| r.correction(&part, terms, alike));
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
        // What exists only in the tests comes after the others.
        if !asked.for_tests {
            let mut prod: Vec<Near> = Vec::with_capacity(near.len());
            let mut test: Vec<Near> = Vec::new();
            for n in near {
                if tested[n.doc as usize] {
                    test.push(n);
                } else {
                    prod.push(n);
                }
            }
            prod.extend(test);
            near = prod;
        }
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
        // A minified bundle is read as text where names are searched, never
        // as code here: its unit would only be loaded to be resolved.
        let all: Vec<Seen> = state
            .files
            .iter()
            .cloned()
            .chain(state.calls_only.iter().filter(|f| {
                let name = f.path.rsplit('/').next().unwrap_or(&f.path);
                sci_resolve::is_manifest(name) || files::text(&self.root.join(&f.path)).is_ok_and(|t| !files::minified(&t))
            }).cloned())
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
