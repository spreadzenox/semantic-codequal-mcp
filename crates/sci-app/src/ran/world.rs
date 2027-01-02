//! Runs the command of the user, as it is or with ten times the rows.
use super::Trace;
use serde_json::{json, Value};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Python loads a module of this name before anything else.
const TRACE: &str = include_str!("trace.py");
const GROW: &str = include_str!("grow.py");
/// Bytes of the databases put back after the second run; with more, there is none.
const KEPT: u64 = 300_000_000;

pub struct World<'a> {
    pub root: PathBuf,
    command: &'a [String],
    /// Where the command runs, and what it imports first.
    folder: PathBuf,
    first: Vec<PathBuf>,
    out: PathBuf,
}

#[derive(Default)]
pub struct Ran {
    pub traces: Vec<Trace>,
    pub end: String,
    /// What the command ended with when it failed: its code, or 128 and the
    /// signal, as a shell says it.
    pub failed: Option<i32>,
    /// Why there was no second run.
    pub why: &'static str,
    pub took: Duration,
    /// The databases that the command made itself.
    pub born: Vec<PathBuf>,
}

impl Ran {
    pub fn told(&self) -> Value {
        let sum = |f: fn(&super::Total) -> u64| self.traces.iter().map(|t| f(&t.total)).sum::<u64>();
        let fault = self.traces.iter().map(|t| &t.total.fault).find(|f| !f.is_empty());
        json!({"failed": self.failed, "fault": fault, "end": self.end, "programs": self.traces.len(), "units": sum(|t| t.units), "statements": sum(|t| t.statements), "unblamed": sum(|t| t.unblamed), "faults": sum(|t| t.faults), "copied": sum(|t| t.copied), "ms": self.traces.iter().map(|t| t.total.ms).sum::<f64>().round()})
    }
}

impl<'a> World<'a> {
    pub fn new(root: &Path, command: &'a [String]) -> io::Result<World<'a>> {
        if command.is_empty() {
            return Err(io::Error::other("--run needs a command"));
        }
        // From where one stands, or from the project named with `--repo`.
        let here = std::env::current_dir()?.canonicalize()?;
        let folder = if here.starts_with(root) { here } else { root.to_owned() };
        Ok(World { root: root.to_owned(), command, folder, first: Vec::new(), out: scratch()? })
    }

    /// The same command on another copy of the project.
    pub fn at(&self, root: PathBuf) -> io::Result<World<'a>> {
        let folder = self.folder.strip_prefix(&self.root).map_or_else(|_| root.clone(), |f| root.join(f));
        // What is installed for the project may be a link to its files as they are now.
        let first = [root.join("src"), root.clone()].into_iter().filter(|p| p.is_dir()).collect();
        Ok(World { root, command: self.command, folder, first, out: scratch()? })
    }

    pub fn run(&self) -> io::Result<Ran> {
        self.start(&[], None)
    }

    /// Once more, with ten times the rows of `tables`: it begins as the first
    /// run did, without the databases it made, and leaves them as that did.
    pub fn run_with(&self, tables: &[String], before: &Ran, seen: &[Trace]) -> io::Result<Ran> {
        std::fs::write(self.out.join("learnt.json"), serde_json::to_vec(&super::learnt(seen))?)?;
        let parts = |p: &PathBuf| ["", "-wal", "-shm", "-journal"].map(|end| PathBuf::from(format!("{}{end}", p.display())));
        let files: Vec<PathBuf> = before.born.iter().flat_map(parts).filter(|p| p.is_file()).collect();
        if files.iter().filter_map(|p| p.metadata().ok()).map(|m| m.len()).sum::<u64>() > KEPT {
            return Ok(Ran { why: "the databases that it makes are over 300 MB", ..Ran::default() });
        }
        let kept = self.out.join("kept");
        std::fs::create_dir_all(&kept)?;
        for (n, p) in files.iter().enumerate() {
            std::fs::copy(p, kept.join(n.to_string()))?;
            std::fs::remove_file(p)?;
        }
        let ran = self.start(tables, Some(before));
        for p in before.born.iter().flat_map(parts).filter(|p| p.is_file()) {
            std::fs::remove_file(p)?;
        }
        // A folder that the tests themselves threw away is not made again.
        for (n, p) in files.iter().enumerate().filter(|(_, p)| p.parent().is_some_and(Path::is_dir)) {
            std::fs::copy(kept.join(n.to_string()), p)?;
        }
        ran
    }

