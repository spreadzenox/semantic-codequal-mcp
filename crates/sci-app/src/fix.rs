//! `sci fix`: duplicates taken out of the project, one correction at a time.
use crate::checker::{Checker, Verdict};
use crate::measured;
use crate::trial::{self, Files, Trial};
use crate::App;
use sci_engine::files::below;
use sci_engine::copies::Family;
use sci_engine::files;
use sci_fix::{Edit, Fix, Project, SAME_SIZE};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::io;
use std::time::{Duration, Instant};

/// What no correction may hide: it was read again and compared, never built.
pub const UNBUILT: &str = "not built by sci: build and test after it, or give your command with --check";

/// The same when each says what a compiler made of it.
const UNTESTED: &str = "no test has run: make again what is generated from these files and run yours, or give your command with --check";

/// What to do, in words, when the name of the shared function is sci's own.
const WORDS: &str = "share what they repeat in one function: `sci fix` writes it once you give a name";

/// Lines of a correction sent to an agent; a longer one is read with `sci fix`.
const SHOWN: usize = 120;
/// Corrections written at once: more is not read by anyone.
const MOST: usize = 50;
/// No new place is looked at after this long, the command of `--check` not counted:
/// an agent does not wait more for an answer. A project may hold 15,000 of them.
const LONGEST: Duration = Duration::from_secs(120);

/// For `--check`: the tools of this machine, those that run code of the project too; or none.
const AUTO: &str = "auto";
const NO: &str = "no";

/// Whether one of the places of a family is in a folder, or is this file.
pub fn inside(family: &Family, under: &str) -> bool {
    family.places.iter().any(|p| below(&p.path, under))
}

/// Whether a correction in one file adds a function and makes the code no
/// shorter. One that still asks something is a question, as always.
fn not_shorter(fix: &Fix, all: bool) -> bool {
    fix.added.is_some() && fix.removed <= 0 && fix.open.as_ref().is_none_or(|o| all && o.types.is_empty())
        && fix.edits.first().is_some_and(|first| fix.edits.iter().all(|e| e.path == first.path))
}

/// The correction of a family, for the answer to an agent. `fresh`: the file and
/// the name of a function just written, that is not the one to keep. `name`: the
/// one chosen for the function that the correction adds.
pub fn said(project: &Project, family: &Family, fresh: Option<(&str, &str)>, name: Option<&str>, into: &mut Value) -> Option<Fix> {
    let fix = match name {
        Some(name) => project.propose_as(family, name),
        None => project.propose_but(family, fresh),
    };
    let known = fix.as_ref().ok().and_then(|f| f.unsure);
    let unsure = known.is_some();
    let doubt = fix.as_ref().ok().and_then(|f| f.doubt.clone());
    let open = fix.as_ref().ok().and_then(|f| f.open.clone());
    // A name of sci's own making, told to whoever just wrote the function: no
    // patch with it, only what to do in words.
    let unnamed = fresh.is_some() && fix.as_ref().is_ok_and(|f| f.added.is_some() && f.open.as_ref().is_some_and(|o| !o.named));
    let how = match &fix {
        Ok(f) if unnamed => WORDS,
        Ok(f) => f.why.as_str(),
        _ => "",
    };
    match &fix {
        Ok(fix) => {
            into["correction"] = json!({"removes": fix.removed, "how": how});
            match fix.shown() {
                Some(_) if unnamed => {}
                Some(diff) if diff.lines().count() > SHOWN => into["correction"]["diff"] = "long: run `sci fix`".into(),
                Some(diff) => into["correction"]["diff"] = diff.into(),
                None => {}
            }
            if !fix.left.is_empty() {
                into["correction"]["left"] = fix.left.clone().into();
            }
            if !fix.comments.is_empty() {
                into["correction"]["comments"] = fix.comments.clone().into();
            }
        }
        Err(why) => {
            into["no_correction"] = why.clone().into();
            // Enough to write it by hand.
            into["brief"] = json!(project.brief(family));
        }
    }
    if let Some(doubt) = doubt {
        into["correction"]["doubt"] = doubt.into();
    }
    if let Some(open) = open.filter(|_| !unnamed) {
        let id = project.id(family);
        let head = ask(&id, &open, family.places[0].path.ends_with(".py"));
        let unread = unread(&open, &family.places[0].path, family.places[0].lines.0);
        let types = if unread.is_empty() { String::new() } else { format!("; {}", unread.join("; ")) };
        let more = hints(&json!(open), known);
        let what = if open.named { format!("you know better than sci where {} belongs: say it", open.name) } else { format!("you know better than its words what {} does: give it its name{types}", open.name) };
        let before = asked_values(&open.values, &open.differs);
        let before = if before.is_empty() { String::new() } else { format!("{}\n", before.join("\n")) };
        into["correction"]["choose"] = format!("{before}{what}, `name`: \"{head}\" here or `sci fix --name '{head}'`{more}").into();
        into["correction"]["names"] = open.names.into();
    }
    if into["correction"].is_object() {
        into["correction"]["caution"] = if unsure { format!("{UNBUILT}. Too many of its language were wrong in our measures: a compiler is not enough, run the tests").into() } else { UNBUILT.into() };
    }
    fix.ok()
}

