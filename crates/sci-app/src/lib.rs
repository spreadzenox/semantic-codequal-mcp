//! The tools of sci. Each takes JSON and gives JSON short enough to be read
//! by an agent: what exists, where, how sure, and what to do about it.
pub mod audit;
pub mod checker;
pub mod clean;
pub mod explain;
mod fix;
mod here;
pub mod init;
pub mod libraries;
pub mod list;
mod made;
pub mod measured;
mod ran;
pub mod rules;
mod slow;
pub mod slow_list;
mod sorting;
mod tools;
mod trial;
mod unused;
pub mod wide;

use sci_engine::calls::{Called, Calls, Loose};
use sci_engine::reuse::Candidate;
use sci_engine::{Engine, Functions, State, Turn};
use sci_libs::Libraries;
use sci_uast::Lang;
use sci_mcp::{Failure, Host, PromptInfo, ToolInfo};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

pub use fix::{asked_values, fix, fix_within};
pub use slow::{against, ran, slow, slow_pairs};
pub use tools::Tool;
pub use unused::trim;

/// Pairs announced below this chance are left out unless asked for.
pub const LEAST: f32 = sci_engine::reuse::SURE;
pub use tools::ALERT;

#[derive(Clone)]
pub struct App {
    engine: Arc<Engine>,
    /// The folder where one stands, from the top: `web/`, or nothing.
    prefix: String,
    ready: Arc<Mutex<Option<Arc<Ready>>>>,
    libraries: Arc<Mutex<Option<(Instant, Arc<Libraries>)>>>,
    /// Where the indexes of packages go; `None` for their usual place.
    shelves: Option<PathBuf>,
    /// How long a question waits for files that changed.
    patience: Option<Duration>,
    /// Something was left for [`App::finish`].
    behind: Arc<AtomicBool>,
    /// The last `check`, or the one being done.
    last: Arc<Mutex<Option<Checked>>>,
}

/// An answer of `check` and what it is the answer to.
struct Checked {
    ready: Weak<Ready>,
    /// The commit and the files that changed since, and the least chance told.
    of: (String, u32),
    /// Who comes while it is done waits for it.
    answer: Arc<OnceLock<Result<Value, String>>>,
}

/// How often a server looks whether something was written, at most, and the share of its time that it may take.
const ROUND: Duration = Duration::from_millis(300);
const SHARE: u32 = 10;
/// How seldom it looks when nothing happens.
const REST: Duration = Duration::from_secs(3);

/// How long a search waits while the project is read for the first time, and how long it then
/// looks at what is already kept.
const FIRST: Duration = Duration::from_millis(1500);
const LOOK: Duration = Duration::from_millis(500);
/// A process that was stopped, and reads no more, must not stop the others for ever.
const LONGEST: Duration = Duration::from_secs(120);

/// The project as last read.
pub struct Ready {
    pub state: State,
    pub functions: Functions,
    /// Where the calls go, for the languages last asked about.
    calls: Mutex<Vec<(Lang, Calls)>>,
}

/// Functions, those of libraries included, whose calls a server keeps next to
/// those of one more language: about 200 MB.
const KEPT: usize = 40_000;