    fn start(&self, tables: &[String], before: Option<&Ran>) -> io::Result<Ran> {
        let out = self.out.join(if before.is_some() { "more" } else { "plain" });
        let code = self.out.join("python");
        std::fs::create_dir_all(&code)?;
        std::fs::create_dir_all(&out)?;
        std::fs::write(code.join("sitecustomize.py"), TRACE)?;
        std::fs::write(code.join("sci_grow.py"), GROW)?;
        let mut paths = vec![code];
        paths.extend(self.first.iter().cloned());
        paths.extend(std::env::var_os("PYTHONPATH").iter().flat_map(std::env::split_paths));
        // One word with spaces is a line for the shell.
        let mut c = match self.command {
            [line] if line.contains(' ') => {
                let mut c = Command::new("sh");
                c.args(["-c", line]);
                c
            }
            words => {
                let mut c = Command::new(&words[0]);
                c.args(&words[1..]);
                c
            }
        };
        c.current_dir(&self.folder).env("PYTHONPATH", std::env::join_paths(paths).map_err(io::Error::other)?).env("SCI_ROOT", &self.root).env("SCI_TRACE", &out);
        if let Some(before) = before {
            c.env("SCI_GROW", json!(tables).to_string());
            // Thousands of tests make thousands of databases: too long for a variable.
            std::fs::write(self.out.join("born.json"), serde_json::to_vec(&before.born)?)?;
            c.env("SCI_BORN", self.out.join("born.json"));
            // Two versions draw the same numbers.
            c.env("SCI_LEARNT", self.out.join("learnt.json")).env("SCI_SEED", "0").env("PYTHONHASHSEED", "0");
        }
        // What the command prints does not mix with the answer.
        c.stdout(Stdio::from(io::stderr()));
        let (began, mut child) = (Instant::now(), c.spawn().map_err(|e| io::Error::other(format!("{}: {e}", self.command[0])))?);
        let (end, failed) = match before {
            None => said(child.wait()?),
            // More rows can keep a program busy for ever.
            Some(b) => wait(&mut child, b.took * 4 + Duration::from_secs(60))?,
        };
        let took = began.elapsed();
        let mut files: Vec<PathBuf> = std::fs::read_dir(&out)?.flatten().map(|e| e.path()).collect();
        files.sort();
        let read = |end: &str| files.iter().filter(|p| p.extension().is_some_and(|e| e == end)).filter_map(|p| std::fs::read(p).ok()).collect::<Vec<_>>();
        let traces = read("json").iter().filter_map(|b| serde_json::from_slice(b).ok()).collect();
        let born = read("base").iter().filter_map(|b| serde_json::from_slice::<(PathBuf, bool)>(b).ok()).filter(|b| !b.1).map(|b| b.0).collect();
        Ok(Ran { traces, end, failed, took, born, why: "" })
    }
}

impl Drop for World<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.out);
    }
}

/// A folder of its own for each run: two containers that share `/tmp` can both
/// have a process of this number, so one that is there is never taken.
pub fn scratch() -> io::Result<PathBuf> {
    static TURN: AtomicU32 = AtomicU32::new(0);
    std::fs::create_dir_all(std::env::temp_dir())?;
    loop {
        let out = std::env::temp_dir().join(format!("sci-run-{}-{}", std::process::id(), TURN.fetch_add(1, Ordering::Relaxed)));
        match std::fs::create_dir(&out) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            done => return done.map(|()| out),
        }
    }
}

fn said(end: ExitStatus) -> (String, Option<i32>) {
    #[cfg(unix)]
    let signal = std::os::unix::process::ExitStatusExt::signal(&end).map(|s| 128 + s);
    #[cfg(not(unix))]
    let signal = None;
    (end.to_string(), (!end.success()).then(|| end.code().or(signal).unwrap_or(1)))
}

fn wait(child: &mut std::process::Child, most: Duration) -> io::Result<(String, Option<i32>)> {
    let began = Instant::now();
    loop {
        if let Some(end) = child.try_wait()? {
            return Ok(said(end));
        }
        if began.elapsed() > most {
            child.kill()?;
            child.wait()?;
            return Ok(("stopped, it took too long".into(), None));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    /// Another program may have made the folder that comes next.
    #[test]
    fn a_folder_that_is_there_is_not_taken() {
        let first = super::scratch().unwrap();
        let name = first.file_name().unwrap().to_str().unwrap();
        let (start, turn) = name.rsplit_once('-').unwrap();
        let theirs: Vec<_> = (1..=3).map(|n| first.with_file_name(format!("{start}-{}", turn.parse::<u32>().unwrap() + n))).collect();
        let made: Vec<_> = theirs.iter().filter(|p| std::fs::create_dir(p).is_ok()).collect();
        let ours = super::scratch().unwrap();
        assert!(made.iter().all(|p| **p != ours), "{ours:?}");
        for p in made.into_iter().chain([&first, &ours]) {
            std::fs::remove_dir(p).unwrap();
        }
    }
}