/// The advice that goes with a correction, when the two are one change: `None` when the correction does less than what `alert`
/// tells of the function at its place, as when it only shares the lines that clean up.
pub fn advice(app: &App, fix: &Fix, alert: &Value) -> Option<String> {
    if fix.added.is_some() && fix.open.as_ref().is_some_and(|o| !o.named) {
        // One that takes out no line is not worth more than what is told.
        if fix.removed <= 0 {
            return None;
        }
        let name = alert["name"].as_str().unwrap_or("it");
        return Some(match alert["repeats"]["name"].as_str() {
            Some(repeats) => format!("share what `{name}` repeats with `{repeats}` in one function: `sci fix` writes it once you give a name."),
            None => "share what they repeat in one function: `sci fix` writes it once you give a name.".to_owned(),
        });
    }
    let told = alert["fix"].as_str().unwrap_or("");
    if fix.added.is_none() && (told.starts_with("Call ") || told.starts_with("Give ")) {
        return Some(told.to_owned());
    }
    let (path, first, last) = (alert["path"].as_str()?, alert["lines"][0].as_u64()?, alert["lines"][1].as_u64()?);
    let source = files::text(&app.engine().root().join(path)).ok()?;
    let line = |at: usize| source.as_bytes()[..at.min(source.len())].iter().filter(|b| **b == b'\n').count() as u64 + 1;
    let gone: u64 = fix.edits.iter().filter(|e| e.path == path && e.end > e.start).map(|e| (line(e.start), line(e.end))).filter(|(a, z)| *a >= first && *z <= last + 1).map(|(a, z)| z - a + 1).sum();
    let way = if fix.shown().is_some() { "As below" } else { "One change does it" };
    (2 * gone >= last - first + 1).then(|| format!("{way}: {}.", fix.why))
}

/// What a compiler of this machine makes of the correction just said.
pub fn compiled(app: &App, project: &Project, family: &Family, name: &str, into: &mut Value) {
    let Ok(fix) = project.propose_as(family, name) else { return };
    let Ok((old, new)) = texts(app, &fix.edits) else { return };
    if fix.open.is_some_and(|o| !o.types.is_empty()) {
        return;
    }
    let verdict = Checker::new(app.engine().root(), false).judge(&old, &new);
    match &verdict {
        Verdict::Wrong { .. } => {
            into["no_correction"] = format!("not given, {}", verdict.told()).into();
            into["refused"] = into["correction"]["diff"].take();
            into.as_object_mut().map(|o| o.remove("correction"));
        }
        _ if fix.unsure.is_some() => into["correction"]["caution"] = format!("{}. Too many of its language were wrong in our measures: a compiler is not enough, run the tests", verdict.told()).into(),
        _ => into["correction"]["caution"] = verdict.told().into(),
    }
}

/// The types that are asked for, and where they are not read.
fn unread(open: &sci_fix::Open, path: &str, line: u32) -> Vec<String> {
    open.types
        .iter()
        .map(|t| {
            if t == "->" {
                format!("the type of what it gives at {path}:{line} is not read")
            } else {
                format!("the type of `{t}` at {path}:{line} is not read")
            }
        })
        .collect()
}

/// What to write to have it: `1a2b=<name>`, with the types it needs, the values
/// that one place alone names, and the line that its neighbours have.
fn ask(id: &str, open: &sci_fix::Open, python: bool) -> String {
    let typed = |v: &String| if open.types.contains(v) { ": <type>" } else { "" };
    let better = |v: &String| if open.values.contains(v) { " as <better name>" } else { "" };
    let more = open.types.iter().filter(|t| *t != "->" && !open.values.contains(t));
    let values: Vec<String> = open.values.iter().chain(more).map(|v| format!("{v}{}{}", better(v), typed(v))).collect();
    let gives = match &open.gives[..] {
        _ if !open.types.iter().any(|t| t == "->") => String::new(),
        [_, _, ..] => {
            let each = open.gives.iter().map(|g| format!("<type of {g}>")).collect::<Vec<_>>().join(", ");
            if python { format!(" -> tuple[{each}]") } else { format!(" -> ({each})") }
        }
        _ => " -> <type>".into(),
    };
    let list = if values.is_empty() && gives.is_empty() { String::new() } else { format!("({})", values.join(", ")) };
    let line = if open.said { " // <one line: what it does>" } else { "" };
    let private = if open.name.starts_with('_') { "_" } else { "" };
    let name = if open.named { open.name.clone() } else { format!("{private}<name>") };
    let home = if open.homes.is_empty() { "" } else { " in <file>" };
    format!("{id}={name}{list}{gives}{home}{line}")
}