impl Ready {
    /// The functions and classes of that name with their callers, and the calls by
    /// that name that nothing could be found for. One language
    /// after the other, with the languages that bridge to it: all of them
    /// together would not fit in memory.
    pub fn callers(&self, engine: &Engine, name: &str, path: Option<&str>) -> (Vec<Called>, Vec<Loose>) {
        let mut kept = self.calls.lock().unwrap_or_else(|e| e.into_inner());
        let (mut out, mut loose) = (Vec::new(), Vec::new());
        // A graph also holds the languages that bridge to this one: only
        // its own definitions are taken from it, so none is told twice.
        let langs: HashMap<&str, Lang> = self.functions.files.iter().map(|(path, outline)| (path.as_str(), outline.lang)).collect();
        for lang in engine.languages_of(&self.state, name, path) {
            let at = kept.iter().position(|k| k.0 == lang).unwrap_or_else(|| {
                // The old ones go first: with the new one they would be the peak.
                while kept.iter().flat_map(|k| &k.1.project.units).map(|u| u.functions.len()).sum::<usize>() > KEPT {
                    kept.remove(0);
                }
                kept.push((lang, engine.calls_in(&self.state, lang)));
                kept.len() - 1
            });
            out.extend(kept[at].1.of(name, path).into_iter().filter(|f| langs.get(f.path.as_str()).is_none_or(|l| l.family() == lang)));
            loose.extend(kept[at].1.loose(engine.root(), name));
        }
        let mut seen_loose: HashSet<(String, String, u32)> = HashSet::new();
        loose.retain(|l| seen_loose.insert((l.path.clone(), l.name.clone(), l.at)));
        // A definition is named by the line of its name, not of an annotation above it.
        let mut texts: HashMap<String, String> = HashMap::new();
        for called in &mut out {
            let Some((_, outline)) = self.functions.files.iter().find(|(p, _)| p == &called.path) else { continue };
            let Some(f) = outline.functions.iter().find(|f| f.start == called.at && called.name.rsplit(['.', ':', '#']).next() == Some(f.name.as_str())) else { continue };
            let Some(after) = f.anchor().checked_sub(2) else { continue };
            let text = texts.entry(called.path.clone()).or_insert_with(|| sci_engine::files::text(&engine.root().join(&called.path)).unwrap_or_default());
            if let Some((at, _)) = text.match_indices('\n').nth(after as usize) {
                called.at = (at + 1) as u32;
            }
        }
        let files = self.state.files.iter().chain(&self.state.calls_only);
        let order: HashMap<&str, usize> = files.enumerate().map(|(i, f)| (f.path.as_str(), i)).collect();
        out.sort_by_key(|c| order.get(c.path.as_str()));
        loose.sort_by_key(|c| (order.get(c.path.as_str()), c.at));
        (out, loose)
    }
}

impl App {
    /// The project that holds `root`, seen from there. `cache`: where the index
    /// goes; `None` for its usual place. A home, or a whole disk, is refused: see [`wide::refused`].
    pub fn open(root: &Path, cache: Option<&Path>) -> io::Result<Self> {
        match wide::refused(root) {
            Some(why) => Err(io::Error::other(why)),
            None => Self::open_anyway(root, cache),
        }
    }

    /// The same of any folder.
    pub fn open_anyway(root: &Path, cache: Option<&Path>) -> io::Result<Self> {
        let (root, prefix) = here::around(root)?;
        Ok(Self {
            engine: Arc::new(Engine::open(&root, cache)?),
            prefix,
            ready: Arc::default(),
            libraries: Arc::default(),
            shelves: cache.map(|c| c.join("libraries")),
            patience: None,
            behind: Arc::default(),
            last: Arc::default(),
        })
    }

