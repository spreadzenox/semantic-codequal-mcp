//! A correction on trial: what it replaced is kept on disk until it is accepted,
//! so that no interruption, a killed process included, leaves unsaid what
//! nothing has judged.
use crate::App;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// What each file holds, or that it is not there.
pub type Files = Vec<(PathBuf, Option<String>)>;

#[derive(Serialize, Deserialize)]
struct Held {
    old: Files,
    new: Files,
}

/// What sci wrote and nobody has committed, by path, with a hash of it. The file held then what the last commit
/// does, or what sci had written: `git checkout` gives it back.
#[derive(Default, Serialize, Deserialize)]
struct Written {
    /// The commit it was written over.
    head: String,
    files: BTreeMap<PathBuf, String>,
}

fn head(app: &App) -> String {
    sci_engine::files::git(app.engine().root(), &["rev-parse", "HEAD"]).map_or(String::new(), |h| String::from_utf8_lossy(&h).trim().to_owned())
}

/// Nothing when there is no commit, or another one since.
fn written(app: &App) -> Written {
    let now = head(app);
    let known: Option<Written> = std::fs::read(app.engine().own().join(WRITTEN)).ok().and_then(|b| serde_json::from_slice(&b).ok());
    known.filter(|w| !now.is_empty() && w.head == now).unwrap_or_else(|| Written { head: now, ..Written::default() })
}

const WRITTEN: &str = "written.json";

fn hash(text: &[u8]) -> String {
    blake3::hash(text).to_hex().to_string()
}

/// Files with changes that are not committed, but for those that hold what sci wrote and nothing else.
pub fn not_ours(app: &App) -> io::Result<HashSet<String>> {
    let (mut all, ours) = (crate::fix::unsaved(app)?, written(app));
    all.retain(|path| {
        let at = app.engine().root().join(path);
        !ours.files.get(&at).is_some_and(|h| std::fs::read(&at).is_ok_and(|text| hash(&text) == *h))
    });
    Ok(all)
}

pub struct Trial {
    /// Where `Held` is written before any file is.
    note: PathBuf,
    written: Mutex<Written>,
    held: Arc<Mutex<Option<Held>>>,
    /// The system releases it when this process ends, however it does.
    _alone: Alone,
}

fn put(files: &Files) -> io::Result<()> {
    files.iter().try_for_each(|(at, text)| {
        match text {
            Some(text) => std::fs::write(at, text),
            None if at.exists() => std::fs::remove_file(at),
            None => Ok(()),
        }
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", at.display())))
    })
}

/// Can this file, or this folder, be written? Nothing is changed to know it.
fn writable(at: &Path) -> io::Result<()> {
    let named = |e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", at.display()));
    let meta = std::fs::metadata(at).map_err(named)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o222 == 0 {
            return Err(named(io::Error::from(io::ErrorKind::PermissionDenied)));
        }
    }
    if meta.is_dir() {
        return Ok(());
    }
    OpenOptions::new().write(true).open(at).map_err(named)?;
    Ok(())
}

fn undo(held: &Held, note: &Path) -> io::Result<()> {
    put(&held.old)?;
    std::fs::remove_file(note)
}

fn names(app: &App, files: &Files) -> String {
    let name = |at: &PathBuf| at.strip_prefix(app.engine().root()).unwrap_or(at).to_string_lossy().into_owned();
    files.iter().map(|(at, _)| name(at)).collect::<Vec<_>>().join(", ")
}

fn alone(app: &App) -> io::Result<Option<Alone>> {
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(app.engine().own().join("trial.lock"))?;
    Ok(file.try_lock().is_ok().then_some(Alone(file)))
}

/// The lock, given back at once. Closing the file is not enough: a process that
/// another thread is starting holds it open too until it runs its own program.
struct Alone(File);

