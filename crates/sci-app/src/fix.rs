//! `sci fix`: duplicates taken out of the project, one correction at a time.
use crate::App;
use sci_engine::copies::Family;
use sci_engine::files;
use sci_fix::{Edit, Fix, Project};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::io;

/// Lines of a correction sent to an agent; a longer one is read with `sci fix`.
const SHOWN: usize = 120;
/// Corrections written at once: more is not read by anyone.
const MOST: usize = 50;

/// Whether one of the places of a family is in a folder, or is this file.
pub fn inside(family: &Family, under: &str) -> bool {
    let under = under.trim_start_matches("./").trim_end_matches('/');
    let is = |path: &str| under.is_empty() || path.strip_prefix(under).is_some_and(|r| r.is_empty() || r.starts_with('/'));
    family.places.iter().any(|p| is(&p.path))
}

/// The correction of a family, for the answer to an agent. `fresh`: the file and
/// the name of a function just written, that is not the one to keep.
pub fn said(project: &Project, family: &Family, fresh: Option<(&str, &str)>, into: &mut Value) {
    let fix = project.propose_but(family, fresh);
    let unsure = fix.as_ref().is_ok_and(|f| f.unsure.is_some());
    match fix {
        Ok(fix) if fix.diff.lines().count() <= SHOWN => {
            into["correction"] = json!({"diff": fix.diff, "removes": fix.removed, "how": fix.why});
            if !fix.left.is_empty() {
                into["correction"]["left"] = fix.left.into();
            }
        }
        Ok(fix) => into["correction"] = json!({"removes": fix.removed, "how": fix.why, "diff": "long: run `sci fix`"}),
        Err(why) => into["no_correction"] = why.into(),
    }
    if unsure {
        into["correction"]["caution"] = "not compiled: build after applying it".into();
    }
}

/// Files that git could not give back as they are.
fn unsaved(app: &App) -> io::Result<HashSet<String>> {
    let why = || io::Error::other("--apply needs a git repository: a correction must be easy to undo");
    let out = files::git(app.engine().root(), &["status", "--porcelain", "-z", "--untracked-files=all", "--no-renames", "."]).ok_or_else(why)?;
    let prefix = files::git(app.engine().root(), &["rev-parse", "--show-prefix"]).ok_or_else(why)?;
    let prefix = String::from_utf8_lossy(&prefix).trim_end().to_owned();
    let path = |line: &[u8]| Some(String::from_utf8_lossy(line.get(3..)?).strip_prefix(&prefix)?.to_owned());
    Ok(out.split(|b| *b == 0).filter_map(path).collect())
}