/// One line for each value that needs a better name, before it is asked
/// for: what the value is. More than two are said in one line in all.
pub fn asked_values(values: &[String], differs: &[String]) -> Vec<String> {
    if values.len() > 2 {
        let names = values.iter().map(|v| format!("`{v}`")).collect::<Vec<_>>().join(", ");
        return vec![format!("{names}: values that differ between the places, or that the new function receives, under names that say one place only")];
    }
    values
        .iter()
        .map(|v| {
            if differs.contains(v) {
                format!("`{v}`: what differs between the places, under a name that says one place only")
            } else {
                format!("`{v}`: a value the new function receives, under a name that says one place only")
            }
        })
        .collect()
}

/// What the question is about, in words: what the head alone does not say.
fn hints(open: &Value, unsure: Option<&sci_fix::Unsure>) -> String {
    let mut out = String::new();
    if let Some(u) = unsure {
        out += &format!("; in {} it is written only with --check \"<your build and test command>\"", u.name);
    }
    let list = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).map(|v| format!("`{v}`")).collect::<Vec<_>>().join(", ");
    if open["homes"].as_array().is_some_and(|v| !v.is_empty()) {
        // Python finds a new file beside those that take it, or in a package.
        let python = open["homes"][0].as_str().is_some_and(|p| p.ends_with(".py"));
        let new = if python { "or another file that they can import, new or not" } else { "or another file, new or not" };
        out += &format!("; where it goes is a choice: {}, {new}; if it belongs in none, leave the copies", list(&open["homes"]));
    }
    if open["values"].as_array().is_some_and(|v| !v.is_empty()) {
        out += &format!("; {} may say one of the places only: name it for all, or leave it out", list(&open["values"]));
    }
    if open["said"] == true {
        out += "; the functions around it say what they do: so should this one, after `//`";
    }
    if let Some(ends) = open["ends"].as_str() {
        out += &format!("; it ends with `{ends}`: the name should not hide it");
    }
    out
}

/// Files that git could not give back as they are.
pub(crate) fn unsaved(app: &App) -> io::Result<HashSet<String>> {
    let why = || io::Error::other("--apply needs a git repository: a correction must be easy to undo");
    let out = files::git(app.engine().root(), &["status", "--porcelain", "-z", "--untracked-files=all", "--no-renames", "."]).ok_or_else(why)?;
    let prefix = files::git(app.engine().root(), &["rev-parse", "--show-prefix"]).ok_or_else(why)?;
    let prefix = String::from_utf8_lossy(&prefix).trim_end().to_owned();
    let path = |line: &[u8]| Some(String::from_utf8_lossy(line.get(3..)?).strip_prefix(&prefix)?.to_owned());
    Ok(out.split(|b| *b == 0).filter_map(path).collect())
}

/// Corrections of what the project holds several times, the largest first.
/// With `apply` they are written one after the other, the project read again
/// once no other file has a correction, and never over changes that are not committed: those that the same
/// call shows without `apply`, not what they make possible. What `check` (a
/// command of the user) does not accept is taken back; without it, what is in
/// a language of `sci_fix::UNSURE` is only shown. With `names`, the name chosen
/// for each correction that asked for one, by its id: these and no other.
pub fn fix(app: &App, under: Option<&str>, all: bool, apply: bool, check: Option<&str>, names: &[(String, String)]) -> io::Result<Value> {
    fix_within(app, under, all, apply, check, names, LONGEST)
}

/// The same, with the time that it may take.
pub fn fix_within(app: &App, under: Option<&str>, all: bool, apply: bool, check: Option<&str>, names: &[(String, String)], longest: Duration) -> io::Result<Value> {
    let warning = if apply { trial::take_back(app)? } else { trial::left(app) };
    let out = corrections(app, under, all, apply, check, names, longest).map(|mut out| {
        app.from_here(&mut out);
        out
    });
    match (out, warning) {
        (Ok(mut out), Some(warning)) => {
            out["warning"] = app.told_from_here(&warning, &mut Default::default()).into();
            Ok(out)
        }
        (Err(why), Some(warning)) => Err(io::Error::other(format!("{warning}; {why}"))),
        (out, None) => out,
    }
}

