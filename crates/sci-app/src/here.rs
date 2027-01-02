//! Where one stands in the project, and which folder or file is meant.
//!
//! The whole repository is read whatever the folder one works in: what exists
//! elsewhere is what an agent does not know. Paths are understood and given from
//! where one stands, those of a diff from the top, as git does.
use crate::App;
use sci_engine::files::{self, below};
use sci_engine::State;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

/// The repository around `dir`, and the way from its top to `dir`: `web/`.
/// `dir` alone when it is no part of the repository: ignored by it, code of
/// others, or a home kept in git with everything in it.
pub(crate) fn around(dir: &Path) -> std::io::Result<(PathBuf, String)> {
    let dir = dir.canonicalize()?;
    let alone = || (dir.clone(), String::new());
    let Some(top) = dir.ancestors().find(|d| d.join(".git").exists()).filter(|t| *t != dir) else { return Ok(alone()) };
    let home = crate::wide::home();
    let prefix = dir.strip_prefix(top).ok().and_then(Path::to_str).map(|p| format!("{p}/"));
    let part = |prefix: &String| {
        !home.is_some_and(|h| h.starts_with(top))
            && !files::foreign(top, prefix)
            && files::git(top, &["rev-parse", "--git-dir"]).is_some()
            && files::git(top, &["check-ignore", "-q", "--", prefix.trim_end_matches('/')]).is_none()
    };
    Ok(prefix.filter(part).map_or_else(alone, |prefix| (top.to_owned(), prefix)))
}

/// Without `.` and `..`; `None` when it leads above `/`.
fn straight(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => out.pop().then_some(())?,
            part => out.push(part),
        }
    }
    Some(out)
}

impl App {
    /// The folder one works in.
    pub fn folder(&self) -> PathBuf {
        self.engine().root().join(&self.prefix)
    }

    /// A path as it was written, from the top of the project; it need not exist.
    pub fn named(&self, written: &str) -> Result<String, String> {
        let root = self.engine().root();
        let outside = || format!("{written} is outside of the project, {}", root.display());
        let full = straight(&self.folder().join(written)).ok_or_else(outside)?;
        // The project may be known through a link.
        let real = || {
            let there = full.ancestors().find(|a| a.exists())?;
            Some(there.canonicalize().ok()?.join(full.strip_prefix(there).ok()?))
        };
        let inside = full.strip_prefix(root).map(Path::to_owned).ok().or_else(|| Some(real()?.strip_prefix(root).ok()?.to_owned()));
        Ok(inside.ok_or_else(outside)?.to_string_lossy().trim_end_matches('/').to_owned())
    }

    /// A folder or a file with something to read in it, from the top. To answer
    /// "nothing found" about one that was not read would be a lie.
    pub fn place(&self, state: &State, written: &str) -> Result<String, String> {
        let path = self.named(written)?;
        if !self.engine().root().join(&path).exists() {
            return Err(format!("no such file or folder: {written}"));
        }
        let read = |list: &[sci_engine::Seen]| list.iter().any(|f| below(&f.path, &path));
        if read(&state.files) || read(&state.calls_only) {
            return Ok(path);
        }
        let left = state.skipped.iter().find(|(_, list)| list.iter().any(|p| below(p, &path) || below(&path, p)));
        Err(match left {
            Some((why, _)) => format!("sci leaves out {written}: {}", why.word()),
            None => format!("nothing sci reads in {written}"),
        })
    }

    /// The folder asked about, else the one where one stands.
    pub fn scope(&self, state: &State, written: Option<&str>) -> Result<String, String> {
        match written {
            Some(written) if !written.trim().is_empty() => self.place(state, written),
            _ => Ok(self.place(state, ".").unwrap_or_default()),
        }
    }

    /// What is said when nobody asked for a folder and only the one where one
    /// stands is told of.
    pub fn narrowed(&self, scope: &str, asked: Option<&str>) -> Option<&'static str> {
        (asked.is_none() && !scope.is_empty()).then_some("Everything is compared; only what has a place in this folder is told: give `..` to see more.")
    }

    /// A path of the project, from where one stands.
    pub fn seen(&self, path: &str) -> String {
        if let Some(rest) = path.strip_prefix(&self.prefix) {
            return rest.to_owned();
        }
        let (mut from, mut to) = (self.prefix.as_str(), path);
        while let (Some((a, up)), Some((b, down))) = (from.split_once('/'), to.split_once('/')) {
            if a != b {
                break;
            }
            (from, to) = (up, down);
        }
        "../".repeat(from.matches('/').count()) + to
    }

    /// An answer with every path it holds or tells seen from where one stands.
    pub fn from_here(&self, answer: &mut Value) {
        if !self.prefix.is_empty() {
            self.turn("", answer, &mut HashMap::new());
        }
    }

    fn turn(&self, key: &str, value: &mut Value, known: &mut HashMap<String, bool>) {
        match value {
            Value::Object(map) => map.iter_mut().for_each(|(key, v)| self.turn(key, v, known)),
            Value::Array(list) => list.iter_mut().for_each(|v| self.turn(key, v, known)),
            Value::String(path) if key == "path" => *path = self.seen(path),
            Value::String(text) if !matches!(key, "diff" | "source" | "signature" | "about") => *text = self.told_from_here(text, known),
            _ => {}
        }
    }

    /// Every word of `text` that is the path of a file, seen from where one stands.
    pub fn told_from_here(&self, text: &str, known: &mut HashMap<String, bool>) -> String {
        if self.prefix.is_empty() {
            return text.to_owned();
        }
        let root = self.engine().root();
        let mut out = String::with_capacity(text.len());
        let split = |c: char| c.is_whitespace() || "`'\"(),;:".contains(c);
        let mut code = false;
        for word in text.split_inclusive(split) {
            // A function shown as it is written.
            code ^= word.starts_with("```");
            if code {
                out.push_str(word);
                continue;
            }
            let bare = word.trim_end_matches(|c: char| split(c) || c == '.');
            let file = bare.contains(['.', '/']) && !bare.starts_with(['/', '.']);
            if file && *known.entry(bare.to_owned()).or_insert_with(|| root.join(bare).is_file()) {
                out.push_str(&self.seen(bare));
                out.push_str(&word[bare.len()..]);
            } else {
                out.push_str(word);
            }
        }
        out
    }
}
