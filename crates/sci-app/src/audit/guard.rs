//! `sci guard`: what one commit brings that is worth stopping it for, by the
//! same rules as `sci check` and `sci audit`. What was there before is not its
//! fault: an old copy, code that only moves, lines edited in place.
use super::{built, group, said, stated, Ground, Item, Kind, Place};
use crate::tools::{alerts, names_of, put_names, Alert};
use crate::{App, LEAST};
use sci_engine::files::{self, git};
use sci_engine::reuse::Written;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::Path;

/// Told at one commit; the count says how many more.
const STOPS: usize = 3;
/// Lines of the shortest place of code repeated inside functions. What is shorter is
/// for `sci audit`: on the tuning commits those were true and not worth a stop.
const PART: u32 = 8;
/// The number of no source: these are told as `sci check` tells them.
const CHECKED: usize = usize::MAX;

/// A line that the commit writes.
struct Line {
    text: String,
    /// Not in the place of about as many others.
    more: bool,
}

/// The lines that a commit writes and those it takes away.
#[derive(Default)]
struct Change {
    files: HashMap<String, BTreeMap<u32, Line>>,
    gone: HashSet<String>,
    words: HashSet<String>,
    /// Every file the diff touches, also where it only takes lines away.
    touched: HashSet<String>,
}

/// Lines such as `}` are everywhere: they say nothing of where code comes from.
fn telling(line: &str) -> bool {
    line.chars().filter(|c| c.is_alphanumeric()).count() > 3
}

/// Test code, also by names that [`sci_dup::is_test`] leaves out because models learnt from
/// what it says: `sign-in-test.php`, `Tests.Discovery/`.
fn test(path: &str) -> bool {
    let (dirs, file) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = file.split('.').next().unwrap_or(file);
    sci_dup::is_test(path) || ["-test", "-tests", "-spec"].iter().any(|e| stem.ends_with(e)) || dirs.split('/').any(|d| d.starts_with("Tests."))
}

impl Change {
    /// From `base` to the files as they are; when some are staged, only those.
    fn read(root: &Path, base: &str, staged: bool) -> io::Result<Self> {
        let ask = |args: &[&str]| git(root, args).ok_or_else(|| io::Error::other(format!("git {} failed", args[0])));
        let names = |args: &[&str]| -> io::Result<HashSet<String>> {
            Ok(ask(args)?.split(|b| *b == 0).filter(|n| !n.is_empty()).map(|n| String::from_utf8_lossy(n).into_owned()).collect())
        };
        let shown = ["-c", "core.quotePath=false", "diff", "-U0", "-M", "--no-color", "--no-ext-diff", "--no-textconv", "--relative", "--src-prefix=a/", "--dst-prefix=b/", base, "--"];
        let mut out = Self::default();
        out.take(&String::from_utf8_lossy(&ask(&shown)?));
        let only = if staged { names(&["diff", "--cached", "--name-only", "--relative", "-z", base, "--"])? } else { HashSet::new() };
        if !only.is_empty() {
            out.files.retain(|path, _| only.contains(path));
            out.touched.retain(|path| only.contains(path));
            return Ok(out);
        }
        for path in names(&["ls-files", "--others", "--exclude-standard", "-z"])? {
            if let Ok(text) = files::read(&root.join(&path)) {
                let lines = String::from_utf8_lossy(&text).lines().zip(1..).map(|(l, n)| (n, Line { text: l.trim().to_owned(), more: true })).collect();
                out.touched.insert(path.clone());
                out.files.insert(path, lines);
            }
        }
        Ok(out)
    }

