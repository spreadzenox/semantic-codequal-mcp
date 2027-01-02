//! What nothing uses, taken out of the project: the change is worked out in
//! memory, then the project is read again as the change would leave it, until
//! nothing more falls.
use crate::{cut, gate, suites, At, Finding, Over, Report};
use sci_engine::aside::Aside;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io;
use std::path::Path;

/// A change is read again at most this many times.
const ROUNDS: usize = 12;

#[derive(Clone, Debug, Serialize)]
pub struct Gone {
    /// To ask for this one alone.
    pub id: String,
    pub path: String,
    /// Its line before the change.
    pub line: u32,
    pub name: String,
    pub kind: &'static str,
    pub lines: u32,
    pub why: String,
    /// Texts and comments that still speak of it.
    pub told: Vec<String>,
    /// Nothing used it but what goes above: never asked for alone.
    pub fell: bool,
    /// The `id` of what it falls with, when that is known.
    pub with: Option<String>,
    /// The tests that go with it: they test nothing else.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tests: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Kept {
    pub path: String,
    pub line: u32,
    pub name: String,
    pub why: String,
}

#[derive(Debug, Default)]
pub struct Trimmed {
    /// What each changed file held, and what it would hold, if it stays.
    pub files: BTreeMap<String, (String, Option<String>)>,
    pub gone: Vec<Gone>,
    /// Said unused, and not taken out.
    pub kept: Vec<Kept>,
    /// Told, and taken only when asked for by name: see `gate::MAYBE`.
    pub open: Vec<Gone>,
}

impl Trimmed {
    /// As `git apply` reads it.
    #[must_use]
    pub fn diff(&self) -> String {
        let mut out = String::new();
        for (path, (old, new)) in &self.files {
            let to = if new.is_some() { format!("b/{path}") } else { "/dev/null".into() };
            out += &format!("diff --git a/{path} b/{path}\n");
            if new.is_none() {
                out += "deleted file mode 100644\n";
            }
            out += &similar::TextDiff::from_lines(old.as_str(), new.as_deref().unwrap_or("")).unified_diff().header(&format!("a/{path}"), &to).to_string();
        }
        out
    }
}

/// What names a finding in every state of the project.
type Key = (String, String, &'static str);

fn key(f: &Finding) -> Key {
    (f.path.clone(), f.name.clone(), f.kind)
}

fn id(key: &Key) -> String {
    // FNV: short, and the same on every machine.
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for b in format!("{}\0{}\0{}", key.0, key.1, key.2).bytes() {
        hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{:08x}", (hash ^ (hash >> 32)) as u32)
}

impl Finding {
    /// The declaration whose word `export` goes: not one that a list alone exports.
    fn word(&self, span: (u32, u32)) -> Option<(u32, u32)> {
        let listed = self.offers.iter().any(|o| o.0 == self.path);
        (self.spans.len() > 1 || !listed).then_some(span)
    }
}

/// What goes from one file: the exports that lose the word, the rest, and whose it is.
#[derive(Debug, Default)]
struct Parts<'a> {
    words: Vec<(u32, u32)>,
    spans: Vec<(u32, u32)>,
    /// Items of lists that offer them again.
    drops: Vec<(u32, u32)>,
    asked: Vec<&'a Finding>,
    /// Some of it is a test.
    test: bool,
}

/// Is it sure enough to be taken out without being read?
fn sure(f: &Finding) -> bool {
    matches!(f.group, "unused" | "local_export" | "small") && !f.risky && (f.kind == "file" || !f.spans.is_empty())
}

/// What to take out.
#[derive(Clone, Copy, Default)]
pub struct Asked<'a> {
    /// A folder; all when empty.
    pub under: &'a str,
    /// These and what falls with them, by their `id`; all that is sure when empty.
    pub only: &'a [String],
    /// Also what tests alone use, with the tests that test nothing else.
    pub tests: bool,
    /// Also what is told with `--all` alone, or is to be looked at first; else what the short list says is safe.
    /// Never what code outside may use, if its package is published: that one is asked for by its `id`.
    pub all: bool,
}

/// Whether the short list tells it, and nothing says to look first.
fn listed(f: &Finding) -> bool {
    gate::SHOWN.contains(&f.group) && (f.safe || f.group == "local_export" && !maybe(f))
}

/// Whether code outside of the project may use it: taken out only when it is asked for by name.
fn maybe(f: &Finding) -> bool {
    f.check.iter().any(|c| c == gate::MAYBE)
}

/// A place as a list says it, without its line: `src/a.rs:12 walk`.
fn spoken(place: &str) -> Option<(String, String)> {
    let (path, rest) = place.split_once(':')?;
    Some((path.to_owned(), rest.split_once(' ')?.1.to_owned()))
}

pub fn trim<'a>(at: impl Into<At<'a>>, asked: Asked<'_>) -> io::Result<Trimmed> {
    let at = at.into();
    let mut left_out: BTreeSet<Key> = BTreeSet::new();
    loop {
        let (out, broken) = attempt(at, asked, &left_out)?;
        if broken.is_empty() {
            return Ok(out);
        }
        // Functions that call each other go together or not at all.
        left_out.extend(broken);
    }
}

