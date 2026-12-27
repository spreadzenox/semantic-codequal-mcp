//! `sci slow`: work that grows faster than the data. For who asks: on projects
//! never seen, readers would have acted on one alert in four.
use crate::App;
use sci_engine::parallel;
use sci_slow::{Calls, Finding};
use serde_json::{json, Value};
use std::io;

/// Longer files are data or were written by a tool.
const LONGEST: usize = 1_000_000;

/// `all`: also what is slow only on data that nothing shows to be large.
pub fn slow(app: &App, under: &str, all: bool) -> io::Result<Value> {
    let state = app.engine().refresh(|_, _| {})?;
    let paths: Vec<&str> = state.files.iter().map(|f| f.path.as_str()).filter(|p| !sci_slow::size::aside(p)).collect();
    let root = app.engine().root();
    let read = |path: &str| {
        let source = String::from_utf8(std::fs::read(root.join(path)).ok()?).ok()?;
        let tree = (source.len() <= LONGEST).then(|| sci_langs::read(path, &source))??;
        Some((source, tree))
    };
    // The models of the whole project first, then the functions that ask for
    // their rows. Trees are read again rather than all kept.
    let mut calls = Calls::default();
    for part in parallel(&paths, |path| {
        let mut one = Calls::default();
        if let Some((source, tree)) = read(path) {
            one.learn(&tree, &source);
        }
        one
    }) {
        calls.merge(part);
    }
    let asked = parallel(&paths, |path| read(path).map_or_else(Vec::new, |(source, tree)| calls.asked(&tree, &source, path)));
    calls.ask(asked.into_iter().flatten());
    let inside: Vec<&str> = paths.into_iter().filter(|p| std::path::Path::new(p).starts_with(under)).collect();
    let found = parallel(&inside, |path| {
        let (source, tree) = read(path)?;
        if !all && sci_slow::seldom(path) {
            return None;
        }
        Some(sci_slow::explained(&tree, &source, Some(&calls), all).0)
    });
    let mut list: Vec<(&str, Finding)> =
        inside.iter().zip(found).flat_map(|(path, f)| f.into_iter().flatten().map(|f| (*path, f))).collect();
    let saved = |f: &Finding| {
        let (now, then) = f.gain.at(f.expected);
        now - then
    };
    list.sort_by(|a, b| saved(&b.1).total_cmp(&saved(&a.1)));
    let shown: Vec<Value> = list
        .iter()
        .map(|(path, f)| {
            let mut out = json!({"path": path, "line": f.line, "in": f.function, "kind": f.kind, "why": f.message});
            if let sci_slow::Same::Checked { worlds } = f.same {
                out["checked"] = format!("the fix gives the same results in {worlds} generated situations").into();
            }
            if let Some(provided) = &f.provided {
                out["provided"] = provided.clone().into();
            }
            if !f.fix.is_empty() {
                out["fix"] = json!(f.fix);
            }
            out
        })
        .collect();
    Ok(json!({"found": shown, "searched": {"files": inside.len()}}))
}