/// A correction already shown, for when another says the same.
#[derive(Clone)]
struct Written {
    id: String,
    worth: Option<u8>,
    known: (Vec<(String, String)>, String),
    places: Value,
    removed: i64,
    fresh: Vec<String>,
    ranges: Vec<(String, usize, usize)>,
}

/// Do two corrections write over the same places? An insertion inside what
/// the other replaces counts, as two insertions at one point do.
fn overlaps(a: &[(String, usize, usize)], b: &[(String, usize, usize)]) -> bool {
    a.iter().any(|(path, start, end)| {
        b.iter().any(|(other, from, to)| {
            path == other && (*start < *to && *from < *end || *start == *end && *from <= *start && *start <= *to || *from == *to && *start <= *from && *from <= *end)
        })
    })
}

/// The same correction apart from the names it gives and its id: what it takes
/// out, word for word, and what it puts in, name for name.
fn signature(edits: &[Edit], name: &str, id: &str) -> String {
    let plain = |s: &str| {
        let mut s = s.to_owned();
        if !name.is_empty() {
            s = s.replace(name, "{name}");
        }
        if !id.is_empty() {
            s = s.replace(id, "{id}");
        }
        s
    };
    let mut gone: Vec<(String, usize, usize, String)> = Vec::new();
    let mut put: Vec<(String, String)> = Vec::new();
    let mut taken: Vec<String> = Vec::new();
    for e in edits {
        if e.start == usize::MAX {
            taken.push(plain(&e.text));
        } else if e.end > e.start {
            gone.push((e.path.clone(), e.start, e.end, plain(&e.text)));
        } else {
            put.push((e.path.clone(), untokened(&plain(&e.text))));
        }
    }
    gone.sort();
    put.sort();
    taken.sort();
    format!("{gone:?}\n{put:?}\n{taken:?}")
}

