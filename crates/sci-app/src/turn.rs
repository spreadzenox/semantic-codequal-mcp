//! What a turn leaves written twice, said once, when the agent is about to stop.
//!
//! In six projects of fifty requests each, what `check` told after the edits was still there at the end of the request:
//! 69 of 75 alerts, 421 of 430 of the small ones. So it is said again as the thing left to do, and only what is
//! seldom wrong: what `check` alerts on, and the same code, of functions this session wrote.
use crate::apart::{self, apart, Copy};
use crate::hook::{built, kept, settled, uncallable, Memory};
use sci_app::{App, ALERT};
use sci_dup::diff::Swap;
use sci_dup::is_test;
use sci_dup::record::What;
use sci_engine::files::text;
use sci_engine::reuse::{names, Candidate, Written, WORTH};
use sci_engine::Functions;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

/// Lines at most: whoever left more asks `check`.
const LINES: usize = 6;

/// Lines that differ, for the whole answer, and what is said with them at most: pairs of a family, names, stretches that are the same.
const ROOM: usize = 48;
const PAIRS: usize = 3;
const NAMES: usize = 8;
const ROWS: usize = 3;

/// The key under which a lost name is told once.
fn told_key(lost_name: &sci_dead::Lost) -> String {
    format!("names:{}:{}:{}", lost_name.path, lost_name.line, lost_name.name)
}

/// Lost names of the files this session wrote, those not told yet.
fn lost_names(app: &App, files: &HashMap<&str, HashMap<&str, usize>>, memory: &Memory) -> Vec<sci_dead::Lost> {
    let paths: Vec<String> = files.keys().map(|p| (*p).to_owned()).collect();
    if paths.is_empty() {
        return Vec::new();
    }
    let Ok(base) = app.engine().since("HEAD") else { return Vec::new() };
    sci_dead::lost(app.engine().root(), &base, &paths).into_iter().filter(|l| !memory.told.contains(&told_key(l))).collect()
}

/// The answer that keeps the agent at work for lost names alone.
fn names_answer(list: &[sci_dead::Lost]) -> Value {
    json!({"decision": "block", "reason": format!("sci: before you stop, {}\nThen stop; this is said once.", sci_dead::block(list))})
}

/// What becomes of the lines that differ. Of 17 merges, 5 had changed what one side did.
const DIFFERS: &str = " Each place must still do exactly what it does now, also at the end, on an error and with nothing to work on: \
    a line that differs becomes a parameter or stays with its caller, it is never dropped nor given to the other.";

/// Before the first write of a session to a file: the functions it has, which this session did not write.
pub fn before<'a>(app: &App, session: &str, functions: Option<&Functions>, paths: impl Iterator<Item = &'a str>) {
    let file = kept(app, session, 'w');
    let known = std::fs::read_to_string(&file).unwrap_or_default();
    let mut more = String::new();
    for path in paths.filter(|p| !known.lines().any(|l| l == *p)) {
        more += &format!("{path}\n");
        let known = functions.and_then(|all| all.files.iter().find(|f| *f.0 == *path));
        let there = match known {
            Some((_, outline)) => outline.functions.iter().map(|f| f.name.clone()).collect(),
            None => names(path, &text(&app.engine().root().join(path)).unwrap_or_default()),
        };
        there.iter().for_each(|name| more += &format!("\t{name}\n"));
    }
    if !more.is_empty() && file.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) {
        let _ = std::fs::write(&file, known + &more);
    }
}

