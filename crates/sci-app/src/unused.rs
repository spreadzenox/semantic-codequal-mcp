//! `sci unused --patch`, `sci unused --apply`: what nothing uses, taken out.
use crate::fix::passes;
use crate::trial::{self, Files, Trial};
use crate::App;
use sci_dead::{Asked, At, Gone, Trimmed};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io;

/// The change, as a patch or written. With `check`, a command of the user, what
/// makes it fail is looked for half by half and stays. `only`: these, by their id.
/// `tests`: also what tests alone use, with these tests. `all`: also what `sci unused` tells with `--all` only,
/// but for what others may use if the package is published: this is asked for by its id.
pub fn trim(app: &App, under: Option<&str>, only: &[String], tests: bool, all: bool, apply: bool, check: Option<&str>) -> io::Result<Value> {
    if check.is_some() && !apply {
        return Err(io::Error::other("--check needs --apply: it judges what is written"));
    }
    let warning = if apply { trial::take_back(app)? } else { trial::left(app) };
    let state = app.engine().refresh(|_, _| {})?;
    let under = app.scope(&state, under).map_err(io::Error::other)?;
    let root = At { root: app.engine().root(), cache: Some(app.engine().cache()) };
    let ask = Asked { under: &under, only, tests, all };
    let mut done = sci_dead::trim(root, ask)?;
    let unknown: Vec<&String> = only.iter().filter(|id| !done.gone.iter().any(|g| g.id == **id)).collect();
    let mut undone: Vec<Value> = Vec::new();
    if apply && !done.files.is_empty() {
        let unsaved = trial::not_ours(app)?;
        if let Some(path) = done.files.keys().find(|p| unsaved.contains(*p)) {
            return Err(io::Error::other(format!("{path} has changes that are not committed, and not all of them are from sci: nothing is written")));
        }
        let trial = Trial::new(app)?;
        if let Some(command) = check {
            let fails = || passes(&app.folder(), command).map(Result::err);
            if let Some(why) = fails()? {
                return Err(io::Error::other(format!("`{command}` fails before anything is removed, it can judge nothing: {why}")));
            }
            // What passes together passes; the rest is cut in two.
            let all: Vec<Gone> = done.gone.iter().filter(|g| !g.fell).cloned().collect();
            let mut waiting: Vec<Vec<Gone>> = vec![all];
            let mut good: BTreeSet<String> = BTreeSet::new();
            while let Some(some) = waiting.pop() {
                let ids: Vec<String> = good.iter().cloned().chain(some.iter().map(|g| g.id.clone())).collect();
                let tried = sci_dead::trim(root, Asked { only: &ids, ..ask })?;
                write(app, &trial, &tried)?;
                let said = fails()?;
                trial.refuse()?;
                match said {
                    None => good.extend(some.into_iter().map(|g| g.id)),
                    Some(why) if some.len() == 1 => undone.push(json!({"id": some[0].id, "place": place(&some[0]), "said": why})),
                    Some(_) => {
                        let (a, b) = some.split_at(some.len() / 2);
                        waiting.extend([b.to_vec(), a.to_vec()]);
                    }
                }
            }
            let good: Vec<String> = good.into_iter().collect();
            done = if good.is_empty() { Trimmed::default() } else { sci_dead::trim(root, Asked { only: &good, ..ask })? };
        }
        if !done.files.is_empty() {
            write(app, &trial, &done)?;
            trial.accept()?;
        }
    }
    let count = |text: &str| text.lines().count() as i64;
    let lines: i64 = done.files.values().map(|(old, new)| count(old) - new.as_deref().map_or(0, count)).sum();
    let files = done.files.values().filter(|f| f.1.is_none()).count();
    let mut out = json!({
        "applied": apply, "all": all || !only.is_empty(), "checked": check.is_some(), "removes": lines, "files": files,
        "gone": done.gone, "kept": done.kept, "open": done.open, "undone": undone, "unknown": unknown, "diff": done.diff(),
    });
    if let Some(warning) = warning {
        out["warning"] = warning.into();
    }
    Ok(out)
}

fn place(g: &Gone) -> String {
    format!("{}:{} {}", g.path, g.line, g.name)
}

/// Never over a file that changed since it was read.
fn write(app: &App, trial: &Trial, done: &Trimmed) -> io::Result<()> {
    let root = app.engine().root();
    let (mut old, mut new): (Files, Files) = Default::default();
    for (path, (was, is)) in &done.files {
        let at = root.join(path);
        if std::fs::read_to_string(&at)? != *was {
            return Err(io::Error::other(format!("{path} changed while it was read: nothing is written")));
        }
        old.push((at.clone(), Some(was.clone())));
        new.push((at, is.clone()));
    }
    trial.write(old, new)
}
