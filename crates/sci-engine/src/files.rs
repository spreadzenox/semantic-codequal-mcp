//! Which files make the project, and what is left out on purpose.
use crate::names::Names;
use std::collections::BTreeMap;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::process::Command;
use std::time::UNIX_EPOCH;

/// Larger than any file people write by hand.
pub const MAX_BYTES: u64 = 1_500_000;

/// Directories that hold other people's code or the output of a tool.
pub(crate) const FOREIGN: &[&str] = &[
    "node_modules",
    "bower_components",
    "vendor",
    "vendored",
    "third_party",
    "third-party",
    "3rdparty",
    "external",
    "externals",
    "deps",
    "site-packages",
    ".venv",
    "venv",
    "dist",
    "build",
    "out",
    "target",
    "bin",
    "obj",
    "__pycache__",
    ".git",
    ".next",
    ".nuxt",
    "Pods",
    "Carthage",
    "coverage",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    /// When its content or its permissions last changed, in nanoseconds: the
    /// time set by the system, that no tool can put back.
    pub modified: u64,
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum Skipped {
    Vendored,
    Generated,
    TooLarge,
    NotText,
    Gone,
    /// A link, a pipe, a device.
    NotAFile,
    /// The system refuses: permissions, or a failing disk.
    Unreadable,
    /// A reader of ours fell on it.
    Failed,
}

/// Two writes closer than this may carry the same time.
const TICK: u64 = 20_000_000;

impl Entry {
    /// The time to compare with later; 0, which no file has, when it could
    /// change again without its time moving.
    pub fn settled(&self) -> u64 {
        settled(self.modified).unwrap_or(0)
    }
}

/// `None` for a time so close that something could change again without it moving.
pub fn settled(time: u64) -> Option<u64> {
    let now = UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos() as u64);
    (time.saturating_add(TICK) <= now).then_some(time)
}

/// When the content of a file, the names in a directory or their permissions
/// last changed.
pub fn changed(meta: &Metadata) -> u64 {
    (meta.ctime() as u64).wrapping_mul(1_000_000_000).wrapping_add(meta.ctime_nsec() as u64)
}

fn why(error: &io::Error) -> Skipped {
    match error.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => Skipped::Gone,
        // What opening a link with `O_NOFOLLOW` gives.
        _ if error.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) => Skipped::NotAFile,
        _ => Skipped::Unreadable,
    }
}

/// Only a plain file of a size people write.
fn check(meta: &Metadata) -> Result<(), Skipped> {
    match (meta.is_file(), meta.len() > MAX_BYTES) {
        (false, _) => Err(Skipped::NotAFile),
        (_, true) => Err(Skipped::TooLarge),
        _ => Ok(()),
    }
}

pub fn entry(root: &Path, path: String) -> Result<Entry, Skipped> {
    let meta = std::fs::symlink_metadata(root.join(&path)).map_err(|e| why(&e))?;
    check(&meta)?;
    Ok(Entry { path, modified: changed(&meta), bytes: meta.len() })
}

/// Everything in a file, if it is one: it may have become a pipe since it was
/// listed, or still be growing.
pub fn read(path: &Path) -> Result<Vec<u8>, Skipped> {
    let flags = (rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOFOLLOW).bits() as i32;
    let file: File = OpenOptions::new().read(true).custom_flags(flags).open(path).map_err(|e| why(&e))?;
    let meta = file.metadata().map_err(|e| why(&e))?;
    check(&meta)?;
    let mut out = Vec::with_capacity(meta.len() as usize + 1);
    file.take(MAX_BYTES + 1).read_to_end(&mut out).map_err(|e| why(&e))?;
    if out.len() as u64 > MAX_BYTES { Err(Skipped::TooLarge) } else { Ok(out) }
}

fn ask(root: &Path, args: &[&str]) -> Option<std::process::Output> {
    let out = Command::new("git").arg("-C").arg(root).args(args).env("LC_ALL", "C").output().ok()?;
    out.status.success().then_some(out)
}

pub fn git(root: &Path, args: &[&str]) -> Option<Vec<u8>> {
    ask(root, args).map(|out| out.stdout)
}

/// Source files below `root`, in order: what git tracks or could track, else
/// what is there. With what is left out, and why. `memory`: the list of last time.
pub fn list(root: &Path, memory: &Path) -> io::Result<(Vec<Entry>, BTreeMap<Skipped, Vec<String>>)> {
    let mut skipped = BTreeMap::<Skipped, Vec<String>>::new();
    let mut names = match Names::load(root, memory).or_else(|| ask_git(root, memory)) {
        Some(known) => {
            if !known.closed.is_empty() {
                skipped.insert(Skipped::Unreadable, known.closed);
            }
            known.names
        }
        None => walk(root, &mut skipped)?,
    };
    names.retain(|path| wanted(path));
    names.sort_unstable();
    names.dedup();
    let found = crate::parallel(&names, |path| {
        let foreign = path.split('/').rev().skip(1).any(|d| FOREIGN.contains(&d));
        if foreign { Err(Skipped::Vendored) } else { entry(root, path.clone()) }
    });
    let mut files = Vec::with_capacity(names.len());
    for (path, found) in names.into_iter().zip(found) {
        match found {
            Ok(entry) => files.push(entry),
            Err(why) => skipped.entry(why).or_default().push(path),
        }
    }
    Ok((files, skipped))
}

