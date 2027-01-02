//! The names of the files of a project without asking git each time.
//!
//! Listing what git tracks or could track means walking the whole tree: most of
//! what a question costs in a large project. The names only change when an
//! entry of some directory does, or a rule about what to ignore; a system
//! keeps the time of both. So the list of last time is right as long as each of
//! these times is the same, and no process has to stay and watch.
use crate::files::{self, FOREIGN};
use crate::store;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// With more directories than this, git walks them better than we do.
const MOST: usize = 50_000;

#[derive(Default, Serialize, Deserialize)]
pub struct Names {
    /// Another release may read more languages: its list is another one.
    version: u32,
    /// Each directory: when an entry last changed, and a checksum of them all.
    directories: Vec<(String, u64, u64)>,
    /// What says which files count: `.gitignore`, the index, settings.
    rules: Vec<(String, u64)>,
    /// What git said.
    pub names: Vec<String>,
    /// Directories that it could not enter.
    pub closed: Vec<String>,
}

/// When `path` last changed, 0 when it is not there.
fn time(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| files::changed(&m))
}

/// The same to compare with later: a time no file has when it may not tell.
fn settled(path: &Path) -> u64 {
    files::settled(time(path)).unwrap_or(u64::MAX)
}

/// The entries of `dir`: their checksum, and what `each` is told of them.
fn entries(dir: &Path, mut each: impl FnMut(&str, bool)) -> Option<u64> {
    let mut sum = 0u64;
    for entry in std::fs::read_dir(dir).ok()? {
        let entry = entry.ok()?;
        let (name, folder) = (entry.file_name(), entry.file_type().ok()?.is_dir());
        let name = name.to_str()?;
        let hash = blake3::hash(&[name.as_bytes(), &[0, u8::from(folder)]].concat());
        // In whatever order the system gives them.
        sum = sum.wrapping_add(u64::from_le_bytes(hash.as_bytes()[..8].try_into().expect("8 bytes")));
        each(name, folder);
    }
    Some(sum)
}

impl Names {
    /// What was saved, if nothing changed since.
    pub fn load(root: &Path, path: &Path) -> Option<Self> {
        let out: Self = postcard::from_bytes(&store::load(path)?).ok()?;
        let still = |(dir, when, sum): &(String, u64, u64)| {
            let dir = root.join(dir);
            // A file written aside and put in place touches the directory and
            // leaves the same names.
            time(&dir) == *when || entries(&dir, |_, _| ()) == Some(*sum)
        };
        let rules = out.rules.iter().all(|(path, when)| time(&root.join(path)) == *when);
        (out.version == crate::record::VERSION && rules && crate::parallel(&out.directories, still).into_iter().all(|x| x)).then_some(out)
    }

    /// The state of the directories now; to be taken before git is asked.
    pub fn before(root: &Path) -> Option<Self> {
        let mut out = Self { version: crate::record::VERSION, ..Self::default() };
        let mut todo = vec![String::new()];
        while let Some(at) = todo.pop() {
            let dir = root.join(&at);
            let when = settled(&dir);
            let sum = entries(&dir, |name, folder| {
                let path = format!("{at}{name}");
                if name == ".gitignore" {
                    let when = settled(&root.join(&path));
                    out.rules.push((path, when));
                } else if folder && name != ".git" && !FOREIGN.contains(&name) {
                    todo.push(path + "/");
                }
            })?;
            out.directories.push((at, when, sum));
            if out.directories.len() > MOST {
                return None;
            }
        }
        let git = |args: &[&str]| {
            let out = String::from_utf8(files::git(root, args)?).ok()?;
            Some(out.lines().map(PathBuf::from).collect::<Vec<_>>())
        };
        let mut rules = git(&["rev-parse", "--git-path", "index", "--git-path", "info/exclude", "--git-path", "config"])?;
        rules.extend(git(&["config", "--path", "core.excludesFile"]).unwrap_or_default());
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let settings = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from);
        rules.extend(["/etc/gitconfig".into(), home.join(".gitconfig"), settings.join("git/config"), settings.join("git/ignore")]);
        // The project may be a part of the repository.
        rules.extend(root.ancestors().skip(1).map(|d| d.join(".gitignore")));
        for path in rules {
            let when = settled(&root.join(&path));
            out.rules.push((path.to_str()?.to_owned(), when));
        }
        Some(out)
    }

    pub fn save(&self, path: &Path) {
        // Not kept is only slower.
        let _ = store::save(path, &postcard::to_stdvec(self).expect("plain data"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_of_another_version_is_made_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("names.bin");
        let kept = |version| {
            Names { version, ..Names::default() }.save(&path);
            Names::load(dir.path(), &path).is_some()
        };
        assert!(kept(crate::record::VERSION));
        assert!(!kept(crate::record::VERSION - 1));
    }
}
