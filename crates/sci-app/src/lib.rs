//! The tools of sci. Each takes JSON and gives JSON short enough to be read
//! by an agent: what exists, where, how sure, and what to do about it.
pub mod explain;
mod fix;
pub mod libraries;
mod slow;
mod tools;

use sci_engine::calls::{Called, Calls};
use sci_engine::reuse::Candidate;
use sci_engine::{Engine, Functions, State};
use sci_libs::Libraries;
use sci_uast::Lang;
use sci_mcp::{Failure, Host, ToolInfo};
use serde_json::Value;
use std::collections::HashMap;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub use fix::fix;
pub use slow::slow;
pub use tools::Tool;

/// Pairs announced below this chance are left out unless asked for.
pub const LEAST: f32 = sci_engine::reuse::SURE;

#[derive(Clone)]
pub struct App {
    engine: Arc<Engine>,
    ready: Arc<Mutex<Option<Arc<Ready>>>>,
    libraries: Arc<Mutex<Option<(Instant, Arc<Libraries>)>>>,
    /// Where the indexes of packages go; `None` for their usual place.
    shelves: Option<PathBuf>,
    /// How long a question waits for files that changed.
    patience: Option<Duration>,
}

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
    /// The functions and classes of that name with their callers. One language
    /// after the other: nothing calls from one to another, and all of them
    /// together would not fit in memory.
    pub fn callers(&self, engine: &Engine, name: &str, path: Option<&str>) -> Vec<Called> {
        let mut kept = self.calls.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::new();
        for lang in engine.languages_of(&self.state, name, path) {
            let at = kept.iter().position(|k| k.0 == lang).unwrap_or_else(|| {
                // The old ones go first: with the new one they would be the peak.
                while kept.iter().flat_map(|k| &k.1.project.units).map(|u| u.functions.len()).sum::<usize>() > KEPT {
                    kept.remove(0);
                }
                kept.push((lang, engine.calls_in(&self.state, lang)));
                kept.len() - 1
            });
            out.extend(kept[at].1.of(name, path));
        }
        let files = self.state.files.iter().chain(&self.state.calls_only);
        let order: HashMap<&str, usize> = files.enumerate().map(|(i, f)| (f.path.as_str(), i)).collect();
        out.sort_by_key(|c| order.get(c.path.as_str()));
        out
    }
}

impl App {
    /// `cache`: where the index goes; `None` for its usual place.
    pub fn open(root: &Path, cache: Option<&Path>) -> io::Result<Self> {
        Ok(Self {
            engine: Arc::new(Engine::open(root, cache)?),
            ready: Arc::default(),
            libraries: Arc::default(),
            shelves: cache.map(|c| c.join("libraries")),
            patience: None,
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
        let mut slot = self.ready.lock().unwrap_or_else(|e| e.into_inner());
        let until = self.patience.map(|p| Instant::now() + p);
        let state = self.engine.refresh_until(until, tell)?;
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

    /// Read what the last answer had no time for, in a process of its own that
    /// ends with it: this one is about to.
    pub fn finish(&self) {
        let files = self.ready.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|r| !r.state.late.is_empty());
        let late = files || self.libraries.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|l| l.1.late);
        let mark = self.engine.cache().join("finishing");
        let recent = || std::fs::metadata(&mark).ok()?.modified().ok()?.elapsed().ok();
        if !late || recent().is_some_and(|t| t < Duration::from_secs(60)) || std::fs::write(&mark, "").is_err() {
            return;
        }
        if let Ok(sci) = std::env::current_exe() {
            let mut command = std::process::Command::new(sci);
            command.arg("--repo").arg(self.engine.root()).arg("index").process_group(0);
            let nothing = std::process::Stdio::null;
            let _ = command.stdin(nothing()).stdout(nothing()).stderr(nothing()).spawn();
        }
    }

    /// The first `most` lines of an existing function.
    pub fn source(&self, c: &Candidate, most: usize) -> String {
        self.lines_of(&c.path, c.lines, most)
    }

    pub fn lines_of(&self, path: &str, lines: (u32, u32), most: usize) -> String {
        let text = sci_engine::files::read(&self.engine.root().join(path)).unwrap_or_default();
        let (from, to) = (lines.0.max(1) as usize - 1, lines.1 as usize);
        String::from_utf8_lossy(&text)
            .lines()
            .skip(from)
            .take(to.saturating_sub(from).min(most))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn run(&self, tool: Tool, input: Value) -> Result<Value, Failure> {
        tools::run(self, tool, input)
    }
}

impl Host for App {
    fn tools(&self) -> Vec<ToolInfo> {
        Tool::ALL.into_iter().map(Tool::info).collect()
    }

    fn instructions(&self) -> String {
        "Before writing a function, call find_existing_implementation with your draft or a \
         sentence: this project may already have it. After your edits, call check_diff and \
         reuse what it reports instead of keeping a second copy."
            .into()
    }

    fn call(&self, tool: &str, input: Value, _: Arc<AtomicBool>) -> Result<Value, Failure> {
        let tool = Tool::parse(tool).ok_or_else(|| Failure::Invocation("unknown tool".into()))?;
        let run = std::panic::AssertUnwindSafe(|| self.run(tool, input));
        std::panic::catch_unwind(run).unwrap_or_else(|_| Err(Failure::Tool("sci failed on this one; go on without it".into())))
    }
}