/// Source, or what names the modules of a project.
fn wanted(path: &str) -> bool {
    // What agents are told and given, not the project.
    const AGENTS: [&str; 8] = [".agents", ".agent", ".claude", ".codex", ".cursor", ".gemini", ".opencode", ".windsurf"];
    if path.split('/').any(|part| AGENTS.contains(&part)) {
        return false;
    }
    sci_langs::may_read(path) || sci_resolve::is_manifest(path.rsplit('/').next().unwrap_or(path))
}

fn ask_git(root: &Path, memory: &Path) -> Option<Names> {
    let before = Names::before(root);
    let listing = ["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--deduplicate"];
    let out = ask(root, &listing)?;
    // Folders that git may not enter are only in its complaints.
    let folder = |line: &str| Some(line.split_once("could not open directory '")?.1.split_once('\'')?.0.to_owned());
    let closed = String::from_utf8_lossy(&out.stderr).lines().filter_map(folder).collect();
    // A name that is not text matches no file below: it is reported gone.
    let names = out.stdout.split(|b| *b == 0).filter(|n| !n.is_empty());
    let names = names.map(|n| String::from_utf8_lossy(n).into_owned()).filter(|n| wanted(n)).collect();
    let known = before.is_some();
    let mut out = before.unwrap_or_default();
    (out.names, out.closed) = (names, closed);
    if known {
        out.save(memory);
    }
    Some(out)
}

fn walk(root: &Path, skipped: &mut BTreeMap<Skipped, Vec<String>>) -> io::Result<Vec<String>> {
    let mut out = Vec::new();
    let mut stack = vec![(String::new(), std::fs::read_dir(root)?)];
    while let Some((folder, entries)) = stack.pop() {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = format!("{folder}{name}");
            // Links are not followed: the same file twice, or for ever.
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                out.push(path);
            } else if FOREIGN.contains(&name.as_str()) || name.starts_with('.') {
                skipped.entry(Skipped::Vendored).or_default().push(path);
            } else {
                match std::fs::read_dir(entry.path()) {
                    Ok(entries) => stack.push((path + "/", entries)),
                    Err(e) => skipped.entry(why(&e)).or_default().push(path),
                }
            }
        }
    }
    Ok(out)
}

/// Written by a tool: nobody will merge it by hand.
pub fn generated(source: &str) -> bool {
    // The first lines, and all of the comment they belong to: a licence often
    // comes before the mark.
    let comment = |line: &str| {
        let line = line.trim_start();
        line.is_empty()
            || ["//", "/*", "*", "#", "--", "<?php", "\"\"\"", "'use", "\"use"]
                .iter()
                .any(|m| line.starts_with(m))
    };
    let head: String = source
        .lines()
        .take(120)
        .enumerate()
        // The header a generator writes sits in one of its strings.
        .take_while(|(i, line)| comment(line) || *i < 12 && line.matches('`').count() % 2 == 0)
        .map(|(_, line)| line)
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase();
    let says = [
        "do not edit",
        "@generated",
        "autogenerated",
        "auto-generated",
        "automatically generated",
        "code generated by",
        "file generated from",
        "this file is generated",
        "this file was generated",
        "<auto-generated",
    ]
    .iter()
    .any(|m| head.contains(m));
    // What rollup, webpack and browserify write around the sources of a project.
    let start: String = source.chars().take(3000).filter(|c| !c.is_whitespace()).collect();
    let bundled = ["(function(global,factory){", "/******/", "__webpack_require__", "(function(f){if(typeofexports", "require=(function"].iter().any(|m| start.contains(m));
    let lines = source.lines().count().max(1);
    // Minified: hundreds of characters on every line.
    says || bundled || source.len() > 20_000 && source.len() / lines > 300
}

#[cfg(test)]
mod tests {
    use super::generated;

    #[test]
    fn a_licence_does_not_hide_the_mark_of_a_generator() {
        let licence = "// Copyright\n".repeat(30);
        assert!(generated(&format!("{licence}\n// Code generated by protoc-gen-go. DO NOT EDIT.\npackage a\n")));
        assert!(generated("<?php\n\n// File generated from our OpenAPI spec\n"));
        assert!(generated("/* a 1.2 */\n(function (global, factory) {\n  typeof exports === 'object' && typeof module !== 'undefined' ? factory(exports) :\n"));
        assert!(!generated("import a from 'a';\nconst banner = `/**\n * DO NOT EDIT THIS FILE\n */`;\n"));
        assert!(!generated("(function (root, factory) {\n  if (typeof define === 'function') define([], factory);\n"));
        let code = "x = 1\n".repeat(30);
        assert!(!generated(&format!("{licence}{code}# Code generated by hand\n")));
    }
}
