//! The project in another folder, where a compiler may write.
use sci_engine::files;
use std::io;
use std::path::{Component, Path, PathBuf};
use tempfile::TempDir;

/// More than this is not copied for one answer.
const MOST_BYTES: u64 = 300_000_000;
const MOST_FILES: usize = 60_000;

pub struct Copy {
    pub root: PathBuf,
    /// The copy, and beside it what the tools write.
    folder: TempDir,
    full: Option<Result<(), String>>,
}

impl Copy {
    pub fn new(root: &Path) -> io::Result<Self> {
        let folder = tempfile::Builder::new().prefix("sci-check-").tempdir()?;
        for name in ["project", "empty", "classes"] {
            std::fs::create_dir(folder.path().join(name))?;
        }
        Ok(Self { root: root.to_owned(), folder, full: None })
    }

    pub fn at(&self, path: &str) -> PathBuf {
        self.folder.path().join("project").join(path)
    }

    /// A folder of the tools, out of the project.
    pub fn beside(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    /// Every file that git tracks, or could track; or why not.
    pub fn fill(&mut self) -> io::Result<Result<(), String>> {
        if self.full.is_none() {
            self.full = Some(self.filled()?);
        }
        Ok(self.full.clone().expect("set above"))
    }

    fn filled(&self) -> io::Result<Result<(), String>> {
        let Some(list) = files::git(&self.root, &["ls-files", "-co", "--exclude-standard", "-z"]) else {
            return Ok(Err("it is not a git repository".into()));
        };
        let names: Vec<String> = list.split(|b| *b == 0).filter(|n| !n.is_empty()).filter_map(|n| String::from_utf8(n.to_vec()).ok()).collect();
        let mut bytes = 0;
        for name in &names {
            let from = self.root.join(name);
            let Ok(kind) = from.symlink_metadata() else { continue };
            if kind.is_dir() || !inside(name) {
                continue;
            }
            bytes += kind.len();
            if bytes > MOST_BYTES || names.len() > MOST_FILES {
                return Ok(Err("the project is too large to copy".into()));
            }
            let to = self.at(name);
            std::fs::create_dir_all(to.parent().expect("below the copy"))?;
            if kind.is_symlink() {
                // One that leaves the project would let a tool write there.
                let target = std::fs::read_link(&from)?;
                if from.canonicalize().is_ok_and(|t| t.starts_with(&self.root)) && target.is_relative() {
                    link(&target, &to)?;
                }
            } else {
                std::fs::copy(&from, &to)?;
            }
        }
        Ok(Ok(()))
    }

    /// Puts these texts, and takes away what is not to be there.
    pub fn put(&self, files: &[(String, Option<String>)]) -> io::Result<()> {
        for (path, text) in files.iter().filter(|f| inside(&f.0)) {
            let to = self.at(path);
            match text {
                Some(text) => {
                    std::fs::create_dir_all(to.parent().expect("below the copy"))?;
                    std::fs::write(&to, text)?;
                }
                None if to.exists() => std::fs::remove_file(&to)?,
                None => {}
            }
        }
        Ok(())
    }

    /// The libraries of JavaScript, for the folders above this one: links to them,
    /// and to the copy for the packages that are of the project itself.
    pub fn libraries(&self, folder: &str) -> io::Result<()> {
        for above in Path::new(folder).ancestors() {
            let (from, to) = (self.root.join(above).join("node_modules"), self.at("").join(above).join("node_modules"));
            if from.is_dir() && !to.exists() {
                self.lend(&from, &to, true)?;
            }
        }
        Ok(())
    }

    fn lend(&self, from: &Path, to: &Path, scopes: bool) -> io::Result<()> {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)?.flatten() {
            let (name, Ok(real)) = (entry.file_name(), entry.path().canonicalize()) else { continue };
            if scopes && name.to_string_lossy().starts_with('@') {
                self.lend(&entry.path(), &to.join(name), false)?;
                continue;
            }
            let own = real.strip_prefix(&self.root).ok().filter(|r| !r.components().any(|c| c.as_os_str() == "node_modules"));
            let target = own.map(|r| self.at("").join(r)).filter(|t| t.exists()).unwrap_or(real);
            link(&target, &to.join(name))?;
        }
        Ok(())
    }
}

fn inside(path: &str) -> bool {
    Path::new(path).components().all(|c| matches!(c, Component::Normal(_)))
}

#[cfg(unix)]
fn link(target: &Path, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

/// Links need a right there that few have: without them the tool says what is missing.
#[cfg(not(unix))]
fn link(_: &Path, _: &Path) -> io::Result<()> {
    Ok(())
}