/// Corrections of what the project holds several times, the largest first.
/// With `apply` they are written one after the other, the project read again
/// each time, and never over changes that are not committed. What `check` (a
/// command of the user) does not accept is taken back; without it, what is in
/// a language of `sci_fix::UNSURE` is only shown.
pub fn fix(app: &App, under: &str, all: bool, apply: bool, check: Option<&str>) -> io::Result<Value> {
    let unsaved = if apply { unsaved(app)? } else { HashSet::new() };
    let fails = |command: &str| passes(app.engine().root(), command).map(|p| p.err());
    if let Some(command) = check {
        if !apply {
            return Err(io::Error::other("--check needs --apply: it judges what is written"));
        }
        if let Some(why) = fails(command)? {
            return Err(io::Error::other(format!("`{command}` fails before any correction, it can judge none: {why}")));
        }
    }
    let (mut held, mut held_why) = (BTreeMap::new(), String::new());
    let (mut fixes, mut undone, mut refused, mut removed) = (Vec::new(), Vec::new(), BTreeMap::new(), 0);
    'again: loop {
        let ready = app.ready(|_, _| {})?;
        let project = Project::new(app.engine(), &ready.state);
        let mut done = HashSet::new();
        for (n, family) in app.engine().copies(&ready.state, &ready.functions).into_iter().enumerate() {
            // Its code goes with the family that holds it.
            if family.within.is_some_and(|f| done.contains(&f)) {
                continue;
            }
            if !(all || family.likely()) || !inside(&family, under) {
                continue;
            }
            // Lines move when something above is corrected; names do not.
            let known: Vec<_> = family.places.iter().map(|p| (p.path.clone(), p.name.clone())).collect();
            if refused.contains_key(&known) || held.contains_key(&known) {
                continue;
            }
            let places: Vec<String> = family.places.iter().map(|p| format!("{}:{} {}", p.path, p.lines.0, p.name)).collect();
            let fix = project.propose(&family).and_then(|fix| match fix.edits.iter().find(|e| unsaved.contains(&e.path)) {
                Some(edit) => Err(format!("{} has changes that are not committed", edit.path)),
                None => Ok(fix),
            });
            let Fix { diff, removed: lines, why, left, edits, unsure, .. } = match fix {
                Ok(fix) => fix,
                Err(why) => {
                    refused.insert(known, json!({"places": places, "why": why}));
                    continue;
                }
            };
            if let Some(u) = unsure.filter(|_| apply && check.is_none()) {
                held_why = format!(
                    "{}: {} of {} corrections passed the tests of the projects they were measured on; add --check \"<your build and test command>\" to write only those it accepts",
                    u.name, u.passed, u.covered
                );
                held.insert(known, json!({"places": places, "diff": diff, "removes": lines, "how": why, "left": left}));
                continue;
            }
            if apply {
                let old = write(app, &edits)?;
                if let Some(said) = check.map(&fails).transpose()?.flatten() {
                    put(old)?;
                    undone.push(json!({"places": places, "how": why, "said": said}));
                    refused.insert(known, json!({"places": places, "why": format!("taken back, the check fails: {said}")}));
                    continue;
                }
            }
            removed += lines;
            done.insert(n);
            fixes.push(json!({"places": places, "diff": diff, "removes": lines, "how": why, "left": left}));
            if apply {
                if fixes.len() < MOST {
                    continue 'again;
                }
                break;
            }
        }
        break;
    }
    Ok(json!({"applied": apply, "fixes": fixes, "checked": check.is_some(), "undone": undone, "held": held.into_values().collect::<Vec<_>>(), "held_why": held_why, "removed": removed, "refused": refused.into_values().collect::<Vec<_>>()}))
}

/// Run the command of the user in the project; its last words when it fails.
fn passes(root: &std::path::Path, command: &str) -> io::Result<Result<(), String>> {
    let (shell, flag) = if cfg!(windows) { ("cmd", "/C") } else { ("sh", "-c") };
    let out = std::process::Command::new(shell).args([flag, command]).current_dir(root).stdin(std::process::Stdio::null()).output()?;
    if out.status.success() {
        return Ok(Ok(()));
    }
    let last = |bytes: &[u8]| String::from_utf8_lossy(bytes).lines().rev().find(|l| !l.trim().is_empty()).map(|l| l.trim().chars().take(200).collect::<String>());
    Ok(Err(last(&out.stderr).or_else(|| last(&out.stdout)).unwrap_or_else(|| out.status.to_string())))
}

type Files = Vec<(std::path::PathBuf, String)>;

fn put(files: Files) -> io::Result<()> {
    files.into_iter().try_for_each(|(at, text)| std::fs::write(at, text))
}

/// Every file is worked out before the first is written; gives what they held.
fn write(app: &App, edits: &[Edit]) -> io::Result<Files> {
    let mut files: BTreeMap<&str, Vec<&Edit>> = BTreeMap::new();
    for edit in edits {
        files.entry(&edit.path).or_default().push(edit);
    }
    let texts = files
        .into_iter()
        .map(|(path, edits)| {
            let at = app.engine().root().join(path);
            let old = std::fs::read_to_string(&at)?;
            let text = sci_fix::apply(&old, edits).map_err(|why| io::Error::other(format!("{path}: {why}")))?;
            Ok(((at.clone(), text), (at, old)))
        })
        .collect::<io::Result<Vec<_>>>()?;
    let (new, old): (Files, Files) = texts.into_iter().unzip();
    if let Err(why) = put(new) {
        // Half of a correction is worse than none.
        put(old)?;
        return Err(why);
    }
    Ok(old)
}