/// One placeholder for each name, in the order they appear; numbers stay.
fn untokened(s: &str) -> String {
    let mut out = String::new();
    let mut seen: Vec<&str> = Vec::new();
    let mut chars = s.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c.is_ascii_alphabetic() || c == '_' || c == '$' {
            let mut end = i + c.len_utf8();
            while let Some(&(_, n)) = chars.peek() {
                if n.is_ascii_alphanumeric() || n == '_' || n == '$' {
                    end += n.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            let word = &s[i..end];
            let at = seen.iter().position(|w| *w == word).unwrap_or_else(|| {
                seen.push(word);
                seen.len() - 1
            });
            out.push_str(&format!("${at}"));
        } else {
            out.push(c);
        }
    }
    out
}

fn corrections(app: &App, under: Option<&str>, all: bool, apply: bool, check: Option<&str>, names: &[(String, String)], longest: Duration) -> io::Result<Value> {
    if let Some((id, _)) = names.iter().enumerate().find(|(i, n)| names[..*i].iter().any(|o| o.0 == n.0)).map(|n| n.1) {
        return Err(io::Error::other(format!("{id} is given two names")));
    }
    let asked = under;
    let under = &app.scope(&app.ready(|_, _| {})?.state, asked).map_err(io::Error::other)?;
    // The time of the user's command is not ours.
    let (began, theirs) = (Instant::now(), std::cell::Cell::new(Duration::ZERO));
    let shown: Option<BTreeMap<String, Value>> = if apply && names.is_empty() {
        let seen = corrections(app, asked, all, false, None, names, longest / 2)?;
        let list = ["fixes", "questions"].iter().flat_map(|key| seen[*key].as_array().into_iter().flatten());
        Some(list.map(|f| (f["id"].as_str().unwrap_or("").to_owned(), f["places"].clone())).collect())
    } else {
        None
    };
    let mut after = HashSet::new();
    let trial = apply.then(|| Trial::new(app)).transpose()?;
    let unsaved = if apply { trial::not_ours(app)? } else { HashSet::new() };
    let fails = |command: &str| {
        let start = Instant::now();
        let said = passes(&app.folder(), command).map(|p| p.err());
        theirs.set(theirs.get() + start.elapsed());
        said
    };
    let mut stopped = None;
    // What is asked for, or about to be written, a compiler of this machine reads first.
    let (auto, no) = (check == Some(AUTO), check == Some(NO));
    let check = check.filter(|c| ![AUTO, NO].contains(c));
    let mut checker = (auto || check.is_none() && !no && (apply || !names.is_empty())).then(|| Checker::new(app.engine().root(), auto));
    if let Some(command) = check {
        if !apply {
            return Err(io::Error::other("--check needs --apply: it judges what is written"));
        }
        if let Some(why) = fails(command)? {
            return Err(io::Error::other(format!("`{command}` fails before any correction, it can judge none: {why}")));
        }
    }
    let (mut held, mut held_why) = (BTreeMap::new(), String::new());
    let (mut fixes, mut undone, mut refused, mut removed): (Vec<Value>, Vec<Value>, BTreeMap<_, Value>, _) = (Vec::new(), Vec::new(), BTreeMap::new(), 0);
    let (mut questions, mut met): (BTreeMap<_, Value>, _) = (BTreeMap::new(), HashSet::new());
    let mut written: BTreeMap<String, Written> = BTreeMap::new();
    // What this run has written, to put back if a later write fails.
    let mut accepted: Vec<Files> = Vec::new();
    'again: loop {
        let ready = app.ready(|_, _| {})?;
        let project = Project::new(app.engine(), &ready.state);
        let (mut done, mut there) = (HashSet::new(), HashSet::new());
        let mut made: HashSet<String> = HashSet::new();
        // Reading the project again takes seconds: it waits until nothing is left to correct
        // away from the files just written, and from those they now call.
        let (mut touched, mut added_here): (HashSet<String>, HashSet<String>) = Default::default();
        let mut families = app.engine().copies(&ready.state, &ready.functions, all);
        let size = measured::Size::of(&families);
        if !names.is_empty() {
            // Told together with others by `sci duplicates` and `sci clean`, a family has another id than alone.
            let ids: HashSet<String> = families.iter().map(|f| project.id(f)).collect();
            if names.iter().any(|n| !ids.contains(&n.0)) {
                let more = crate::tools::told(app, &ready, under).into_iter().filter(|f| !ids.contains(&project.id(f)));
                families.extend(more.map(|f| Family { within: None, ..f }));
            }
        }
        let total = families.len();
        for (n, family) in families.into_iter().enumerate() {
            if names.is_empty() && began.elapsed().saturating_sub(theirs.get() + checker.as_ref().map_or(Duration::ZERO, |c| c.spent)) >= longest {
                let more = if fixes.is_empty() || !apply { "give a folder to look at the rest" } else { "run it again for the rest, or give a folder" };
                // Those of the passes before too: each correction starts another.
                let seen = n.max(refused.len() + held.len() + questions.len() + fixes.len());
                stopped = Some(format!("stopped after {} s, the largest first: {seen} of {total} repetitions looked at; {more}", longest.as_secs()));
                break;
            }
            // Its code goes with the family that holds it.
            if family.within.is_some_and(|f| done.contains(&f)) {
                continue;
            }
            if names.is_empty() && !(all || family.likely()) || !inside(&family, under) {
                continue;
            }
            if family.places.iter().any(|p| touched.contains(&p.path)) {
                continue;
            }
            let id = project.id(&family);
            // How often such a family is worth merging, whoever writes it.
            let worth = measured::family(&family, size).map(|r| r.worth);
            let chosen = names.iter().find(|n| n.0 == id).map(|n| n.1.as_str());
            if !names.is_empty() && chosen.is_none() {
                continue;
            }
            met.insert(id.clone());
            // Lines move when something above is corrected; names do not.
            let known = (family.places.iter().map(|p| (p.path.clone(), p.name.clone())).collect::<Vec<_>>(), id.clone());
            there.insert(known.clone());
            if refused.contains_key(&known) || held.contains_key(&known) || questions.contains_key(&known) {
                continue;
            }
            // As they were shown: the lines may have moved since.
            let places = shown.as_ref().and_then(|s| s.get(&id)).cloned().unwrap_or_else(|| family.places.iter().map(|p| format!("{}:{} {}", p.path, p.lines.0, p.name)).collect());
            let fix = match chosen {
                Some(name) => project.propose_as(&family, name),
                None => project.propose(&family),
            };
            if fix.as_ref().is_ok_and(|f| f.edits.iter().any(|e| touched.contains(&e.path)) || f.added.as_ref().is_some_and(|a| added_here.contains(a))) {
                continue;
            }
            let fix = fix.and_then(|fix| match fix.edits.iter().find(|e| unsaved.contains(&e.path)) {
                Some(edit) => Err(format!("{} has changes that are not committed, and not all of them are from sci: commit them first, or write this one by hand", edit.path)),
                None => Ok(fix),
            });
            let Fix { diff, removed: lines, why, left, comments, edits, unsure, doubt, open, added, .. } = match fix {
                // No shorter, and not asked for by its name.
                Ok(fix) if chosen.is_none() && not_shorter(&fix, all) => {
                    let brief = project.brief(&family);
                    refused.insert(known, json!({"places": places, "worth": worth, "why": SAME_SIZE, "brief": brief}));
                    continue;
                }
                // Right, and still not what a person would write.
                Ok(Fix { doubt: Some(doubt), .. }) if !all && chosen.is_none() => {
                    refused.insert(known, json!({"places": places, "worth": worth, "why": format!("{doubt}: `sci fix --all` shows it")}));
                    continue;
                }
                Ok(_) if shown.as_ref().is_some_and(|s| !s.contains_key(&id)) => {
                    after.insert(id);
                    continue;
                }
                Ok(fix) => fix,
                Err(why) => {
                    let brief = project.brief(&family);
                    refused.insert(known, json!({"places": places, "worth": worth, "why": why, "brief": brief}));
                    continue;
                }
            };
            // Two families may tell of the same lines: one correction is enough.
            // Apart from the names it gives and its id, it is the same correction: keep the worthier.
            let given = added.clone().unwrap_or_else(|| open.as_ref().map_or_else(String::new, |o| o.name.clone()));
            let key = signature(&edits, &given, &id);
            if !apply && chosen.is_none() {
                if let Some(first) = written.get(&key).cloned() {
                    let shown = fixes.iter().any(|f: &Value| f["id"].as_str() == Some(first.id.as_str()))
                        || questions.values().any(|f| f["id"].as_str() == Some(first.id.as_str()));
                    if shown && worth.unwrap_or(0) > first.worth.unwrap_or(0) {
                        fixes.retain(|f: &Value| f["id"].as_str() != Some(first.id.as_str()));
                        questions.remove(&first.known);
                        held.remove(&first.known);
                        for path in &first.fresh {
                            made.remove(path);
                        }
                        removed -= first.removed;
                        refused.insert(first.known.clone(), json!({"places": first.places.clone(), "worth": first.worth, "why": format!("the correction {id} says it already")}));
                        written.remove(&key);
                    } else {
                        refused.insert(known, json!({"places": places, "worth": worth, "why": format!("the correction {} says it already", first.id)}));
                        continue;
                    }
                }
            }
            // Corrections that touch the same places exclude each other: the
            // first shown is the one `--apply` writes, as in its first pass.
            let ranges: Vec<(String, usize, usize)> = edits.iter().filter(|e| e.start != usize::MAX).map(|e| (e.path.clone(), e.start, e.end)).collect();
            if !apply && chosen.is_none() {
                let shown = |w: &Written| {
                    fixes.iter().any(|f: &Value| f["id"].as_str() == Some(w.id.as_str()))
                        || questions.values().any(|f| f["id"].as_str() == Some(w.id.as_str()))
                };
                if let Some(first) = written.values().find(|w| shown(w) && overlaps(&w.ranges, &ranges)) {
                    refused.insert(known, json!({"places": places, "worth": worth, "why": format!("waits for {}: same places, run sci fix again afterwards", first.id)}));
                    continue;
                }
            }
            let fresh: Vec<String> = edits.iter().map(|e| e.path.clone()).filter(|p| !app.engine().root().join(p).exists()).collect();
            written.insert(key, Written { id: id.clone(), worth, known: known.clone(), places: places.clone(), removed: lines, fresh, ranges });
            // The file that one before already makes for the same code.
            let fresh: Vec<String> = edits.iter().map(|e| e.path.clone()).filter(|p| !app.engine().root().join(p).exists()).collect();
            if fresh.iter().any(|p| made.contains(p)) {
                continue;
            }
            // A type that nobody said is not one to write. With `--all` too, a
            // name sci made up, or a value named after one place, waits: only
            // where a known name goes may `--all` write as it is shown.
            if let Some(open) = open.as_ref().filter(|o| !all || !o.types.is_empty() || !o.named || !o.values.is_empty()) {
                let diff = Some(diff).filter(|_| open.types.is_empty());
                let mut item = json!({"id": id, "places": places, "worth": worth, "diff": diff, "prior": measured::CORRECTION, "removes": lines, "how": why, "left": left, "name": open.name, "names": open.names, "types": open.types, "unread": unread(open, &family.places[0].path, family.places[0].lines.0), "values": open.values, "differs": open.differs, "said": open.said, "ends": open.ends, "named": open.named, "homes": open.homes, "ask": ask(&id, &open, family.places[0].path.ends_with(".py")), "hint": hints(&json!(open), unsure)});
                if !comments.is_empty() {
                    item["comments"] = comments.clone().into();
                }
                if let Some(u) = unsure {
                    item["unsure"] = u.name.into();
                }
                questions.insert(known, item);
                continue;
            }
            made.extend(fresh);
            let (old, new) = texts(app, &edits)?;
            let verdict = checker.as_mut().map(|c| c.judge(&old, &new));
            if let Some(Verdict::Wrong { by, said }) = &verdict {
                undone.push(json!({"places": places, "worth": worth, "how": why, "by": by, "said": said, "diff": diff}));
                refused.insert(known, json!({"places": places, "worth": worth, "why": format!("not given, {by} refuses it: {said}")}));
                continue;
            }
            // What is wrong may compile.
            if let Some(u) = unsure.filter(|_| apply && check.is_none()) {
                held_why = format!("{}: {}; add --check \"<your build and test command>\" to write only those it accepts (a compiler alone, as with --check auto, lets wrong ones through)", u.name, u.measured());
                let mut item = json!({"places": places, "worth": worth, "diff": diff, "prior": measured::CORRECTION, "removes": lines, "how": why, "left": left, "unsure": u.name});
                if !comments.is_empty() {
                    item["comments"] = comments.clone().into();
                }
                held.insert(known, item);
                continue;
            }
            if let Some(trial) = &trial {
                if let Err(why) = trial.write(old.clone(), new.clone()) {
                    // All or nothing: what this run wrote goes back too.
                    for was in accepted.iter().rev() {
                        for (at, text) in was {
                            let _ = match text {
                                Some(text) => std::fs::write(at, text),
                                None if at.exists() => std::fs::remove_file(at),
                                None => Ok(()),
                            };
                        }
                    }
                    return Err(why);
                }
                accepted.push(old.clone());
                if let Some(said) = check.map(&fails).transpose()?.flatten() {
                    trial.refuse()?;
                    undone.push(json!({"places": places, "worth": worth, "how": why, "said": said}));
                    refused.insert(known, json!({"places": places, "worth": worth, "why": format!("taken back, the check fails: {said}")}));
                    continue;
                }
                trial.accept()?;
                checker.as_mut().map(|c| c.keep(&new)).transpose()?;
                touched.extend(edits.iter().map(|e| e.path.clone()).chain(family.places.iter().map(|p| p.path.clone())));
                added_here.extend(added.clone());
            }
            removed += lines;
            done.insert(n);
            let mut said = json!({"id": id, "places": places, "worth": worth, "diff": diff, "prior": measured::CORRECTION, "removes": lines, "how": why, "left": left});
            if let Some(verdict) = &verdict {
                said["built"] = verdict.told().into();
            }
            if let Some(doubt) = doubt {
                said["doubt"] = doubt.into();
            }
            if let Some(u) = unsure {
                said["unsure"] = u.name.into();
            }
            if !comments.is_empty() {
                said["comments"] = comments.clone().into();
            }
            if let Some(open) = open.as_ref().filter(|o| !o.homes.is_empty()) {
                said["homes"] = open.homes.clone().into();
            }
            if let Some(name) = added {
                said["name"] = name.into();
            }
            if let Some(open) = open {
                said["names"] = open.names.into();
            }
            fixes.push(said);
            if apply && fixes.len() >= MOST {
                break 'again;
            }
        }
        if touched.is_empty() || stopped.is_some() {
            // What was written since took some of them away.
            if stopped.is_none() {
                refused.retain(|known, _| there.contains(known));
            }
            break;
        }
    }
    let unknown: Vec<&String> = names.iter().map(|n| &n.0).filter(|id| !met.contains(*id)).collect();
    // Chained corrections are possible only once these are written: nothing written, nothing chained.
    let any_written = apply && !fixes.is_empty();
    let mut out = json!({"applied": apply, "fixes": fixes, "checked": check.is_some(), "built": if check.is_some() { "accepted by your command" } else if checker.is_some() { UNTESTED } else { UNBUILT }, "undone": undone, "questions": questions.into_values().collect::<Vec<_>>(), "unknown": unknown, "held": held.into_values().collect::<Vec<_>>(), "held_why": held_why, "removed": removed, "refused": refused.into_values().collect::<Vec<_>>()});
    if !names.is_empty() {
        out["named"] = true.into();
    }
    if any_written && !after.is_empty() {
        out["next"] = after.len().into();
    }
    if let Some(stopped) = stopped {
        out["stopped"] = stopped.into();
    }
    if let Some(note) = app.narrowed(under, asked) {
        out["note"] = note.into();
    }
    Ok(out)
}

