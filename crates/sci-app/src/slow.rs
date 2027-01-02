//! `sci slow`: where work repeats, read in the source. Not what is slow: on the
//! projects where readers had listed the slow places, no order by estimated
//! cost did better than chance. So there is no estimate and no rank in the
//! answer; `sci slow --run` counts.
use crate::App;
use sci_engine::calls::{Calls as Graph, Id, Target};
use sci_engine::{files, parallel, State};
use sci_slow::whole::{alerts, facts, link::Web, pairs};
use sci_slow::{Calls, Finding};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;

/// Longer files are data or were written by a tool.
const LONGEST: usize = 1_000_000;
const ABOUT: &str = "Where work repeats: what starts it, inside which loop. Read in the source, not measured: nothing here proves that a place is slow or worth changing.";

/// Without `all`, only how many places there are: one reader would have changed
/// 13 of 95.
pub fn slow(app: &App, under: Option<&str>, all: bool) -> io::Result<Value> {
    let state = app.engine().refresh(|_, _| {})?;
    let written = under;
    let under = app.scope(&state, written).map_err(io::Error::other)?;
    let web = web(app, &state);
    let mut shown = whole(&under, &web);
    let (more, files) = loops(app, &state, &under);
    // The same place is told once, by what knows more of it.
    let told: Vec<(String, u64)> = shown.iter().flat_map(|a| a["also"].as_array().into_iter().flatten().chain([a])).filter_map(|p| Some((p["path"].as_str()?.to_owned(), p["line"].as_u64()?))).collect();
    shown.extend(more.into_iter().filter(|f| !told.iter().any(|(p, l)| f["path"] == **p && f["line"].as_u64().is_some_and(|x| x.abs_diff(*l) < 3))));
    // Queries first, then as the files come: an order by cost would promise too much.
    shown.sort_by_key(|f| (f["kind"] != "index", f["path"].as_str().unwrap_or("").to_owned(), f["line"].as_u64()));
    let run = tests(app, &state).map(|t| format!("--run \"{t}\""));
    let mut out = if all || shown.is_empty() {
        json!({"about": ABOUT, "found": shown, "left": 0})
    } else {
        let (n, s) = (shown.len(), if shown.len() == 1 { "" } else { "s" });
        // Only a run that counts something is worth giving.
        let measure = run.as_ref().map_or_else(String::new, |r| format!("{r} to measure, "));
        json!({"about": format!("{n} place{s} that may be slow, read in the source and not proven; give {measure}--all to see {}", if n == 1 { "it" } else { "them" }), "found": [], "left": n})
    };
    // Nothing sure: how many the list holds, from the web already read.
    if shown.is_empty() {
        out["may_slow"] = crate::slow_list::count(app, &web, &under).into();
    }
    out["searched"] = json!({"files": files, "not_read": not_read(&state)});
    if let Some(run) = run {
        out["run"] = format!("sci slow {run}").into();
    }
    if let Some(note) = app.narrowed(&under, written) {
        out["note"] = note.into();
    }
    app.from_here(&mut out);
    Ok(out)
}

/// How the tests of a Python project that uses SQLite are started, most likely.
fn tests(app: &App, state: &State) -> Option<String> {
    let root = app.engine().root();
    let python: Vec<&str> = state.files.iter().map(|f| f.path.as_str()).filter(|p| p.ends_with(".py")).collect();
    let names = |p: &str| p.rsplit('/').next().is_some_and(|n| n.starts_with("test_") || n.ends_with("_test.py") || n == "tests.py");
    if !python.iter().any(|p| names(p)) {
        return None;
    }
    let says = |p: &str, word: &str| files::text(&root.join(p)).is_ok_and(|t| t.contains(word));
    if !python.iter().any(|p| says(p, "sqlite")) {
        return None;
    }
    let pytest = root.join("pytest.ini").is_file() || root.join("conftest.py").is_file() || says("pyproject.toml", "pytest") || python.iter().any(|p| names(p) && says(p, "import pytest"));
    Some(if pytest { "python -m pytest" } else if root.join("manage.py").is_file() { "python manage.py test" } else { "python -m unittest" }.into())
}

/// What `slow` did not read: generated files counted with the others left
/// out, and not the languages it reads line by line.
pub(crate) fn not_read(state: &State) -> Option<String> {
    let mut out: Vec<String> = state.unread_except(&sci_slow::around::READ).into_iter().collect();
    if let Some(paths) = state.skipped.get(&files::Skipped::Generated).filter(|p| !p.is_empty()) {
        let named = paths[..paths.len().min(3)].join(", ");
        let more = if paths.len() > 3 { format!(" and {} more", paths.len() - 3) } else { String::new() };
        out.push(format!("{}: {named}{more}", files::Skipped::Generated.word()));
    }
    (!out.is_empty()).then(|| out.join("; "))
}

/// The whole project: its tables, and who calls whom.
pub(crate) fn web(app: &App, state: &State) -> Web {
    let root = app.engine().root();
    let paths: Vec<&str> = state.files.iter().map(|f| f.path.as_str()).filter(|p| !sci_slow::size::elsewhere(p)).collect();
    let text = |path: &str| files::text(&root.join(path)).ok().filter(|s| s.len() <= LONGEST);
    let mut read: Vec<facts::File> = parallel(&paths, |path| {
        let source = text(path)?;
        // Written by a tool: its calls are not read here, however many they are.
        if files::generated(&source) {
            return None;
        }
        let source = &*sci_langs::code(path, &source);
        Some(facts::read(&sci_langs::read(path, source)?, source, path))
    })
    .into_iter()
    .flatten()
    .collect();
    let schemas = files::named(root, |p| p.ends_with(".sql") || p.ends_with(".prisma") || p.ends_with("schema.rb"));
    read.extend(schemas.iter().filter(|p| !sci_slow::size::elsewhere(p)).filter_map(|p| {
        let source = text(p)?;
        // Written by a tool, `schema.rb` is not among the files of the project.
        if p.ends_with(".rb") { Some(facts::read(&sci_langs::read(p, &source)?, &source, p)) } else { Some(facts::define(&source, p)) }
    }));
    read.sort_by(|a, b| a.path.cmp(&b.path));
    read.dedup_by(|a, b| a.path == b.path);
    let inside: HashSet<&str> = read.iter().map(|f| f.path.as_str()).collect();
    targets(&app.engine().calls_among(state, &inside), &mut read);
    let mut web = Web::new(read);
    web.compiled = files::named(root, |p| p.ends_with("package.json")).iter().filter_map(|p| text(p)).any(|s| s.contains("react-compiler"));
    web
}