fn attempt(at: At<'_>, ask: Asked<'_>, left_out: &BTreeSet<Key>) -> io::Result<(Trimmed, Vec<Key>)> {
    let root = at.root;
    let mut over = Over::new();
    let mut old: BTreeMap<String, String> = BTreeMap::new();
    // For each file, the line that each of its lines had at first.
    let mut lines: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    let mut out = Trimmed::default();
    let mut refused: BTreeMap<Key, Kept> = BTreeMap::new();
    let mut rings: Vec<(Key, Vec<String>)> = Vec::new();
    let mut report = crate::after(at, &over)?;
    let asked_for = |f: &Finding| (if ask.only.is_empty() { !maybe(f) && (ask.all || listed(f) || f.group == "test_only") } else { ask.only.contains(&id(&key(f))) }) && Path::new(&f.path).starts_with(ask.under);
    if ask.only.is_empty() {
        let open = |f: &&Finding| maybe(f) && sure(f) && (ask.all || gate::SHOWN.contains(&f.group)) && Path::new(&f.path).starts_with(ask.under);
        out.open = report.found.iter().filter(open).map(|f| gone(f, f.line, false)).collect();
    }
    let first: HashSet<Key> = report.found.iter().filter(|f| sure(f) || f.group == "test_only").map(key).collect();
    // What the list did not tell as safe is not, once what spoke of it has gone.
    let wanted: HashSet<Key> = report.found.iter().filter(|f| asked_for(f)).map(key).collect();
    // What the list says would fall with it.
    let mut told: HashMap<(String, String), String> = HashMap::new();
    let users: HashMap<(String, String), (String, String)> = report.found.iter().filter_map(|f| Some(((f.path.clone(), f.name.clone()), spoken(f.used_by.as_ref()?)?))).collect();
    let mut rounds = 0;
    while rounds < ROUNDS {
        let falls = |f: &Finding| {
            let said = || told.keys().any(|(path, name)| *path == f.path && (*name == f.name || f.kind == "file"));
            if maybe(f) { !ask.only.is_empty() && said() } else { ask.all || said() }
        };
        let leaves = |f: &Finding| {
            let key = key(f);
            let asked = asked_for(f);
            // Later, only what was not there before: it falls with what went.
            !refused.contains_key(&key) && !left_out.contains(&key) && (asked && wanted.contains(&key) && first.contains(&key) || !first.contains(&key) && falls(f))
        };
        let with_tests = if ask.tests { suites::covered(&report.found, sure, leaves) } else { Vec::new() };
        if ask.tests && rounds == 0 {
            out.kept = report.found.iter().filter(|f| f.group == "test_only" && f.kind != "dependency" && asked_for(f) && !with_tests.iter().any(|t| std::ptr::eq(*t, *f))).map(suites::shared).collect();
        }
        let taken: Vec<&Finding> = report.found.iter().filter(|f| sure(f) && leaves(f)).chain(with_tests).collect();
        let text = |path: &str| match over.get(path) {
            Some(text) => text.clone().map(|t| (t, true)).ok_or_else(|| io::Error::other("a file is gone twice")),
            None => read(root, path).map(|t| (t, whole(root, path))),
        };
        let line = |path: &str, line: u32| lines.get(path).and_then(|l| l.get(line as usize - 1)).copied().unwrap_or(line);
        let (next, stopped) = without(&taken, &text, None)?;
        let numbered = |(path, new): (String, Option<cut::Cut>)| match new {
            None => (path, None, Vec::new()),
            Some(done) => {
                let from = lines.get(&path);
                let numbers = done.lines.iter().map(|l| from.map_or(*l, |f| f.get(*l as usize - 1).copied().unwrap_or(0))).collect();
                (path, Some(done.text), numbers)
            }
        };
        let next: Vec<(String, Option<String>, Vec<u32>)> = next.into_iter().map(numbered).collect();
        let stopped: BTreeMap<Key, Kept> = stopped.into_iter().map(|(f, why)| (key(f), Kept { path: f.path.clone(), line: line(&f.path, f.line), name: f.name.clone(), why })).collect();
        // What was refused may be written in several files: all is worked out again without it.
        if !stopped.is_empty() {
            refused.extend(stopped);
            continue;
        }
        if next.is_empty() {
            break;
        }
        for f in taken {
            if f.why == gate::RING {
                rings.push((key(f), f.falls_with.clone()));
            }
            let fell = !first.contains(&key(f));
            let with = if fell { holder(f, &told, &users) } else { None };
            // What falls with it falls with what it fell with.
            let top = with.clone().unwrap_or_else(|| id(&key(f)));
            for place in f.falls_with.iter().filter_map(|p| spoken(p)).chain([(f.path.clone(), f.name.clone())]) {
                told.entry(place).or_insert_with(|| top.clone());
            }
            out.gone.push(Gone { with, ..gone(f, line(&f.path, f.line), fell) });
        }
        for (path, _, _) in &next {
            if !old.contains_key(path) {
                old.insert(path.clone(), text(path)?.0);
            }
        }
        for (path, new, numbers) in next {
            lines.insert(path.clone(), numbers);
            over.insert(path, new);
        }
        rounds += 1;
        report = crate::after(at, &over)?;
    }
    out.gone = beside(std::mem::take(&mut out.gone));
    // Refused in a later round, once an earlier one took it out: it is gone, not kept.
    let taken: HashSet<Key> = out.gone.iter().map(|g| (g.path.clone(), g.name.clone(), g.kind)).collect();
    refused.retain(|key, _| !taken.contains(key));
    let named: HashSet<String> = out.gone.iter().map(|g| format!("{} {}", g.path, g.name)).collect();
    // Its line may have moved since.
    let there = |place: &String| spoken(place).map(|(path, name)| format!("{path} {name}"));
    let broken = rings.into_iter().filter(|(_, falls)| !falls.iter().filter_map(there).all(|p| named.contains(&p))).map(|r| r.0).collect();
    out.kept.extend(refused.into_values());
    out.files = old.into_iter().map(|(path, old)| { let new = over.remove(&path).flatten(); (path, (old, new)) }).collect();
    Ok((out, broken))
}

/// What this falls with: what said so, else what used it, or what used that.
fn holder(f: &Finding, told: &HashMap<(String, String), String>, users: &HashMap<(String, String), (String, String)>) -> Option<String> {
    let mut at = (f.path.clone(), f.name.clone());
    for _ in 0..ROUNDS {
        if let Some(id) = told.get(&at) {
            return Some(id.clone());
        }
        // `Cart.total` goes with `Cart`.
        let class = at.1.rsplit_once('.').and_then(|(class, _)| told.get(&(at.0.clone(), class.to_owned())));
        if class.is_some() {
            return class.cloned();
        }
        at = users.get(&at)?.clone();
    }
    None
}