/// Run the command of the user in the project; its last words when it fails.
pub(crate) fn passes(root: &std::path::Path, command: &str) -> io::Result<Result<(), String>> {
    let (shell, flag) = if cfg!(windows) { ("cmd", "/C") } else { ("sh", "-c") };
    let out = std::process::Command::new(shell).args([flag, command]).current_dir(root).stdin(std::process::Stdio::null()).output()?;
    if out.status.success() {
        return Ok(Ok(()));
    }
    let last = |bytes: &[u8]| String::from_utf8_lossy(bytes).lines().rev().find(|l| !l.trim().is_empty()).map(|l| sci_uast::cut(l.trim(), 201));
    Ok(Err(last(&out.stderr).or_else(|| last(&out.stdout)).unwrap_or_else(|| out.status.to_string())))
}

/// What the files hold and what they are to hold: every one is worked out before
/// the first is written.
fn texts(app: &App, edits: &[Edit]) -> io::Result<(Files, Files)> {
    let mut files: BTreeMap<&str, Vec<&Edit>> = BTreeMap::new();
    for edit in edits {
        files.entry(&edit.path).or_default().push(edit);
    }
    let texts = files
        .into_iter()
        .map(|(path, edits)| {
            let at = app.engine().root().join(path);
            let old = match std::fs::read_to_string(&at) {
                Ok(old) => Some(old),
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(e) => return Err(e),
            };
            let text = sci_fix::apply(old.as_deref().unwrap_or(""), edits).map_err(|why| io::Error::other(format!("{path}: {why}")))?;
            Ok(((at.clone(), old), (at, Some(text))))
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok(texts.into_iter().unzip())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(path: &str, start: usize, end: usize, text: &str) -> Edit {
        Edit { path: path.to_owned(), start, end, text: text.to_owned() }
    }

    #[test]
    fn a_name_of_sci_making_is_said_in_words() {
        let dir = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let app = App::open(dir.path(), Some(cache.path())).unwrap();
        let made = Fix {
            edits: vec![],
            diff: "func get(".into(),
            removed: 5,
            why: "get holds what 2 places repeat".into(),
            left: vec![],
            comments: vec![],
            places: vec![],
            unsure: None,
            doubt: None,
            open: Some(sci_fix::Open { name: "get".into(), ..Default::default() }),
            added: Some("get".into()),
            sure: 50,
        };
        let alert = json!({"name": "strip", "repeats": {"name": "extract"}, "fix": "Call extract from a.swift instead."});
        assert_eq!(advice(&app, &made, &alert).unwrap(), "share what `strip` repeats with `extract` in one function: `sci fix` writes it once you give a name.");
        // A name the code itself says: no such words.
        let known = Fix { open: Some(sci_fix::Open { name: "cleanText".into(), named: true, ..Default::default() }), added: Some("cleanText".into()), ..made };
        assert!(advice(&app, &known, &alert).is_none_or(|s| !s.contains("once you give a name")));
    }

    #[test]
    fn a_value_that_is_asked_for_is_said_before_it_is_asked() {
        let said = asked_values(&["attempt".to_owned(), "err".to_owned()], &["attempt".to_owned()]);
        assert_eq!(
            said,
            [
                "`attempt`: what differs between the places, under a name that says one place only",
                "`err`: a value the new function receives, under a name that says one place only",
            ]
        );
        // More than two: one line in all. None: no line.
        assert_eq!(asked_values(&["a".into(), "b".into(), "c".into()], &[]).len(), 1);
        assert!(asked_values(&[], &[]).is_empty());
    }

    #[test]
    fn the_same_correction_apart_from_names_is_one() {
        let one = vec![
            edit("a.swift", 10, 10, "private func computeTotal(_ xs: [Int]) -> Int {\n    return xs.count * 2\n}\n\n"),
            edit("a.swift", 20, 60, "var total = computeTotal(xs)"),
            edit("a.swift", 80, 120, "var total = computeTotal(ys)"),
        ];
        let other = vec![
            edit("a.swift", 80, 120, "var total = summarizeRows(ys)"),
            edit("a.swift", 10, 10, "private func summarizeRows(_ ys: [Int]) -> Int {\n    return ys.count * 2\n}\n\n"),
            edit("a.swift", 20, 60, "var total = summarizeRows(xs)"),
        ];
        assert_eq!(signature(&one, "computeTotal", "aaaa111"), signature(&other, "summarizeRows", "bbbb222"));
        // Another number in the extracted code is another correction.
        let other: Vec<Edit> = other.iter().map(|e| Edit { text: e.text.replace("* 2", "* 3"), ..e.clone() }).collect();
        assert_ne!(signature(&one, "computeTotal", "aaaa111"), signature(&other, "summarizeRows", "bbbb222"));
        // Another cut is another correction, names or not.
        let other: Vec<Edit> = one.iter().map(|e| Edit { text: e.text.replace("computeTotal", "summarizeRows"), ..e.clone() }).collect();
        let other: Vec<Edit> = other.into_iter().map(|e| if e.start == 80 { Edit { start: 81, ..e } } else { e }).collect();
        assert_ne!(signature(&one, "computeTotal", "aaaa111"), signature(&other, "summarizeRows", "bbbb222"));
    }
}