/// The answer that keeps the agent at work, or nothing.
pub fn left(app: &App, call: &Value, session: &str, memory: &mut Memory) -> Option<Value> {
    // It goes on because of a hook already: never twice in a row.
    if call["stop_hook_active"] == true {
        return None;
    }
    let had = std::fs::read_to_string(kept(app, session, 'w')).ok()?;
    let mut files: HashMap<&str, HashMap<&str, usize>> = HashMap::new();
    let mut path = "";
    for line in had.lines() {
        match line.strip_prefix('\t') {
            Some(name) => { *files.entry(path).or_default().entry(name).or_insert(0) += 1; }
            None => { path = line; files.entry(path).or_default(); }
        }
    }
    let lost_names = lost_names(app, &files, memory);
    // No write waits: what was changed too much to be at hand is read again.
    let ready = match app.ready(|_, _| {}) {
        Ok(ready) => ready,
        Err(_) if lost_names.is_empty() => return None,
        Err(_) => {
            memory.told.extend(lost_names.iter().map(told_key));
            return memory.save().map(|_| names_answer(&lost_names));
        }
    };
    let functions = &ready.functions;
    let mut wrote = HashSet::new();
    for (path, outline) in &functions.files {
        let Some(had) = files.get(&**path).filter(|_| !is_test(path)) else { continue };
        // One more of a name than there was is written here, even under a name that was there.
        let mut seen: HashMap<&str, usize> = HashMap::new();
        for f in outline.functions.iter().filter(|f| f.end_line + 1 - f.start_line >= WORTH) {
            let n = seen.entry(f.name.as_str()).or_insert(0);
            *n += 1;
            if *n > had.get(f.name.as_str()).copied().unwrap_or(0) && !memory.told.contains(&format!("end:{path}:{}", f.name)) {
                wrote.insert((path.to_string(), (f.start_line, f.end_line)));
            }
        }
    }
    if wrote.is_empty() {
        if lost_names.is_empty() {
            return None;
        }
        memory.told.extend(lost_names.iter().map(told_key));
        return memory.save().map(|_| names_answer(&lost_names));
    }
    let mut written = app.engine().written_twice(functions, &wrote, 1);
    written.retain(|w| !uncallable(&w.path, &w.name));
    let pairs: Vec<(&Written, &Candidate)> = written.iter().filter_map(|w| Some((w, worth(w)?))).filter(|(w, c)| !built(&w.path, &c.path) && !settled(app, (&w.path, None), &c.path) && !functions.mirrored(&w.path, &c.path)).collect();
    let families = families(&pairs);
    if families.is_empty() {
        if lost_names.is_empty() {
            return None;
        }
        memory.told.extend(lost_names.iter().map(told_key));
        return memory.save().map(|_| names_answer(&lost_names));
    }
    memory.told.extend(pairs.iter().map(|(w, _)| format!("end:{}:{}", w.path, w.name)));
    memory.told.extend(lost_names.iter().map(told_key));
    // Not remembered, not said: it must never hold the agent twice for the same.
    memory.save()?;
    let more = if families.len() > LINES { format!("\n- and {} more: `sci check`", families.len() - LINES) } else { String::new() };
    let mut room = ROOM;
    let (lines, shown): (Vec<String>, Vec<bool>) = families.iter().take(LINES).map(|f| told(app, f, &mut room)).unzip();
    let (differs, both) = if shown.contains(&true) { (DIFFERS, "Where that cannot be, or where") } else { ("", "Where") };
    let names = if lost_names.is_empty() { " ".to_owned() } else { format!("\n{}\n", sci_dead::block(&lost_names)) };
    Some(json!({"decision": "block", "reason": format!(
        "sci: before you stop, this code you wrote is in the project twice:\n{}{more}\nKeep one and call it from the other places.{differs} \
         {both} a later change to one should not reach the other, leave both.{names}Then stop; this is said once.",
        lines.join("\n"),
    )}))
}

/// What is told of a function: of the measured kinds of repeats, the two that readers most often want in one place.
fn worth(w: &Written) -> Option<&Candidate> {
    let same = |c: &&Candidate| c.same_code() && !c.calls && c.twin.is_none() && c.compared.as_ref().is_some_and(|d| d.statements() >= WORTH as f32);
    w.worth(ALERT).or_else(|| w.candidates.first().filter(same)).filter(|c| !is_test(&c.path))
}

/// A place of a family: file, first line, name.
type Place<'a> = (&'a str, u32, &'a str);

/// Copies of one another: all the same, their places, and the pairs that joined them.
#[derive(Default)]
struct Family<'a> {
    same: bool,
    places: Vec<Place<'a>>,
    pairs: Vec<(&'a Written, &'a Candidate)>,
}