/// Each thing that falls right after what it falls with; those of which it is not known at the end.
fn beside(gone: Vec<Gone>) -> Vec<Gone> {
    let (fell, tops): (Vec<Gone>, Vec<Gone>) = gone.into_iter().partition(|g| g.fell);
    let mut under: HashMap<String, Vec<Gone>> = HashMap::new();
    let mut lone = Vec::new();
    for g in fell {
        match g.with.clone().filter(|w| tops.iter().any(|t| t.id == *w)) {
            Some(with) => under.entry(with).or_default().push(g),
            None => lone.push(Gone { with: None, ..g }),
        }
    }
    tops.into_iter().flat_map(|t| { let own = under.remove(&t.id).unwrap_or_default(); std::iter::once(t).chain(own) }).chain(lone).collect::<Vec<_>>()
}

fn read(root: &Path, path: &str) -> io::Result<String> {
    sci_engine::files::text(&root.join(path)).map_err(|w| io::Error::other(format!("{path}: {}", w.word())))
}

/// Can the file be written back? Said of its bytes: the letter that stands
/// for a lost byte may also stand there as a letter of its own.
fn whole(root: &Path, path: &str) -> bool {
    std::fs::read(root.join(path)).is_ok_and(|b| std::str::from_utf8(&b).is_ok())
}

/// Each file as it would be without these (nothing: it goes), and those that cannot go, with the reason.
type Step<'a> = (Vec<(String, Option<cut::Cut>)>, Vec<(&'a Finding, String)>);

/// What one file becomes: nothing when what was asked cannot be done, with the reasons.
#[derive(Default, Serialize, Deserialize)]
struct Outcome {
    next: Option<Option<cut::Cut>>,
    /// By their place among those asked for.
    stopped: Vec<(usize, String)>,
    /// What it would still import, by the module and the name.
    brought: Vec<(String, String)>,
}

/// `kept`: where the answers are from one time to the next, without the new texts.
fn without<'a>(taken: &[&'a Finding], text: &(impl Fn(&str) -> io::Result<(String, bool)> + Sync), kept: Option<&Aside>) -> io::Result<Step<'a>> {
    // An out-of-line definition whose declaration is not here is never cut alone.
    let undeclared = |f: &Finding| f.check.iter().any(|c| c == gate::UNDECLARED);
    let mut stopped: Vec<(&'a Finding, String)> = taken.iter().copied().filter(|f| undeclared(f)).map(|f| (f, gate::UNDECLARED.to_owned())).collect();
    let cuttable: Vec<&'a Finding> = taken.iter().copied().filter(|f| !undeclared(f)).collect();
    let taken: &[&Finding] = &cuttable;
    let mut parts: BTreeMap<&'a str, Parts<'a>> = BTreeMap::new();
    let mut test_files: BTreeSet<&str> = BTreeSet::new();
    for &f in taken {
        for t in &f.tests {
            match t.span {
                Some(span) => {
                    let entry = parts.entry(&t.path).or_default();
                    entry.spans.push(span);
                    entry.asked.push(f);
                    entry.test = true;
                }
                None => { test_files.insert(&t.path); }
            }
        }
        for (path, from, to) in f.spans.iter().filter(|_| f.kind != "file") {
            let entry = parts.entry(path).or_default();
            if f.kind == "export" { entry.words.extend(f.word((*from, *to))) } else { entry.spans.push((*from, *to)) }
            entry.asked.push(f);
        }
        for (path, from, to) in &f.offers {
            let entry = parts.entry(path).or_default();
            entry.drops.push((*from, *to));
            entry.asked.push(f);
        }
    }
    let whole: BTreeSet<&str> = taken.iter().filter(|f| f.kind == "file").map(|f| f.path.as_str()).chain(test_files).collect();
    let mut next: Vec<(String, Option<cut::Cut>)> = whole.iter().map(|p| ((*p).to_owned(), None)).collect();
    let parts: Vec<(&'a str, Parts<'a>)> = parts.into_iter().filter(|p| !whole.contains(p.0)).collect();
    let texts: Vec<(String, bool)> = sci_engine::parallel(&parts, |(path, _)| text(path)).into_iter().collect::<io::Result<_>>()?;
    let found: Vec<Outcome> = match kept {
        Some(kept) => {
            let asked: Vec<String> = parts.iter().zip(&texts).map(|((_, part), (text, whole))| format!("{whole}\n{part:?}\n{text}")).collect();
            let files: Vec<(&str, &str)> = parts.iter().map(|p| p.0).zip(asked.iter().map(String::as_str)).collect();
            let at: HashMap<&str, usize> = parts.iter().enumerate().map(|(i, p)| (p.0, i)).collect();
            kept.each(&files, |path, _| outcome(path, &parts[at[path]].1, &texts[at[path]].0, texts[at[path]].1).bare())
        }
        None => sci_engine::parallel(&parts.iter().zip(&texts).collect::<Vec<_>>(), |((path, part), (text, whole))| outcome(path, part, text, *whole)),
    };
    let mut brought: Vec<(&str, Vec<(String, String)>)> = Vec::new();
    for ((path, part), found) in parts.iter().zip(found) {
        stopped.extend(found.stopped.into_iter().map(|(i, why)| (part.asked[i], why)));
        if let Some(new) = found.next {
            next.push(((*path).to_owned(), new));
            brought.push((path, found.brought));
        }
    }
    // An import that could not be taken out would bring what is no more.
    let mut named: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, f) in taken.iter().enumerate().filter(|(_, f)| f.kind != "export") {
        named.entry(&f.name).or_default().push(i);
    }
    for (path, brought) in &brought {
        let still = |(module, name): &(String, String)| named.get(name.as_str()).into_iter().flatten().copied().filter(|i| taken[*i].path != *path && module == crate::text::stem(&taken[*i].path)).collect::<Vec<_>>();
        let held: BTreeSet<usize> = brought.iter().flat_map(still).collect();
        stopped.extend(held.into_iter().map(|i| (taken[i], format!("{path} still imports it"))));
    }
    Ok((next, stopped))
}

