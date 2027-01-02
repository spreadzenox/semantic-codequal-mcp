//! `sci slow --run <command> --against <commit>`: the same tests on a commit
//! and on the files as they are, with ten times the rows in both. Counts, no
//! clock: the same on every machine.
use super::world::{Ran, World};
use super::{place, short, Fills, Frame, Trace};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Tests and statements told.
const TOLD: usize = 20;

pub fn against(root: &Path, command: &[String], commit: &str) -> io::Result<Value> {
    let now = World::new(root, command)?;
    let plain = now.run()?;
    let tables = Fills::of(&plain.traces).tables();
    let tree = Tree::new(root, commit)?;
    let then = now.at(tree.at.clone())?;
    let old = then.run_with(&tables, &Ran { took: plain.took, ..Ran::default() }, &plain.traces)?;
    let new = now.run_with(&tables, &plain, &plain.traces)?;
    let (a, b) = (tests(&old.traces), tests(&new.traces));
    // The tests that both have: a new one is no loss, an old one no gain.
    let both: Vec<(&str, [(u64, u64); 2])> = a.iter().filter_map(|(t, x)| Some((*t, [*x, *b.get(t)?]))).filter(|t| !t.0.is_empty()).collect();
    let mut changed: Vec<&(&str, [(u64, u64); 2])> = both.iter().filter(|t| t.1[0] != t.1[1]).collect();
    changed.sort_by_key(|t| (std::cmp::Reverse(t.1[0].0.abs_diff(t.1[1].0).max(t.1[0].1.abs_diff(t.1[1].1))), t.0));
    let sum = |f: fn(&(u64, u64)) -> u64| json!([both.iter().map(|t| f(&t.1[0])).sum::<u64>(), both.iter().map(|t| f(&t.1[1])).sum::<u64>()]);
    let known: Vec<&str> = both.iter().map(|t| t.0).collect();
    Ok(json!({
        "against": commit,
        "failed": plain.failed,
        "tests": {"both": both.len(), "changed": changed.len(), "gone": a.len() - both.len().min(a.len()), "new": b.len() - both.len().min(b.len())},
        "statements": sum(|x| x.0),
        "rows": sum(|x| x.1),
        "changed": changed.iter().take(TOLD).map(|(t, [x, y])| json!({"test": t, "statements": [x.0, y.0], "rows": [x.1, y.1]})).collect::<Vec<_>>(),
        "found": by_statement(&old.traces, &new.traces, &known),
        "run": {"then": old.told(), "now": new.told()},
    }))
}

fn tests(traces: &[Trace]) -> BTreeMap<&str, (u64, u64)> {
    let mut out: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    for (t, sent, rows) in traces.iter().flat_map(|t| &t.tests) {
        let one = out.entry(t).or_default();
        *one = (one.0 + sent, one.1 + rows);
    }
    out
}

/// Which statements make the difference, and from where.
fn by_statement(old: &[Trace], new: &[Trace], known: &[&str]) -> Vec<Value> {
    let mut out: BTreeMap<&str, ([u64; 2], Option<&Frame>)> = BTreeMap::new();
    for (n, traces) in [old, new].into_iter().enumerate() {
        for (t, s) in traces.iter().flat_map(|t| t.seen.iter().map(move |s| (t, s))) {
            let sent: u64 = s.tests.iter().filter(|(i, _)| t.tests.get(**i).is_some_and(|x| known.contains(&x.0.as_str()))).map(|(_, x)| x.1).sum();
            let one = out.entry(&t.statements[s.statement].text).or_default();
            one.0[n] += sent;
            one.1 = s.way.last();
        }
    }
    let mut all: Vec<_> = out.into_iter().filter(|(_, (n, _))| n[0] != n[1]).collect();
    all.sort_by_key(|(text, (n, _))| (std::cmp::Reverse(n[0].abs_diff(n[1])), *text));
    all.into_iter().take(TOLD).filter_map(|(text, (n, at))| {
        let mut one = place(at?);
        one["sent"] = json!(n);
        one["statement"] = short(text).into();
        Some(one)
    }).collect()
}

/// The files of a commit, in a folder of their own, removed at the end.
struct Tree {
    root: PathBuf,
    at: PathBuf,
}

impl Tree {
    fn new(root: &Path, commit: &str) -> io::Result<Tree> {
        let at = super::world::scratch()?.canonicalize()?;
        let tree = Tree { root: root.to_owned(), at };
        let done = Command::new("git").arg("-C").arg(root).args(["worktree", "add", "--quiet", "--force", "--detach"]).arg(&tree.at).arg("--end-of-options").arg(commit).output()?;
        if !done.status.success() {
            return Err(io::Error::other(format!("--against {commit}: {}", String::from_utf8_lossy(&done.stderr).trim())));
        }
        // What the project installed for itself is not in the commit.
        for e in std::fs::read_dir(root)?.flatten().filter(|e| e.path().join("pyvenv.cfg").is_file()) {
            let to = tree.at.join(e.file_name());
            if !to.exists() {
                std::os::unix::fs::symlink(e.path(), to)?;
            }
        }
        Ok(tree)
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = Command::new("git").arg("-C").arg(&self.root).args(["worktree", "remove", "--force"]).arg(&self.at).output();
        let _ = std::fs::remove_dir_all(&self.at);
    }
}