    /// What `git diff -U0` says.
    fn take(&mut self, diff: &str) {
        let (mut path, mut was, mut lines) = (None, None, diff.lines());
        while let Some(line) = lines.next() {
            if let Some(from) = line.strip_prefix("--- ") {
                was = from.strip_prefix("a/").map(|p| p.trim_end_matches('\t').to_owned());
            }
            if let Some(to) = line.strip_prefix("+++ ") {
                path = to.strip_prefix("b/").map(|p| p.trim_end_matches('\t').to_owned());
                // A file it only takes from is still a file of the commit.
                if let Some(touched) = path.as_ref().or(was.as_ref()) {
                    self.touched.insert(touched.clone());
                }
            }
            let Some((old, new)) = line.strip_prefix("@@ -").and_then(|l| l.split(" @@").next()?.split_once(" +")) else { continue };
            let count = |s: &str| s.split_once(',').map_or(Some(1), |(_, n)| n.parse::<usize>().ok()).unwrap_or(0);
            let (less, more) = (count(old), count(new));
            let first: u32 = new.split(',').next().and_then(|n| n.parse().ok()).unwrap_or(0);
            for text in lines.by_ref().filter(|l| !l.starts_with('\\')).take(less) {
                let text = text.get(1..).unwrap_or("").trim();
                self.words.extend(text.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| !w.is_empty()).map(str::to_owned));
                if telling(text) {
                    self.gone.insert(text.to_owned());
                }
            }
            for (n, text) in lines.by_ref().filter(|l| !l.starts_with('\\')).take(more).enumerate() {
                let Some(path) = &path else { continue };
                let line = Line { text: text.get(1..).unwrap_or("").trim().to_owned(), more: 2 * less <= more };
                self.files.entry(path.clone()).or_default().insert(first + n as u32, line);
            }
        }
    }

    /// Whether most of these lines come with this commit, and not from another
    /// place that it takes them from. `named`: nothing of that name was in the
    /// file, so what it stands in the place of is something else.
    fn brings(&self, path: &str, (from, to): (u32, u32), named: bool) -> bool {
        let Some(lines) = self.files.get(path).filter(|_| from > 0 && from <= to) else { return false };
        let own: Vec<&Line> = lines.range(from..=to).map(|(_, l)| l).filter(|l| named || l.more).collect();
        let told: Vec<&&Line> = own.iter().filter(|l| telling(&l.text)).collect();
        let moved = told.iter().filter(|l| self.gone.contains(&l.text)).count();
        2 * own.len() > (to - from + 1) as usize && 2 * moved < told.len()
    }

    /// Whether some of these lines are written by the commit.
    fn writes(&self, path: &str, (from, to): (u32, u32)) -> bool {
        self.files.get(path).is_some_and(|lines| from <= to && lines.range(from..=to).next().is_some())
    }

    fn concerns(&self, item: &Item) -> bool {
        let brought = |p: &Place| !test(&p.path) && self.brings(&p.path, p.lines, false);
        match item.kind {
            // Few files copied whole were worth a word: see bench/v5/guard/PROTOCOL.md.
            Kind::Twin => false,
            // What it stops using may be old.
            Kind::Unused => item.places.iter().any(|p| brought(p) || self.words.contains(p.name.rsplit(['.', ':']).next().unwrap_or(&p.name))),
            Kind::Copy => item.places.iter().all(|p| p.lines.1 - p.lines.0 + 1 >= PART) && item.places.iter().any(brought),
            Kind::Rule => item.places.iter().any(brought),
        }
    }
}

/// An alert of `sci check`, told as an item.
fn item(alert: &Alert) -> Option<Item> {
    let place = |v: &Value| {
        let line = |n: usize| v["lines"][n].as_u64().or(v["line"].as_u64()).map(|l| l as u32);
        Some(Place { path: v["path"].as_str()?.to_owned(), lines: (line(0)?, line(1)?), name: v["name"].as_str()?.to_owned() })
    };
    let (a, old) = (&alert.json, &alert.json["repeats"]);
    let mut places = vec![place(a)?, place(old)?];
    let lines = places.iter().map(|p| p.lines.1 - p.lines.0 + 1).min()?;
    places.extend(a["also"].as_array().into_iter().flatten().filter_map(place));
    let why = old["why"].as_str().filter(|w| !w.is_empty()).map_or_else(String::new, |w| format!(": {w}"));
    Some(Item {
        kind: Kind::Copy,
        chance: alert.chance,
        lines: lines * (places.len() as u32 - 1),
        why: format!("`{}` repeats `{}`{why}", places[0].name, places[1].name),
        places,
        gain: None,
        next: a["fix"].as_str()?.to_owned(),
        also: Vec::new(),
        ids: Vec::new(),
        held: "",
        unread: false,
    })
}

/// The same place, for who corrects.
fn whole(p: &Place) -> sci_engine::copies::Place {
    sci_engine::copies::Place { path: p.path.clone(), name: p.name.clone(), lines: p.lines, unit: 0, steps: (0, 0) }
}