    /// Answer within about `patience`, from the files as last read when some
    /// changed too much to be read again by then.
    pub fn patient(mut self, patience: Duration) -> Self {
        self.patience = Some(patience);
        self
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// The project as it is now: only what changed is read again.
    pub fn ready(&self, tell: impl Fn(usize, usize) + Sync) -> io::Result<Arc<Ready>> {
        self.ready_in(self.patience, tell)
    }

    /// The same for a search, that a part of the project can answer: it does not wait for the
    /// first reading of it. What is not read yet is said to be.
    pub fn ready_in_part(&self) -> io::Result<Arc<Ready>> {
        self.ready_in(self.patience.map(|p| p.min(FIRST)), |_, _| {})
    }

    /// `first`: how long to wait for another process, or [`App::warm`], that reads the project for the first time.
    fn ready_in(&self, first: Option<Duration>, tell: impl Fn(usize, usize) + Sync) -> io::Result<Arc<Ready>> {
        let start = Instant::now();
        let turn = self.engine.first().then(|| self.engine.turn(Some(start + first.unwrap_or(LONGEST))));
        let mut slot = self.ready.lock().unwrap_or_else(|e| e.into_inner());
        let state = match turn {
            Some(Turn::Taken) if self.patience.is_some() => self.engine.refresh_kept(Instant::now() + LOOK)?,
            _ => self.engine.refresh_until(self.patience.map(|p| start + p), tell)?,
        };
        if let Some(ready) = slot.as_ref().filter(|r| r.state.same(&state)) {
            return Ok(ready.clone());
        }
        let functions = self.engine.functions(&state);
        let ready = Arc::new(Ready {
            state,
            functions,
            calls: Mutex::default(),
        });
        *slot = Some(ready.clone());
        Ok(ready)
    }

    /// The project for a writer who waits: `None` when it was never read to the end, or changed so much
    /// that it is to be read again. [`App::finish`] then does it.
    pub fn at_hand(&self) -> Option<Arc<Ready>> {
        if self.engine.first() {
            return match self.engine.turn(Some(Instant::now())) {
                // Nothing is ever kept there.
                Turn::Nowhere => self.ready(|_, _| {}).ok(),
                Turn::Taken => None,
                Turn::Ours(_) => {
                    self.behind.store(true, Ordering::Relaxed);
                    None
                }
            };
        }
        let state = self.engine.refresh_until(self.patience.map(|p| Instant::now() + p), |_, _| {}).ok()?;
        let Some(functions) = self.engine.at_hand(&state) else {
            self.behind.store(true, Ordering::Relaxed);
            return None;
        };
        let ready = Arc::new(Ready { state, functions, calls: Mutex::default() });
        *self.ready.lock().unwrap_or_else(|e| e.into_inner()) = Some(ready.clone());
        Some(ready)
    }

    /// Read the project and its libraries before anything is asked: for a server that just began.
    pub fn warm(&self) {
        let read = || -> io::Result<()> {
            let turn = self.engine.first().then(|| self.engine.turn(None));
            let state = self.engine.refresh(|_, _| {})?;
            let functions = self.engine.functions(&state);
            drop(turn);
            let ready = Arc::new(Ready { state, functions, calls: Mutex::default() });
            // A question that came meanwhile may know more.
            let ready = self.ready.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(ready).clone();
            self.libraries(&ready, Duration::MAX);
            Ok(())
        };
        // Nothing depends on it: a question reads what is missing.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read));
    }

    /// What `check` says of the functions written since `base`. The same question about the same files has the same
    /// answer: it is not looked for twice.
    pub(crate) fn checked(&self, ready: &Arc<Ready>, base: &str, least: f32) -> io::Result<Value> {
        let of = (self.engine.stamp(base)?, least.to_bits());
        let answer = {
            let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
            match last.as_ref().filter(|l| l.ready.as_ptr() == Arc::as_ptr(ready) && l.of == of) {
                Some(known) => known.answer.clone(),
                None => last.insert(Checked { ready: Arc::downgrade(ready), of, answer: Arc::default() }).answer.clone(),
            }
        };
        let said = answer.get_or_init(|| tools::check(self, ready, base, least).map_err(|e| e.to_string())).clone();
        // What was missing may be had the next time.
        if said.as_ref().map_or(true, |v| v.get("not_compared").is_some()) {
            *self.last.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
        said.map_err(io::Error::other)
    }

    /// For a server: each time something is written, look for the answer of `check`. The agent asks for it two seconds
    /// after its last edit: what the ones before it brought is known by then. Ends with the process.
    pub fn attend(&self) {
        let first = self.ready(|_, _| {}).map_or_else(|_| Weak::new(), |r| Arc::downgrade(&r));
        let (mut seen, mut rest) = (first, ROUND);
        loop {
            std::thread::sleep(rest);
            let start = Instant::now();
            let Ok(now) = self.ready(|_, _| {}) else { continue };
            let least = ROUND.max(start.elapsed() * SHARE);
            if seen.as_ptr() != Arc::as_ptr(&now) {
                (seen, rest) = (Arc::downgrade(&now), least);
                let check = || self.checked(&now, &self.engine.since("HEAD")?, tools::least());
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(check));
                continue;
            }
            rest = (rest + rest / 8).clamp(least, REST.max(least));
        }
    }

    /// Read what the last answer had no time for, in a process of its own that
    /// ends with it: this one is about to.
    pub fn finish(&self) {
        let files = self.ready.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|r| !r.state.late.is_empty());
        let late = files || self.behind.load(Ordering::Relaxed) || self.libraries.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|l| l.1.late);
        let mark = self.engine.cache().join("finishing");
        let recent = || std::fs::metadata(&mark).ok()?.modified().ok()?.elapsed().ok();
        if !late || recent().is_some_and(|t| t < Duration::from_secs(60)) || std::fs::write(&mark, "").is_err() {
            return;
        }
        read_behind(self.engine.root());
    }

    /// The first `most` lines of an existing function.
    pub fn source(&self, c: &Candidate, most: usize) -> String {
        self.lines_of(&c.path, c.lines, most)
    }

    pub fn lines_of(&self, path: &str, lines: (u32, u32), most: usize) -> String {
        let text = sci_engine::files::read(&self.engine.root().join(path)).unwrap_or_default();
        let (from, to) = (lines.0.max(1) as usize - 1, lines.1 as usize);
        String::from_utf8_lossy(&sci_engine::files::spaced(&text))
            .lines()
            .skip(from)
            .take(to.saturating_sub(from).min(most))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Why the file `from` cannot call this function as it stands: see [`explain::kept`].
    pub fn kept(&self, from: &str, path: &str, name: &str, lines: (u32, u32)) -> Option<&'static str> {
        let file = sci_engine::files::text(&self.engine.root().join(path)).ok()?;
        explain::kept(from, path, name, &self.lines_of(path, lines, 30), &file)
    }

    /// The same, with the head of the function in `from` said: a Swift target
    /// that cannot use it may still be called from it, or neither may see the other.
    pub fn away(&self, from: &str, path: &str, name: &str, lines: (u32, u32), new_head: &str) -> Option<explain::Away> {
        if from == path {
            return None;
        }
        let source = self.lines_of(path, lines, 30);
        if let Some(away) = explain::swift_away(self.engine.root(), from, new_head, path, &source) {
            return Some(away);
        }
        let file = sci_engine::files::text(&self.engine.root().join(path)).ok()?;
        explain::kept(from, path, name, &source, &file).map(explain::Away::Word)
    }

    pub fn run(&self, tool: Tool, input: Value) -> Result<Value, Failure> {
        let mut answer = tools::run(self, tool, input)?;
        if let Some(warning) = trial::left(self) {
            answer["warning"] = warning.into();
        }
        self.from_here(&mut answer);
        Ok(answer)
    }
}