impl Drop for Alone {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// How long a lock may outlive who held it: a program started at the same moment
/// has a copy of everything open here until it becomes another, and a command that
/// only looks at the note holds it too.
const LINGERS: Duration = Duration::from_secs(2);

fn alone_soon(app: &App) -> io::Result<Option<Alone>> {
    let start = Instant::now();
    loop {
        match alone(app)? {
            None if start.elapsed() < LINGERS => std::thread::sleep(Duration::from_millis(20)),
            got => return Ok(got),
        }
    }
}

/// The note a process that died left, when its files still hold what it wrote:
/// one that a person has changed or committed since is theirs.
fn found(app: &App, unsaved: impl Fn(&Path) -> bool) -> Option<(PathBuf, Held)> {
    let note = app.engine().own().join("trial.json");
    let held: Held = serde_json::from_slice(&std::fs::read(&note).ok()?).ok()?;
    let _lock = alone(app).ok()??;
    let is = |(at, text): &(PathBuf, Option<String>)| std::fs::read_to_string(at).ok() == *text;
    if held.new.iter().all(|f| is(f) || held.old.contains(&(f.0.clone(), std::fs::read_to_string(&f.0).ok()))) && held.new.iter().any(|f| is(f) && unsaved(&f.0)) {
        return Some((note, held));
    }
    let _ = std::fs::remove_file(note);
    None
}

/// Said by every command until the change is taken back, or made one's own.
pub fn left(app: &App) -> Option<String> {
    let (_, held) = found(app, |at| crate::fix::unsaved(app).is_ok_and(|all| all.iter().any(|p| app.engine().root().join(p) == *at)))?;
    Some(format!("`sci fix --apply` was stopped before its change in {} was judged: run it again to take the change back, or commit it", names(app, &held.new)))
}

/// Take back what a process that died left; says what it did.
pub fn take_back(app: &App) -> io::Result<Option<String>> {
    if left(app).is_none() {
        return Ok(None);
    }
    let Some((note, held)) = found(app, |_| true) else { return Ok(None) };
    undo(&held, &note)?;
    Ok(Some(format!("an earlier `sci fix --apply` was stopped before its change was judged: {} put back as before it", names(app, &held.new))))
}

impl Trial {
    /// From here on an interruption takes back what is on trial.
    pub fn new(app: &App) -> io::Result<Self> {
        let _alone = alone_soon(app)?.ok_or_else(|| io::Error::other("another `sci fix --apply` is running here"))?;
        let out = Self { note: app.engine().own().join("trial.json"), written: Mutex::new(written(app)), held: Arc::default(), _alone };
        let (held, note) = (out.held.clone(), out.note.clone());
        let wait = tokio::runtime::Builder::new_current_thread().enable_io().build()?;
        std::thread::spawn(move || {
            let Ok(signal) = wait.block_on(stopped()) else { return };
            // Never given back: nothing else is to be written.
            let held = held.lock().unwrap_or_else(|e| e.into_inner());
            match held.as_ref().map(|held| undo(held, &note)) {
                None => eprintln!("stopped"),
                Some(Ok(())) => eprintln!("stopped: the correction that was not judged yet is taken back"),
                Some(Err(why)) => eprintln!("stopped, and the correction that was not judged yet could not be taken back: {why}"),
            }
            std::process::exit(128 + signal);
        });
        Ok(out)
    }

    fn held(&self) -> MutexGuard<'_, Option<Held>> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Write files; all of them, or none.
    pub fn write(&self, old: Files, new: Files) -> io::Result<()> {
        // Every file first: one that cannot be written stops all of them.
        for (at, text) in &new {
            match text {
                Some(_) if at.exists() => writable(at)?,
                Some(_) => match at.parent() {
                    Some(dir) => writable(dir)?,
                    None => writable(at)?,
                },
                None => match at.parent() {
                    Some(dir) => writable(dir)?,
                    None => writable(at)?,
                },
            }
        }
        let mut slot = self.held();
        let held = Held { old, new };
        // Beside it first: half of a note would be none.
        let half = self.note.with_extension("half");
        std::fs::write(&half, serde_json::to_vec(&held)?)?;
        std::fs::rename(half, &self.note)?;
        if let Err(why) = put(&held.new) {
            undo(&held, &self.note)?;
            return Err(why);
        }
        *slot = Some(held);
        Ok(())
    }

    pub fn accept(&self) -> io::Result<()> {
        let Some(held) = self.held().take() else { return Ok(()) };
        std::fs::remove_file(&self.note)?;
        let mut ours = self.written.lock().unwrap_or_else(|e| e.into_inner());
        ours.files.extend(held.new.into_iter().filter_map(|(at, text)| Some((at, hash(text?.as_bytes())))));
        std::fs::write(self.note.with_file_name(WRITTEN), serde_json::to_vec(&*ours)?)
    }

    pub fn refuse(&self) -> io::Result<()> {
        self.held().take().map_or(Ok(()), |held| undo(&held, &self.note))
    }
}

/// The number of the first signal that asks this process to end.
async fn stopped() -> io::Result<i32> {
    use tokio::signal::unix::{signal, SignalKind};
    let (mut int, mut term, mut hup) = (signal(SignalKind::interrupt())?, signal(SignalKind::terminate())?, signal(SignalKind::hangup())?);
    tokio::select! {
        _ = int.recv() => Ok(2),
        _ = term.recv() => Ok(15),
        _ = hup.recv() => Ok(1),
    }
}

#[cfg(test)]
mod tests {
    use super::{alone, Duration, Trial};

    #[test]
    fn a_lock_about_to_be_left_is_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.py"), "x = 1\n").unwrap();
        let app = crate::App::open(dir.path(), Some(&dir.path().join("cache"))).unwrap();
        let held = alone(&app).unwrap().unwrap();
        assert!(alone(&app).unwrap().is_none());
        std::thread::scope(|s| {
            s.spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                drop(held);
            });
            assert!(Trial::new(&app).is_ok());
        });
    }
}