impl Outcome {
    fn stopped(stopped: Vec<(usize, String)>) -> Self {
        Self { stopped, ..Self::default() }
    }

    /// Without the new text.
    fn bare(mut self) -> Self {
        self.next = self.next.map(|new| new.map(|_| cut::Cut::default()));
        self
    }
}

/// A file without the parts asked for.
fn outcome(path: &str, part: &Parts<'_>, now: &str, whole: bool) -> Outcome {
    let asked = || part.asked.iter().copied().enumerate();
    let all = |why: &str| Outcome::stopped(asked().map(|(i, _)| (i, why.to_owned())).collect());
    if !whole {
        return all("a letter of its file is not UTF-8: it cannot be written back");
    }
    let done = match cut::cut(path, now, &part.spans, &part.words, &part.drops, part.test) {
        Ok(done) => done,
        Err(why) => {
            // Which of them is in the way? All, when none is alone.
            let alone = |(i, f): (usize, &Finding)| {
                let own: Vec<(u32, u32)> = f.spans.iter().filter(|s| s.0 == path).map(|s| (s.1, s.2)).chain(f.tests.iter().filter(|t| t.path == path).filter_map(|t| t.span)).collect();
                let words: Vec<_> = own.iter().filter_map(|s| f.word(*s)).collect();
                let (spans, words) = if f.kind == "export" { (&[][..], &words[..]) } else { (&own[..], &[][..]) };
                let drops: Vec<_> = f.offers.iter().filter(|o| o.0 == path).map(|o| (o.1, o.2)).collect();
                cut::cut(path, now, spans, words, &drops, part.test).err().map(|why| (i, why))
            };
            let found: Vec<_> = asked().filter_map(alone).collect();
            return if found.is_empty() { all(&why) } else { Outcome::stopped(found) };
        }
    };
    if part.test && cut::idle(path, &done.text) {
        return Outcome { next: Some(None), ..Outcome::default() };
    }
    // Its tests went, and something else of their file still loads it.
    let held: Vec<_> = asked().filter(|(_, f)| part.test && f.kind == "file" && cut::brings(path, &done.text, crate::text::stem(&f.path))).map(|(i, _)| (i, format!("only tests use it, and {path} loads it for more than them"))).collect();
    if !held.is_empty() {
        return Outcome::stopped(held);
    }
    Outcome { brought: cut::brought(path, &done.text), next: Some(Some(done)), stopped: Vec::new() }
}

/// The plain list as `--apply` would take it: what it would leave is not told as
/// safe, and says why.
pub fn checked(at: At<'_>, mut report: Report) -> io::Result<Report> {
    let mut left: BTreeMap<Key, String> = BTreeMap::new();
    let kept = at.cache.map(|cache| Aside::open(cache, "cuts"));
    loop {
        let taken: Vec<&Finding> = report.found.iter().filter(|f| sure(f) && listed(f) && !left.contains_key(&key(f))).collect();
        let (_, stopped) = without(&taken, &|path: &str| read(at.root, path).map(|t| (t, whole(at.root, path))), kept.as_ref())?;
        if stopped.is_empty() {
            break;
        }
        left.extend(stopped.into_iter().map(|(f, why)| (key(f), why)));
    }
    for f in report.found.iter_mut().filter(|f| listed(f)) {
        let why = left.remove(&key(f)).or_else(|| (!sure(f)).then(|| "its place in the file is not sure".to_owned()));
        if let Some(why) = why {
            f.safe = false;
            f.risky = true;
            f.check.push(format!("to remove by hand: {why}"));
        }
    }
    Ok(report)
}

