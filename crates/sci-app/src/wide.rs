//! A folder that is no project: the home of somebody, a shared one as `/tmp`, or all of a disk. An agent often starts its servers from
//! there, and reading it takes minutes and opens what nobody meant to show: sci asks which project is meant.
use crate::{App, Tool};
use sci_engine::files;
use sci_mcp::{Failure, Host, PromptInfo, ToolInfo};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// Folders looked at to find repositories side by side, at most.
const LOOKED: usize = 2000;

pub(crate) fn home() -> Option<PathBuf> {
    std::env::home_dir()?.canonicalize().ok()
}

/// Why `dir` is not read unless somebody insists.
pub fn refused(dir: &Path) -> Option<String> {
    refused_for(home().as_deref(), &dir.canonicalize().ok()?)
}

fn refused_for(home: Option<&Path>, dir: &Path) -> Option<String> {
    let what = match (dir.parent(), home) {
        (None, _) => "the whole disk",
        (_, Some(home)) if home == dir => "your home folder",
        (_, Some(home)) if home.starts_with(dir) => "the folder that holds your home folder",
        _ if shared(dir) => "a folder for the files of every program",
        _ => return None,
    };
    let kept = dir.join(".git").exists() && files::git(dir, &["rev-parse", "--git-dir"]).is_some();
    (!kept).then(|| format!("{} is {what}, not a project: nothing was read. Name the project with --repo <folder>, or add --anyway to read all of it", dir.display()))
}

/// `/tmp` and its like, by what they are: anyone may write there, and remove only their own. A folder inside it may be a
/// project that is not in git yet.
fn shared(dir: &Path) -> bool {
    #[cfg(unix)]
    let open = std::fs::metadata(dir).is_ok_and(|m| std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o1002 == 0o1002);
    #[cfg(not(unix))]
    let open = false;
    open || std::env::temp_dir().canonicalize().is_ok_and(|t| t == dir)
}

/// What is said of a folder that is no repository and holds several: they are read as one project.
pub fn side_by_side(dir: &Path) -> Option<String> {
    let dir = dir.canonicalize().ok().filter(|d| !d.join(".git").exists())?;
    let within = |dir: &Path| {
        let mut all: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect();
        all.retain(|p| p.file_name().is_some_and(|n| !n.to_string_lossy().starts_with('.') && !files::foreign(dir, &format!("{}/a", n.to_string_lossy()))));
        all.sort();
        all
    };
    let (own, rest): (Vec<_>, Vec<_>) = within(&dir).into_iter().partition(|d| d.join(".git").exists());
    let below = rest.iter().flat_map(|d| within(d)).take(LOOKED).filter(|d| d.join(".git").exists());
    let all: Vec<PathBuf> = own.into_iter().chain(below).collect();
    let first = all.first().filter(|_| all.len() > 1)?;
    Some(format!("{} holds {} repositories, read here as one project; for one of them: --repo {}", dir.display(), all.len(), first.display()))
}

/// A server started in such a folder: each question is told so, until a repository is there.
#[derive(Clone)]
pub struct Waiting {
    root: PathBuf,
    open: Arc<Mutex<Option<App>>>,
    begin: fn(App) -> App,
}

impl Waiting {
    /// `begin`: what is done with the project once there is one.
    pub fn new(root: PathBuf, begin: fn(App) -> App) -> Self {
        Self { root, open: Arc::default(), begin }
    }

    fn app(&self) -> Result<App, String> {
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(app) = &*open {
            return Ok(app.clone());
        }
        let app = (self.begin)(App::open(&self.root, None).map_err(|e| e.to_string())?);
        Ok(open.insert(app).clone())
    }
}

impl Host for Waiting {
    fn tools(&self) -> Vec<ToolInfo> {
        Tool::ALL.into_iter().map(Tool::info).collect()
    }

    fn instructions(&self) -> String {
        self.app().map_or_else(|why| why, |app| app.instructions())
    }

    fn prompts(&self) -> Vec<PromptInfo> {
        crate::clean::prompts()
    }

    fn prompt(&self, name: &str, arguments: Value) -> Result<String, Failure> {
        self.app().map_err(Failure::Tool)?.prompt(name, arguments)
    }

    fn call(&self, tool: &str, input: Value, cancelled: Arc<AtomicBool>) -> Result<Value, Failure> {
        self.app().map_err(Failure::Tool)?.call(tool, input, cancelled)
    }
}

#[cfg(test)]
mod tests {
    use super::{refused_for, side_by_side};
    use std::path::Path;

    #[test]
    fn a_home_is_no_project_but_what_it_holds_may_be() {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path().canonicalize().unwrap();
        let home = top.join("people/ann");
        std::fs::create_dir_all(home.join("shop")).unwrap();
        let said = |d: &Path| refused_for(Some(&home), d);
        assert!(said(&home).unwrap().contains("people/ann is your home folder, not a project"));
        assert!(said(&top.join("people")).unwrap().contains("holds your home folder"));
        assert!(refused_for(None, Path::new("/")).unwrap().starts_with("/ is the whole disk"));
        assert_eq!((said(&home.join("shop")), refused_for(None, &home)), (None, None));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let all = top.join("all");
            std::fs::create_dir_all(all.join("new-shop")).unwrap();
            assert_eq!(said(&all), None);
            std::fs::set_permissions(&all, std::fs::Permissions::from_mode(0o1777)).unwrap();
            assert!(said(&all).unwrap().contains("a folder for the files of every program, not a project"));
            assert_eq!(said(&all.join("new-shop")), None, "a project that is not in git yet");
        }
        assert!(said(&std::env::temp_dir().canonicalize().unwrap()).is_some());
        // The name of a repository is not enough.
        std::fs::create_dir(home.join(".git")).unwrap();
        assert!(said(&home).is_some());
        assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(&home).status().unwrap().success());
        assert_eq!(said(&home), None);
    }

    #[test]
    fn repositories_side_by_side_are_counted() {
        let dir = tempfile::tempdir().unwrap();
        let add = |path: &str| std::fs::create_dir_all(dir.path().join(path)).unwrap();
        add("shop/.git");
        add("notes/src");
        assert_eq!(side_by_side(dir.path()), None, "one is no reason to speak");
        add("team/stock/.git");
        add("node_modules/lib/.git");
        let said = side_by_side(dir.path()).unwrap();
        assert!(said.contains("holds 2 repositories") && said.ends_with("/shop"), "{said}");
        add(".git");
        assert_eq!(side_by_side(dir.path()), None);
    }
}