/// `asked`: the commit to compare with, of which the branch left when it is
/// another branch. `all`: also the sources that are not right often enough yet.
/// `strict`: only a function that can become a call of the one it repeats.
pub fn guard(app: &App, asked: &str, all: bool, strict: bool) -> io::Result<Value> {
    // Never an option of git.
    if asked.is_empty() || asked.starts_with('-') {
        return Err(io::Error::other("--base must name a commit"));
    }
    let engine = app.engine();
    let root = engine.root();
    let mut base = engine.since(asked)?;
    if let Some(left) = git(root, &["merge-base", &base, "HEAD"]) {
        base = String::from_utf8_lossy(&left).trim().to_owned();
    }
    let mut change = Change::read(root, &base, asked == "HEAD")?;
    // Thousands of functions that nobody wrote, each looked for in the whole project.
    change.files.retain(|path, _| !built(root, path));
    // A change that only takes lines away writes none, and is in no file above.
    let mut paths = engine.changed_gone(&base).unwrap_or_default();
    let more: Vec<String> = change.touched.iter().filter(|p| !paths.contains(p)).cloned().collect();
    paths.extend(more);
    paths.retain(|path| !built(root, path));
    let answer = |stop: Vec<Value>, more: usize, functions: usize| json!({"stop": stop, "more": more, "checked": {"files": paths.len(), "functions": functions}});
    if !all && !paths.iter().any(|p| sci_langs::may_read(p) || sci_langs::unsure(p)) {
        return Ok(answer(Vec::new(), 0, 0));
    }
    let ready = app.ready(|_, _| {})?;
    let writes = |path: &str, lines: (u32, u32)| !test(path) && change.writes(path, lines);
    let ground = Ground { app, ready: ready.clone(), under: String::new(), asked: None, only: Some(&writes), all, wide: false, size: std::sync::OnceLock::new() };
    let (checked, stated) = std::thread::scope(|s| {
        let copies = s.spawn(|| stated(&ground, all, |i| !strict && change.concerns(i)));
        (engine.check_of(&ready.state, &ready.functions, &base, 3, &|path, lines, new| !test(path) && change.brings(path, lines, new)), copies.join())
    });
    let checked = checked?;
    let (mut written, lost) = (checked.written, checked.lost);
    let stated = stated.map_err(|_| io::Error::other("failed on this project"))?;
    let functions = written.len();
    let tests = |w: &Written| w.candidates.first().and_then(|c| c.compared.as_ref()).is_some_and(|c| c.tests());
    written.retain(|w| !tests(w));
    // What `sci check` finds too short is not stopped for here: one rule for both.
    let small: Vec<(&Written, &str)> = written.iter().filter_map(|w| Some((w, w.small(LEAST)?.path.as_str()))).collect();
    let short = |i: &Item| i.kind == Kind::Copy && small.iter().any(|(w, old)| i.places.iter().any(|p| p.path == w.path && p.lines.0 == w.lines.0) && i.places.iter().any(|p| p.path == *old));
    let new = alerts(app, &written, LEAST).into_iter().filter(|a| !a.test).filter_map(|a| Some((CHECKED, item(&a)?)));
    let project = strict.then(|| sci_fix::Project::new(engine, &ready.state));
    let called = |i: &Item| project.as_ref().is_none_or(|p| p.callable(&whole(&i.places[1]), &whole(&i.places[0])));
    let new = new.filter(|(_, i)| called(i));
    let mut list = group::once(new.chain(stated.items.into_iter().filter(|(_, i)| !short(i))).collect());
    let more = list.len().saturating_sub(STOPS);
    list.truncate(STOPS);
    for (n, (source, _)) in stated.sources.iter().enumerate() {
        source.detail(&ground, list.iter_mut().filter(|(of, _)| *of == n).map(|(_, i)| i).collect());
    }
    let mut out = answer(list.iter().map(|(_, i)| said(i, true, Default::default())).collect(), more, functions);
    put_names(&mut out, &names_of(app, &base));
    let mut broken_paths = paths.clone();
    for path in change.files.keys() {
        if !broken_paths.contains(path) {
            broken_paths.push(path.clone());
        }
    }
    crate::tools::broken(app, &base, &broken_paths, &mut out);
    if !lost.is_empty() {
        out["not_compared"] = lost.into();
    }
    if !stated.failed.is_empty() {
        out["failed"] = json!(stated.failed);
    }
    app.from_here(&mut out);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(diff: &str) -> Change {
        let mut out = Change::default();
        out.take(diff);
        out
    }

    #[test]
    fn lines_are_brought_when_they_are_added() {
        let c = change("--- a/x.py\n+++ b/x.py\n@@ -3,0 +4,2 @@ def f():\n+-- total = price\n++++ count = many\n@@ -9 +11 @@\n-    old_name = 1\n\\ No newline at end of file\n+    new_name = 1\n");
        assert!(c.brings("x.py", (4, 6), false));
        assert!(!c.brings("x.py", (2, 5), false));
        // Edited in place, unless it is something else of another name.
        assert!(!c.brings("x.py", (11, 11), false) && c.brings("x.py", (11, 11), true));
        assert!(!c.brings("y.py", (4, 6), false));
        assert!(c.words.contains("old_name") && !c.words.contains("new_name"));
    }

    #[test]
    fn test_code_is_known_by_more_names_here() {
        assert!(["scripts/sign-in-test.php", "Tests.Discovery/Fixture.cs", "tests/a.py"].iter().all(|p| test(p)));
        assert!(!test("src/latest.py") && !test("src/contest.js"));
    }

    #[test]
    fn a_file_it_only_takes_from_is_still_touched() {
        let c = change("--- a/x.py\n+++ b/x.py\n@@ -3,1 +2,0 @@\n-gone = 1\n");
        assert!(c.touched.contains("x.py") && !c.files.contains_key("x.py"));
        // A file taken whole is touched under its old name.
        let c = change("--- a/y.py\n+++ /dev/null\n@@ -1,1 +0,0 @@\n-gone = 1\n");
        assert!(c.touched.contains("y.py"));
    }

    #[test]
    fn what_only_moves_is_not_brought() {
        let c = change("--- a/x.py\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-total = price\n-count = many\n--- /dev/null\n+++ b/y.py\n@@ -0,0 +1,4 @@\n+total = price\n+count = many\n+share = total / count\n+}\n");
        assert!(!c.brings("y.py", (1, 2), true));
        assert!(!c.brings("y.py", (1, 4), true));
        assert!(c.brings("y.py", (3, 3), true));
        assert!(!c.files.contains_key("x.py"));
    }
}