/// The places that hold the same, together.
fn families<'a>(pairs: &[(&'a Written, &'a Candidate)]) -> Vec<Family<'a>> {
    let mut families: Vec<Family> = Vec::new();
    for (w, c) in pairs {
        let two: [Place; 2] = [(&w.path, w.lines.0, &w.name), (&c.path, c.lines.0, &c.name)];
        let (joined, apart): (Vec<_>, Vec<_>) = families.into_iter().partition(|f| two.iter().any(|p| f.places.contains(p)));
        families = apart;
        let mut family = Family { same: c.same_code(), ..Family::default() };
        for other in joined {
            family.same &= other.same;
            family.places.extend(other.places);
            family.pairs.extend(other.pairs);
        }
        for place in two {
            if !family.places.contains(&place) {
                family.places.push(place);
            }
        }
        let known = |x: &Written, y: &Candidate| (&*x.path, x.lines) == (&*c.path, c.lines) && (&*y.path, y.lines) == (&*w.path, w.lines);
        if !family.pairs.iter().any(|(x, y)| known(x, y)) {
            family.pairs.push((*w, *c));
        }
        families.push(family);
    }
    families
}

/// One line for a family, then what its copies do not share, `room` lines at most.
fn told(app: &App, family: &Family, room: &mut usize) -> (String, bool) {
    let mut line = format!("- {}: ", if family.same { "the same code" } else { "nearly the same code" });
    for (i, (path, at, name)) in family.places.iter().take(4).enumerate() {
        let _ = write!(line, "{}`{name}` {path}:{at}", if i > 0 { ", " } else { "" });
    }
    if family.places.len() > 4 {
        let _ = write!(line, " and {} more", family.places.len() - 4);
    }
    let mut shown = false;
    for (w, c) in family.pairs.iter().filter(|(_, c)| !c.same_code()).take(PAIRS) {
        let whole = |path: &str| text(&app.engine().root().join(path)).unwrap_or_default();
        let (left, right) = (whole(&w.path), whole(&c.path));
        let swaps = || c.compared.iter().flat_map(|d| &d.diff.swaps).filter(|s| s.what != Some(What::Literal));
        let mut names = apart::renamed(swaps().map(|s| (&*s.a, &*s.b)));
        // Its own locals mean nothing outside of a function. The other names are said, or stay in the lines: read once, in its line.
        let is = |n: &(&str, &str), what: &dyn Fn(&Swap) -> bool| swaps().any(|s| (&*s.a, &*s.b) == *n && what(s));
        let own = |n: &(&str, &str)| is(n, &|s| s.what == Some(What::Local));
        names.retain(|n| own(n) || is(n, &|s| s.times > 1));
        names.sort_by_key(|n| !own(n));
        let locals = names.iter().filter(|n| own(n)).count();
        names.truncate(locals + NAMES);
        let found = apart(&Copy::of(&w.name, &left, w.lines), &Copy::of(&c.name, &right, c.lines), &names);
        let (a, b) = (side(&w.path, &w.name, &c.name), side(&c.path, &c.name, &w.name));
        if found.lines.is_empty() && names.len() == locals {
            continue;
        }
        shown = true;
        if names.len() > locals {
            let _ = write!(line, "\n  names in `{a}` / in `{b}`: {}", names[locals..].iter().map(|(a, b)| format!("`{a}` / `{b}`")).collect::<Vec<_>>().join(", "));
        }
        if found.lines.len() > *room {
            // The first of many lines would pass for all.
            let same: Vec<String> = found.same.iter().take(ROWS).map(|(x, y)| format!("{}-{} and {}-{}", x.0, x.1, y.0, y.1)).collect();
            let same = if same.is_empty() { "read both".to_owned() } else { format!("read both, and share no more than what is the same, lines {}", same.join(", ")) };
            let _ = write!(line, "\n  {} lines are in one of the two only, too many to show. If you merge them, {same}.", found.lines.len());
        } else if !found.lines.is_empty() {
            *room -= found.lines.len();
            let _ = write!(line, "\n  only in `{a}` (-), only in `{b}` (+):\n```diff\n{}\n```", found.lines.join("\n"));
        }
    }
    (line, shown)
}

/// The name, or the file when both have the same name.
fn side<'a>(path: &'a str, name: &'a str, other: &str) -> &'a str {
    if name == other { path } else { name }
}