/// Read the project at `root` in a process of its own, that ends once it is done.
pub fn read_behind(root: &Path) {
    if let Ok(sci) = std::env::current_exe() {
        let mut command = std::process::Command::new(sci);
        // What is read behind was opened before.
        command.arg("--repo").arg(root).args(["--anyway", "index"]).process_group(0);
        let nothing = std::process::Stdio::null;
        let _ = command.stdin(nothing()).stdout(nothing()).stderr(nothing()).spawn();
    }
}

/// Said in place of an answer when sci itself is wrong.
const FAILED: &str = "sci failed on this one; go on without it";

impl Host for App {
    fn tools(&self) -> Vec<ToolInfo> {
        Tool::ALL.into_iter().map(Tool::info).collect()
    }

    fn instructions(&self) -> String {
        "Before writing a function, call find_existing_implementation with your draft or a \
         sentence: this project may already have it. After your edits, call check_diff and \
         reuse what it reports instead of keeping a second copy. Before you end a change that adds \
         code, call check_diff once more with `list`: it lists, without judging, what in the change \
         may be written elsewhere too. Open both places of what may matter, write it once where a \
         maintainer would want it, and leave the rest. Then look for what is slow in the functions \
         you touched: work that grows faster than the data it is given, a request, a query or a file \
         read for each element, the same thing worked out again and again. Repair what is worth it, \
         without changing what it does, its order nor its errors."
            .into()
    }

    fn prompts(&self) -> Vec<PromptInfo> {
        clean::prompts()
    }

    fn prompt(&self, name: &str, arguments: Value) -> Result<String, Failure> {
        let run = std::panic::AssertUnwindSafe(|| clean::prompt(self, name, &arguments));
        std::panic::catch_unwind(run).unwrap_or_else(|_| Err(Failure::Tool(FAILED.into())))
    }

    fn call(&self, tool: &str, input: Value, _: Arc<AtomicBool>) -> Result<Value, Failure> {
        let tool = Tool::parse(tool).ok_or_else(|| Failure::Invocation("unknown tool".into()))?;
        let run = std::panic::AssertUnwindSafe(|| self.run(tool, input));
        std::panic::catch_unwind(run).unwrap_or_else(|_| Err(Failure::Tool(FAILED.into())))
    }
}
