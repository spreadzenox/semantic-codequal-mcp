//! What a commit was about to write, seen from the commit before it: each new or changed function that is an existing one
//! but for names, literals and types (`whole`), or likely to be worth sharing with one, and whether that one is still
//! there after the commit.
//!
//!     writes <repo, checked out at the commit before> <commit> [skipped folder]    one line of JSON for each such pair
use sci_engine::reuse::{names, Candidate};
use sci_engine::Engine;
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

fn main() {
    let mut args = std::env::args().skip(1);
    let (root, commit) = (args.next().expect("a repository"), args.next().expect("a commit"));
    let skipped = args.next();
    let git = |args: &[&str]| {
        let out = Command::new("git").args(["-C", &root]).args(args).output().expect("git");
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let after = |path: &str| git(&["show", &format!("{commit}:{path}")]);
    let engine = Engine::open(Path::new(&root), None).expect("a project");
    let state = engine.refresh(|_, _| {}).expect("readable");
    let functions = engine.functions(&state);
    let files = git(&["diff", "--name-only", "-z", "--no-renames", "--diff-filter=AM", "HEAD", &commit]).expect("a change");
    let mut written = 0;
    for path in files.split('\0').filter(|p| !p.is_empty()) {
        if skipped.as_ref().is_some_and(|s| path.split('/').any(|part| part == s)) {
            continue;
        }
        let Some(text) = after(path) else { continue };
        for w in engine.before_writing(&functions, path, &text, 12) {
            written += 1;
            let one = |(i, c): (usize, &Candidate)| {
                let compared = c.compared.as_ref()?;
                let d = &compared.diff;
                let whole = !d.rest && d.only_a.is_empty() && d.only_b.is_empty() && d.changed.is_empty();
                let last = c.name.rsplit(['.', ':']).next().unwrap_or(&c.name);
                let stays = || after(&c.path).is_some_and(|t| names(&c.path, &t).iter().any(|n| n.rsplit(['.', ':']).next() == Some(last)));
                let swaps: Vec<Value> = d.swaps.iter().map(|s| json!([s.what.map(|w| format!("{w:?}")), s.a, s.b, s.times])).collect();
                (whole || c.told.is_some_and(|t| t >= 0.3) && c.saves() >= 30.0).then(|| json!({
                    "whole": whole, "apart": [d.only_a.len(), d.only_b.len(), d.changed.len()], "rest": d.rest,
                    "i": i, "path": c.path, "name": c.name, "lines": [c.lines.0, c.lines.1], "told": c.told, "saves": c.saves(), "same": c.same_code(), "exact": c.exact(),
                    "calls": c.calls, "twin": c.twin.is_some(), "mirrored": functions.mirrored(path, &c.path), "statements": compared.statements(), "swaps": swaps, "stays": stays(),
                }))
            };
            let near: Vec<Value> = w.candidates.iter().enumerate().filter_map(one).collect();
            if !near.is_empty() {
                println!("{}", json!({"path": w.path, "name": w.name, "lines": [w.lines.0, w.lines.1], "new": w.new, "near": near}));
            }
        }
    }
    println!("{}", json!({"written": written}));
}