fn gone(f: &Finding, line: u32, fell: bool) -> Gone {
    Gone { id: id(&key(f)), path: f.path.clone(), line, name: f.name.clone(), kind: f.kind, lines: if f.kind == "file" { f.lines } else { f.end + 1 - f.line }, why: f.why.clone(), told: f.check.clone(), fell, with: None, tests: f.tests.iter().map(|t| format!("{}:{} {}", t.path, t.line, t.name)).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let at = dir.path().join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        dir
    }

    fn names(out: &Trimmed) -> Vec<(&str, bool)> {
        out.gone.iter().map(|g| (g.name.as_str(), g.fell)).collect()
    }

    fn every() -> Asked<'static> {
        Asked { all: true, ..Asked::default() }
    }

    /// `b` falls with `a`, whatever is told between them.
    #[test]
    fn what_falls_is_told_under_what_it_falls_with() {
        let dir = project(&[("main.py", "def _dead_entry(a):\n    b = _dead_helper(a)\n    return b\n\n\ndef _dead_helper(a):\n    b = a + _ONLY_DEAD\n    return b\n\n\n_ONLY_DEAD = 3\n\n\nclass Box:\n    def _never(self):\n        a = 1\n        return a\n\n    def shown(self):\n        return 2\n\n\ndef _other(a):\n    b = _below(a)\n    return b\n\n\ndef _below(a):\n    b = a\n    return b\n\n\nprint(Box().shown())\n")]);
        let out = trim(dir.path(), every()).unwrap();
        assert_eq!(names(&out), [("_dead_entry", false), ("_dead_helper", true), ("_ONLY_DEAD", true), ("_other", false), ("_below", true), ("Box._never", false)]);
        let with: Vec<Option<&str>> = out.gone.iter().map(|g| g.with.as_deref()).collect();
        let id = |i: usize| Some(out.gone[i].id.as_str());
        assert_eq!(with, [None, id(0), id(0), None, id(3), None]);
    }

    #[test]
    fn a_method_in_nested_namespaces_goes_with_its_declaration() {
        let header = "#pragma once\n#include <string>\n\nnamespace Outer {\nnamespace Inner {\nclass Greeter {\npublic:\n    explicit Greeter(const std::string& name);\n    void appendSuffix(const std::string& suffix);\n    const std::string& text() const;\nprivate:\n    std::string text_;\n};\n}\n}\n";
        let source = "#include \"greeter.hpp\"\n\nOuter::Inner::Greeter::Greeter(const std::string& name) : text_(name) {}\n\nvoid Outer::Inner::Greeter::appendSuffix(const std::string& suffix) {\n    text_ += suffix;\n}\n\nconst std::string& Outer::Inner::Greeter::text() const {\n    return text_;\n}\n";
        let main = "#include \"greeter.hpp\"\n\nint main() {\n    Outer::Inner::Greeter g(\"hi\");\n    return g.text().empty() ? 1 : 0;\n}\n";
        let dir = project(&[("greeter.hpp", header), ("greeter.cpp", source), ("main.cpp", main)]);
        let out = trim(dir.path(), every()).unwrap();
        assert_eq!(names(&out), [("Outer.Inner.Greeter.appendSuffix", false)], "{:?}", out.kept);
        assert!(!out.files["greeter.hpp"].1.as_deref().unwrap_or("").contains("appendSuffix"), "{:?}", out.files["greeter.hpp"].1);
        assert!(!out.files["greeter.cpp"].1.as_deref().unwrap_or("").contains("appendSuffix"), "{:?}", out.files["greeter.cpp"].1);
        // Without the declaration, the definition is not cut.
        let bare = header.replace("    void appendSuffix(const std::string& suffix);\n", "");
        let dir = project(&[("greeter.hpp", &bare), ("greeter.cpp", source), ("main.cpp", main)]);
        let out = trim(dir.path(), every()).unwrap();
        assert!(out.gone.is_empty(), "{:?}", out.gone);
        assert!(out.kept.iter().any(|k| k.name == "Outer.Inner.Greeter.appendSuffix" && k.why == gate::UNDECLARED), "{:?}", out.kept);
        assert!(std::fs::read_to_string(dir.path().join("greeter.cpp")).unwrap().contains("appendSuffix"));
    }

    const MAIN: &str = "import { shown } from './shown.js';\nimport { spare } from './spare.js';\n\nfunction draft(rows) {\n  const kept = rows.filter((r) => r.kept);\n  const more = spare(kept);\n  return more.length;\n}\n\nshown();\n";

    #[test]
    fn what_only_it_used_goes_too() {
        let dir = project(&[
            ("package.json", "{\"name\": \"a\", \"private\": true, \"type\": \"module\", \"main\": \"src/main.js\"}"),
            ("src/main.js", MAIN),
            ("src/shown.js", "export function shown() {\n  console.log('shown');\n}\n"),
            ("src/spare.js", "import { deep } from './shown.js';\n\nexport function spare(list) {\n  const out = [];\n  for (const one of list) out.push(one);\n  return out;\n}\n"),
        ]);
        let out = trim(dir.path(), every()).unwrap();
        assert_eq!(names(&out), [("draft", false), ("spare.js", true)], "{:?}", out.kept);
        assert_eq!(out.files["src/main.js"].1.as_deref(), Some("import { shown } from './shown.js';\n\nshown();\n"));
        assert_eq!(out.files["src/spare.js"].1, None);
        assert_eq!(out.gone[0].line, 4);
        // Asked for by its name alone, and nothing for another name.
        assert_eq!(names(&trim(dir.path(), Asked { only: &[out.gone[0].id.clone()], ..every() }).unwrap()).len(), 2);
        assert!(trim(dir.path(), Asked { only: &["00000000".into()], ..every() }).unwrap().files.is_empty());
    }

    #[test]
    fn what_the_short_list_does_not_tell_stays() {
        let dir = project(&[
            ("package.json", "{\"name\": \"a\", \"private\": true, \"type\": \"module\", \"main\": \"src/main.js\"}"),
            ("src/main.js", "import { shown } from './shown.js';\n\nconst LIMIT = 5;\n\nfunction tiny() {}\n\nshown();\n"),
            ("src/shown.js", "export const NAMES = ['a', 'b'];\n\nexport function shown() {\n  console.log(NAMES);\n}\n\nconst STEP = 3;\n\nfunction stepped(rows) {\n  const out = [];\n  for (const r of rows) out.push(r * STEP);\n  out.sort();\n  return out;\n}\n"),
        ]);
        let ask = |all| trim(dir.path(), Asked { all, ..Asked::default() }).unwrap();
        let listed = crate::analyze(dir.path(), "").unwrap().short();
        let out = ask(false);
        assert_eq!(names(&out), [("stepped", false), ("STEP", true)], "{:?}", listed.found);
        assert!(out.gone.iter().filter(|g| !g.fell).all(|g| listed.found.iter().any(|f| (&f.path, &f.name) == (&g.path, &g.name))));
        let out = ask(true);
        assert!(["LIMIT", "tiny", "NAMES", "stepped", "STEP"].iter().all(|n| out.gone.iter().any(|g| g.name == *n)), "{:?}", out.gone);
        let one = out.gone.iter().find(|g| g.name == "LIMIT").unwrap().id.clone();
        assert_eq!(names(&trim(dir.path(), Asked { only: &[one], ..Asked::default() }).unwrap()), [("LIMIT", false)], "asked for by its id");
    }

    #[test]
    fn no_import_stays_of_what_went() {
        let old = "def old(rows):\n    out = []\n    for r in rows:\n        out.append(r * 2)\n    return out\n\n\ndef kept():\n    return 1\n\n\nprint(kept())\n";
        let test = |import: &str| format!("import sys\n\nsys.path.insert(0, 'lib')\n\n{import}\nfrom shop import kept  # noqa: E402\n\n\ndef test_old():\n    assert old([1]) == [2]\n\n\ndef test_kept():\n    assert kept() == 1\n");
        let tests = |import: &str| {
            let dir = project(&[("lib/shop.py", old), ("tests/test_shop.py", &test(import))]);
            trim(dir.path(), Asked { tests: true, ..every() }).unwrap()
        };
        let out = tests("from shop import old  # noqa: E402");
        assert_eq!(names(&out), [("old", false)], "{:?}", out.kept);
        assert_eq!(out.files["tests/test_shop.py"].1.as_deref(), Some("import sys\n\nsys.path.insert(0, 'lib')\n\nfrom shop import kept  # noqa: E402\n\n\ndef test_kept():\n    assert kept() == 1\n"));
        // Two on one line: the import is left, and so is what it brings.
        let out = tests("import os; from shop import old");
        assert!(names(&out).is_empty(), "{:?}", out.files);
        assert!(out.kept.iter().any(|k| k.why == "tests/test_shop.py still imports it"), "{:?}", out.kept);
    }

    #[test]
    fn what_dead_code_still_names_stays() {
        // `scan` stays, because its test is for `kept` too: so does what it calls.
        let shop = "def sort(row):\n    a = row\n    b = a\n    c = b\n    return c\n\n\ndef scan(rows):\n    out = []\n    for r in rows:\n        out.append(sort(r))\n    return out\n\n\ndef kept():\n    return 1\n\n\nprint(kept())\n";
        let test = "from shop import kept, scan, sort\n\n\ndef test_sort():\n    assert sort(1) == 1\n\n\ndef test_scan():\n    assert scan([1]) == [1] and kept() == 1\n";
        let dir = project(&[("shop.py", shop), ("tests/test_shop.py", test)]);
        let out = trim(dir.path(), Asked { tests: true, ..every() }).unwrap();
        assert!(names(&out).is_empty(), "{:?}", names(&out));
    }

    #[test]
    fn functions_that_call_each_other_go_together() {
        let dir = project(&[("main.go", "package main\n\nfunc main() {}\n\nfunc odd(n int) bool {\n\tif n == 0 {\n\t\treturn false\n\t}\n\treturn even(n - 1)\n}\n\nfunc even(n int) bool {\n\tif n == 0 {\n\t\treturn true\n\t}\n\treturn odd(n - 1)\n}\n"), ("go.mod", "module a\n")]);
        let out = trim(dir.path(), every()).unwrap();
        assert_eq!(out.files["main.go"].1.as_deref(), Some("package main\n\nfunc main() {}\n"));
    }

    #[test]
    fn a_test_goes_with_what_it_alone_tests() {
        let dir = project(&[
            ("shop.py", "def total(rows):\n    return sum(rows)\n\n\ndef halved(rows):\n    out = []\n    for r in rows:\n        out.append(r / 2)\n    return out\n"),
            ("main.py", "from shop import total\n\nprint(total([1]))\n"),
            ("tests/test_shop.py", "from shop import halved, total\n\n\ndef test_total():\n    assert total([1]) == 1\n\n\ndef test_halved():\n    assert halved([2]) == [1]\n"),
            ("tests/test_both.py", "from shop import total\n\n\ndef test_two():\n    assert total([1, 2]) == 3\n"),
        ]);
        assert!(trim(dir.path(), every()).unwrap().gone.is_empty());
        let out = trim(dir.path(), Asked { tests: true, ..every() }).unwrap();
        assert_eq!(out.gone[0].tests, ["tests/test_shop.py:8 test_halved"], "{:?}", out.kept);
        assert_eq!(out.files["shop.py"].1.as_deref(), Some("def total(rows):\n    return sum(rows)\n"));
        assert_eq!(out.files["tests/test_shop.py"].1.as_deref(), Some("from shop import total\n\n\ndef test_total():\n    assert total([1]) == 1\n"));
    }

    #[test]
    fn a_letter_of_its_own_does_not_block_writing() {
        // The letter that stands for a lost byte, as a letter of its own: the file is text.
        let dir = project(&[("a.mjs", "export function clean(s) {\n  return s.replace(/�/gu, \"\");\n}\n\nexport function spare(s) {\n  const out = [];\n  for (const c of s) out.push(c);\n  return out;\n}\n"), ("main.mjs", "import { clean } from \"./a.mjs\";\nconsole.log(clean(\"x\"));\n")]);
        assert!(std::str::from_utf8(&std::fs::read(dir.path().join("a.mjs")).unwrap()).is_ok());
        let out = trim(dir.path(), every()).unwrap();
        assert_eq!(names(&out), [("spare", false)], "{:?}", out.kept);
        assert!(out.files["a.mjs"].1.as_deref().unwrap().contains("/�/gu"));
    }

    #[test]
    fn a_byte_that_is_not_utf8_blocks_writing() {
        let dir = project(&[("main.mjs", "import { clean } from \"./a.mjs\";\nconsole.log(clean(\"x\"));\n")]);
        let mut bytes = b"export function clean(s) {\n  return s;\n}\n\nexport function spare(s) {\n  const out = [];\n  for (const c of s) out.push(c);\n  return out;\n}\n// ".to_vec();
        bytes.extend([0xff, b'\n']);
        std::fs::write(dir.path().join("a.mjs"), bytes).unwrap();
        let out = trim(dir.path(), every()).unwrap();
        assert!(names(&out).is_empty(), "{:?}", names(&out));
        assert!(out.kept.iter().any(|k| k.why == "a letter of its file is not UTF-8: it cannot be written back"), "{:?}", out.kept);
    }

    #[test]
    fn tests_without_a_name_go_one_by_one() {
        let dir = project(&[
            ("package.json", "{\"name\": \"a\", \"private\": true, \"type\": \"module\", \"main\": \"src/main.js\"}"),
            ("src/main.js", "import { shown } from './shown.js';\n\nshown();\n"),
            ("src/shown.js", "export function shown() {\n  console.log('shown');\n}\n\nexport function halved(rows) {\n  const out = [];\n  for (const r of rows) out.push(r / 2);\n  return out;\n}\n"),
            ("src/old.js", "export function old(rows) {\n  const out = [];\n  for (const r of rows) out.push(r * 2);\n  return out;\n}\n"),
            ("src/shown.test.js", "import { describe, expect, it } from 'vitest';\nimport { halved, shown } from './shown.js';\n\nconst rows = () => halved([2]);\n\ndescribe('shown', () => {\n  it('shows', () => {\n    expect(shown()).toBe(undefined);\n  });\n\n  it('halves what is shown', () => {\n    shown();\n    expect(rows()).toEqual([1]);\n  });\n});\n"),
            ("src/old.test.js", "import { describe, expect, it } from 'vitest';\nimport { old } from './old.js';\n\ndescribe('old', () => {\n  it('doubles', () => {\n    expect(old([1])).toEqual([2]);\n  });\n});\n"),
        ]);
        let out = trim(dir.path(), Asked { tests: true, ..every() }).unwrap();
        // The test of `halved` calls `shown` too, which stays: both stay.
        assert_eq!(names(&out), [("old.js", false)], "{:?}", out.kept);
        assert!(!out.files.contains_key("src/shown.test.js"), "{:?}", out.files.keys().collect::<Vec<_>>());
        assert!(out.kept.iter().any(|k| k.name == "halved" && k.why.ends_with("also tests src/shown.js:1 shown")), "{:?}", out.kept);
        assert_eq!(out.files["src/old.test.js"].1, None);
    }

    #[test]
    fn a_test_that_also_checks_living_code_stays_with_what_it_checks() {
        let dir = project(&[
            ("lib.mjs", "export function liveAdd(x) {\n  return x + 1;\n}\n\nexport function testOnlyDouble(x) {\n  return x * 2;\n}\n"),
            ("main.mjs", "import { liveAdd } from \"./lib.mjs\";\nconsole.log(liveAdd(1));\n"),
            ("test/lib.test.mjs", "import assert from \"node:assert/strict\";\nimport test from \"node:test\";\nimport { liveAdd, testOnlyDouble } from \"../lib.mjs\";\n\ntest(\"liveAdd increments\", () => {\n  assert.equal(liveAdd(1), 2);\n  assert.equal(testOnlyDouble(2), 4);\n});\n\ntest(\"liveAdd handles zero\", () => {\n  assert.equal(liveAdd(0), 1);\n});\n"),
        ]);
        let out = trim(dir.path(), Asked { tests: true, ..every() }).unwrap();
        assert!(names(&out).is_empty(), "{:?}", out.kept);
        assert_eq!(out.kept.len(), 1, "{:?}", out.kept);
        assert_eq!(out.kept[0].name, "testOnlyDouble");
        assert!(out.kept[0].why.ends_with("also tests lib.mjs:1 liveAdd"), "{}", out.kept[0].why);
    }

    #[test]
    fn a_test_that_alone_tests_something_alive_stays() {
        let dir = project(&[
            ("shop.py", "def total(rows):\n    return sum(rows)\n\n\ndef halved(rows):\n    out = []\n    for r in rows:\n        out.append(r / 2)\n    return out\n"),
            ("main.py", "from shop import total\n\nprint(total([1]))\n"),
            ("tests/test_shop.py", "from shop import halved, total\n\n\ndef test_halved():\n    assert halved([total([1]) * 2]) == [1]\n"),
        ]);
        let out = trim(dir.path(), Asked { tests: true, ..every() }).unwrap();
        assert!(out.gone.is_empty());
        assert_eq!(out.kept[0].why, "only tests use it, and tests/test_shop.py:4 test_halved also tests shop.py:1 total");
    }

    #[test]
    fn a_fixture_is_asked_for_by_names_that_nothing_tells() {
        let dir = project(&[
            ("shop.py", "def total(rows):\n    return sum(rows)\n\n\ndef halved(rows):\n    out = []\n    for r in rows:\n        out.append(r / 2)\n    return out\n"),
            ("main.py", "from shop import total\n\nprint(total([1]))\n"),
            ("tests/test_shop.py", "import pytest\nfrom shop import halved\n\n\n@pytest.fixture\ndef half():\n    return halved([2])\n\n\ndef test_halved(half):\n    assert half == [1]\n"),
        ]);
        assert!(trim(dir.path(), Asked { tests: true, ..every() }).unwrap().gone.is_empty());
    }

    #[test]
    fn what_a_package_offers_for_nobody_goes() {
        let dir = project(&[
            ("shop/__init__.py", "from .rates import halved, total\n\n__all__ = [\"halved\", \"total\"]\n"),
            ("shop/rates.py", "def total(rows):\n    return sum(rows)\n\n\ndef halved(rows):\n    out = []\n    for r in rows:\n        out.append(r / 2)\n    return out\n"),
            ("main.py", "from shop import total\n\nprint(total([1]))\n"),
            ("web/main.js", "import { shown } from './shown.js';\n\nshown();\n"),
            ("web/shown.js", "function shown() {\n  return used();\n}\n\nfunction used() {\n  return 1;\n}\n\nfunction old(a) {\n  const b = a + 1;\n  const c = b * 2;\n  return c;\n}\n\nexport { shown, used, old };\n"),
        ]);
        let out = trim(dir.path(), every()).unwrap();
        assert_eq!(out.files["shop/__init__.py"].1.as_deref(), Some("from .rates import total\n\n__all__ = [\"total\"]\n"), "{:?} {:?}", out.gone, out.kept);
        assert_eq!(out.files["shop/rates.py"].1.as_deref(), Some("def total(rows):\n    return sum(rows)\n"));
        let shown = out.files["web/shown.js"].1.as_deref().unwrap();
        assert!(shown.ends_with("  return 1;\n}\n\nexport { shown, used };\n"), "{shown} {:?} {:?}", out.gone, out.kept);
    }

    const LINES: &str = " {\n  let a = b;\n  b = a;\n  a = b;\n  return a;\n}\n";

    /// Nothing says that this package is published, nor that it is not: told, never as safe, and not
    /// taken out, with `--all` either, unless it is named.
    #[test]
    fn what_a_package_may_ship_is_told_and_stays() {
        let sorted = |list: std::slice::Iter<'_, Gone>| { let mut out: Vec<String> = list.map(|g| g.name.clone()).collect(); out.sort(); out };
        let index = "import { cart } from './lib/total.js';\nimport { spare } from './lib/spare.js';\n\nfunction draft(b) {\n  let a = b;\n  a = spare(a);\n  b = a;\n  return b;\n}\n\nconsole.log(cart(1));\n";
        let total = format!("export function cart(b){LINES}\nfunction lost(b){LINES}\nexport function sumUp(b){LINES}");
        let (spare, alone) = (format!("export function spare(b){LINES}"), format!("export function alone(b){LINES}"));
        let word = format!("export function byItself(b){LINES}byItself(1);\nexport function near(b){LINES}function early(b) {{\n  let a = later(b);\n  b = a;\n  a = b;\n  return a;\n}}\nexport function later(b) {{\n  let a = deep(b);\n  b = a;\n  a = b;\n  return a;\n}}\nfunction deep(b){LINES}");
        let with = |more: &str| {
            let manifest = format!("{{\"name\":\"shop\",\"version\":\"1.0.0\"{more}}}");
            let files = [("package.json", manifest.as_str()), ("index.js", index), ("lib/total.js", &total), ("lib/spare.js", &spare), ("lib/alone.js", &alone), ("lib/word.js", &word), ("cli.js", "import { near } from './lib/word.js';\nnear(1);\n")];
            let dir = tempfile::tempdir().unwrap();
            for (path, text) in files {
                std::fs::create_dir_all(dir.path().join(path).parent().unwrap()).unwrap();
                std::fs::write(dir.path().join(path), text).unwrap();
            }
            let taken = |all: bool| { let out = trim(dir.path(), Asked { all, ..Asked::default() }).unwrap(); (sorted(out.gone.iter()), sorted(out.open.iter())) };
            let open = trim(dir.path(), every()).unwrap().open;
            let named = open.iter().find(|g| g.name == "alone.js").map(|g| sorted(trim(dir.path(), Asked { only: &[g.id.clone()], ..every() }).unwrap().gone.iter()));
            let mut told: Vec<(String, bool, bool)> = crate::analyze(dir.path(), "").unwrap().found.into_iter().filter(|f| gate::SHOWN.contains(&f.group)).map(|f| (f.name.clone(), f.safe, f.check.iter().any(|c| c == gate::MAYBE))).collect();
            told.sort();
            (told, taken(false), taken(true), named)
        };
        let all_of = |list: &[&str]| list.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        let everything = ["alone.js", "byItself", "deep", "draft", "early", "later", "lost", "spare.js", "sumUp"];
        let (told, plain, all, named) = with(",\"main\":\"index.js\",\"bin\":\"cli.js\"");
        let told: Vec<_> = told.iter().map(|(n, safe, maybe)| (n.as_str(), *safe, *maybe)).collect();
        assert_eq!(told, [("alone.js", false, true), ("byItself", false, true), ("draft", true, false), ("early", true, false), ("later", false, true), ("lost", true, false), ("sumUp", false, true)]);
        let (goes, stays) = (all_of(&["draft", "early", "lost"]), all_of(&["alone.js", "byItself", "sumUp"]));
        assert_eq!((plain, all, named), ((goes.clone(), stays.clone()), (goes, stays), Some(all_of(&["alone.js"]))));
        // It says that it stays at home.
        let (told, plain, all, named) = with(",\"main\":\"index.js\",\"bin\":\"cli.js\",\"private\":true");
        assert!(told.iter().all(|t| !t.2), "{told:?}");
        // A file that a change leaves without a user is for the next list.
        let plainly = all_of(&everything.iter().copied().filter(|n| *n != "spare.js").collect::<Vec<_>>());
        assert_eq!((plain, all, named), ((plainly, Vec::new()), (all_of(&everything), Vec::new()), None));
    }

    /// `_internal` stands in `module.exports`: only its entry there can go, and
    /// asking for it by its id takes that entry out, with nothing kept.
    #[test]
    fn an_entry_in_module_exports_goes_by_its_id() {
        let dir = project(&[
            ("package.json", "{\"name\": \"demo-lib\", \"version\": \"1.0.0\", \"main\": \"src/index.js\"}\n"),
            ("src/index.js", "module.exports = { hello: () => \"hi\" };\n"),
            ("src/util.js", "function _internal() {\n  return 42;\n}\nfunction run() {\n  return _internal() + 1;\n}\nmodule.exports = {\n  _internal,\n  run,\n};\n"),
            ("src/app.js", "const { run } = require(\"./util\");\nconsole.log(run());\n"),
        ]);
        let open = trim(dir.path(), every()).unwrap().open;
        assert_eq!(open.len(), 1, "{open:?}");
        assert_eq!(open[0].name, "_internal");
        assert!(open[0].why.starts_with("only its entry in `module.exports` can go"), "{}", open[0].why);
        let out = trim(dir.path(), Asked { only: &[open[0].id.clone()], ..Asked::default() }).unwrap();
        assert_eq!(names(&out), [("_internal", false)], "{:?}", out.kept);
        assert!(out.kept.is_empty(), "{:?}", out.kept);
        let text = out.files["src/util.js"].1.as_deref().unwrap_or("");
        assert!(!text.contains("\n  _internal,\n"), "{text}");
        assert!(text.contains("  run,\n"), "{text}");
    }
}