/// What repeats while `command` runs, counted; `base`: a database whose rows
/// and indexes say what counts, no value of it is read.
pub fn ran(app: &App, command: &[String], all: bool, base: Option<&Path>) -> io::Result<Value> {
    let mut out = crate::ran::run(app.engine().root(), command, all, base, &|| Ok(web(app, &app.engine().refresh(|_, _| {})?)))?;
    app.from_here(&mut out);
    Ok(out)
}

/// What `command` sends to its database on a commit and on the files as they are.
pub fn against(app: &App, command: &[String], commit: &str) -> io::Result<Value> {
    let mut out = crate::ran::against(app.engine().root(), command, commit)?;
    app.from_here(&mut out);
    Ok(out)
}

/// Every piece of work with what repeats it, for whoever chooses among them.
pub fn slow_pairs(app: &App) -> io::Result<Vec<pairs::Pair>> {
    let state = app.engine().refresh(|_, _| {})?;
    Ok(pairs::pairs(&web(app, &state), &|p| !sci_slow::size::aside(p)))
}

/// What needs the whole project.
fn whole(under: &str, web: &Web) -> Vec<Value> {
    let inside = |p: &str| files::below(p, under) && !sci_slow::size::aside(p);
    let place = |p: &alerts::Place| json!({"path": p.path, "line": p.line, "in": p.function});
    alerts::alerts(web, &inside)
        .into_iter()
        // "The same work twice, through these functions": read one by one on public
        // projects, 8 of 40 were true: not told.
        .filter(|a| a.kind != "again")
        .map(|a| {
            let mut out = place(&a.places[0]);
            out["kind"] = a.kind.into();
            out["why"] = a.what.into();
            for (key, text) in [("when", a.when), ("grows", a.grows), ("do", a.fix)] {
                if !text.is_empty() {
                    out[key] = text.into();
                }
            }
            if a.places.len() > 1 {
                out["also"] = a.places[1..].iter().map(place).collect();
            }
            out
        })
        .collect()
}

/// Tells each call which functions of the project it runs.
fn targets(graph: &Graph, files: &mut [facts::File]) {
    let units = &graph.project.units;
    let place: HashMap<&str, u32> = units.iter().enumerate().filter(|(_, u)| !u.library).map(|(i, u)| (&*u.path, i as u32)).collect();
    let mine: HashMap<u32, u32> = files.iter().enumerate().filter_map(|(i, f)| Some((*place.get(f.path.as_str())?, i as u32))).collect();
    // An object is built by the constructor of its class.
    let mut builds: HashMap<Id, Id> = HashMap::new();
    for (f, class) in &graph.project.owners {
        let unit = &units[f.unit as usize];
        if unit.functions.get(f.item as usize).is_some_and(|d| matches!(&*d.name, "__init__" | "constructor" | "initialize" | "__construct")) {
            builds.insert(*class, *f);
        }
    }
    let function = |id: &Id| Some((*mine.get(&id.unit)?, units[id.unit as usize].functions.get(id.item as usize)?.node));
    for file in files.iter_mut() {
        let Some(u) = place.get(file.path.as_str()) else { continue };
        let unit = &units[*u as usize];
        let known: HashMap<u32, usize> = unit.calls.iter().enumerate().map(|(i, c)| (c.node, i)).collect();
        for s in file.sites.iter_mut().filter(|s| !s.mention) {
            let Some(answer) = known.get(&s.at.node).and_then(|i| graph.answers[*u as usize].get(*i)) else { continue };
            let one = |t: &Target| match t {
                Target::Function(id) => function(id),
                Target::Class(id) => function(builds.get(id)?),
                _ => None,
            };
            s.to = match &answer.target {
                Target::OneOf(many) if many.len() < 6 => many.iter().filter_map(one).collect(),
                Target::Unknown(_) => answer.likely.as_ref().and_then(function).into_iter().collect(),
                t => one(t).into_iter().collect(),
            };
        }
    }
}

/// What one loop shows alone; and how many files were read.
fn loops(app: &App, state: &State, under: &str) -> (Vec<Value>, usize) {
    let paths: Vec<&str> = state.files.iter().map(|f| f.path.as_str()).filter(|p| !sci_slow::size::aside(p)).collect();
    let root = app.engine().root();
    let read = |path: &str| {
        let source = files::text(&root.join(path)).ok()?;
        let source = sci_langs::code(path, &source).into_owned();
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
    let inside: Vec<&str> = paths.into_iter().filter(|p| files::below(p, under)).collect();
    let found = parallel(&inside, |path| {
        let (source, tree) = read(path)?;
        Some(sci_slow::explained(&tree, &source, Some(&calls), true).0)
    });
    let list: Vec<(&str, Finding)> = inside.iter().zip(found).flat_map(|(path, f)| f.unwrap_or_default().into_iter().map(move |f| (*path, f))).collect();
    let shown = list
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
    (shown, inside.len())
}
