//! All that may be written several times, one line each: for an agent that opens
//! what it wants to judge. Two hundred lines cost it what ten families told in
//! full do.
use crate::sorting::Sorting;
use crate::{explain, App, Ready};
use sci_dup::record::What;
use sci_dup::{Level, Rank};
use sci_engine::files::below;
use sci_engine::lines::Lines;
use sci_engine::list::Entry;
use sci_engine::pair::Text;
use sci_engine::reuse::Candidate;
use sci_engine::wrote::Wrote;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// Entries told at once, and at most.
pub const USUAL: usize = 300;
pub const MOST: usize = 400;
/// Of one change: who made it is about to end, and the best come first.
pub const CHANGE: usize = 18;
/// Functions told as the closest to one that was written, and the chance from which: a helper that was there is too
/// short or too different to be a copy. It brings little yet, one pair of 21: `bench/v5/audit/HUMAN.md`.
const CLOSEST: (usize, f32) = (3, 0.1);
/// The same for one that may do a few of the lines written.
const DOES: (usize, f32) = (3, 0.1);
/// Places named for one: the count tells the rest.
const PLACES: usize = 4;
/// Texts named for one, and the length of each.
const SAYS: (usize, usize) = (3, 40);

/// The same lines for who has just written one of their places.
const OF_A_CHANGE: &str = "\
What may be written twice and touches the lines of this change. Nobody has judged it: most of it is not worth a change.
One line = what may be alike (* = readers mostly wanted such copies in one place), then the places, first the one this change wrote: path:first-last name. closest = a function this change wrote, then those there most like it: should it call one of them? may do these lines = lines of this change, then functions there that may do just that: call one? `./x` is a file beside the one before, `:a-b` is the same file, `+n` more are not named. same job? = alike in names and words, not in text; part, lines = inside longer functions; differs: = where they part.";

const HOW: Sorting = Sorting {
    read: "All the code was compared, and every place that may be written twice is given. It is",
    keep: "\
One line = number, what may be alike, then the places: path:first-last name. A small number is surer, and a star after it says that readers of such copies found more than half of them worth merging. `./x` is a file beside the one before, `:a-b` is the same file, `+n` says that n more places are not named.
  same | same, names changed | same shape | nearly same | same part = the text is alike; same job? = the names and words are alike, the text is not; classes, files = as a whole;
  lines = lines of a page, a script or a style, or a few lines of code inside longer functions; values = texts or numbers written without a name;
  table, constant, query, pattern, rule, address… = the same values written in several places, some of them named after the colon.
  differs: at the end = where they have already parted, the first of it; if at the end = what has to be true for them to be the same, not seen.
The lines are put together by the file of their first place, the files with most lines first. Open a file once and judge all its lines together.

Keep a line when a careful maintainer who knows the project would accept to write it once: one function called by the others, one constant or one table read by all, one query. A change made in one place and forgotten in the other would be a fault: that is the best sign. Different names, another way of writing or a parameter for what differs do not matter.
Leave out: what is trivial, imposed by a framework or an interface, repeated in tests only, kept apart on purpose, generated or copied from elsewhere, equal by chance, or in a script that runs once.
",
    says: "Names and paths",
    open: ("before you keep it", ""),
    several: "tell of the same copies, keep the one that says it best; keep both if they are two changes.",
    marks: [
        "a change made in one place and forgotten in the other would be a fault, or the same work is really written twice",
        "the places do the same thing or hold the same value for the same reason, and writing it once is small and safe: a careful maintainer would accept it in review, even if nobody has complained",
        "trivial, imposed, apart on purpose, equal by chance, or not worth harder code",
    ],
    others: "Give them in two groups, and say so: first the sure ones, the lines with a star that you marked A; then those to look at, all the others that you keep.\n\
Two people who each read all the code of projects of this size wrote some thirty such places each, twenty of them the same: a reader who ends with ten has been too strict, and should go back to the values, the short rules and the lines of pages that must change together. A reader who ends with a hundred has not opened the code.",
};

fn kind(level: Level) -> &'static str {
    match level {
        Level::File => "whole files",
        Level::Exact => "same",
        Level::Renamed => "same, names changed",
        Level::Shape => "same shape",
        Level::Gapped => "nearly same",
        Level::Region => "same part",
        Level::Job => "same job?",
        Level::Block => "part, same job?",
        Level::Class => "classes",
        Level::Module => "files",
    }
}

/// The folder of a place is not said twice: `./b.py`, and `:20-31` in the same file.
fn places<'a>(all: impl ExactSizeIterator<Item = (&'a str, &'a str, (u32, u32))>) -> String {
    let count = all.len();
    let folder = |path: &'a str| path.rsplit_once('/').map_or("", |(folder, _)| folder);
    let mut last: Option<&str> = None;
    let mut out: Vec<String> = Vec::new();
    for (path, name, (from, to)) in all.take(PLACES) {
        let at = match last {
            Some(l) if l == path => String::new(),
            Some(l) if !folder(path).is_empty() && folder(l) == folder(path) => format!("./{}", &path[folder(path).len() + 1..]),
            _ => path.to_owned(),
        };
        last = Some(path);
        let name = name.rsplit('.').next().filter(|n| !n.is_empty() && !path.ends_with(name)).map_or(String::new(), |n| format!(" {n}"));
        out.push(if from == to { format!("{at}:{from}{name}") } else { format!("{at}:{from}-{to}{name}") });
    }
    let more = if count > PLACES { format!(" +{}", count - PLACES) } else { String::new() };
    out.join(" ; ") + &more
}

fn says(what: &str, texts: &[String]) -> String {
    let short = |s: &String| sci_uast::cut(&s.split_whitespace().collect::<Vec<_>>().join(" "), SAYS.1);
    format!("{what}: {}", texts.iter().take(SAYS.0).map(short).collect::<Vec<_>>().join(", "))
}

pub(crate) fn line(entry: &Entry) -> String {
    let (mut what, places) = match entry {
        Entry::Copies(f) if !explain::holds(f) => {
            // The level is that of the text: what a name stands for may part them, or the words of a page.
            let apart: Vec<String> = f.why.iter().flat_map(|d| &d.swaps).filter(|s| s.what != Some(What::Local)).take(2).map(|s| format!("{} / {}", if s.a.is_empty() { "nothing" } else { s.a.as_str() }, if s.b.is_empty() { "nothing" } else { s.b.as_str() })).collect();
            let apart = if apart.is_empty() { String::new() } else { format!(" | differs: {}", apart.join(", ")) };
            ("nearly same".to_owned(), places(f.places.iter().map(|p| (p.path.as_str(), p.name.as_str(), p.lines))) + &apart)
        }
        Entry::Copies(f) => {
            let mut granted: Vec<&str> = f.why.iter().chain(f.others.iter().filter_map(|o| o.0.as_ref())).flat_map(|d| &d.granted).map(String::as_str).collect();
            granted.sort_unstable();
            granted.dedup();
            let granted = if granted.is_empty() { String::new() } else { format!(" | if {}", granted.into_iter().take(2).collect::<Vec<_>>().join(" and if ")) };
            (kind(f.level).to_owned(), places(f.places.iter().map(|p| (p.path.as_str(), p.name.as_str(), p.lines))) + &granted)
        }
        Entry::Data(f) => (says(f.what.word(), &f.shares), places(f.places.iter().map(|p| (p.path.as_str(), p.name.as_str(), p.lines))) + &crate::rules::differs(&f.drift).first().map_or(String::new(), |d| format!(" | {d}"))),
        Entry::Repeated(f) => (says(f.what.word(), &f.says), places(f.places.iter().map(|(path, lines)| (path.as_str(), "", *lines)))),
    };
    if matches!(entry, Entry::Copies(f) if f.rank == Rank::Either) {
        what += ", alternatives of one build";
    }
    format!("{what} | {places}")
}

fn inside(entry: &Entry, under: &str) -> bool {
    match entry {
        Entry::Copies(f) => f.places.iter().any(|p| below(&p.path, under)),
        Entry::Data(f) => f.places.iter().any(|p| below(&p.path, under)),
        Entry::Repeated(f) => f.places.iter().any(|(path, _)| below(path, under)),
    }
}

/// Whether the list reads something in this folder that no other command does.
pub fn reads(app: &App, under: &str) -> bool {
    !sci_engine::files::others(app.engine().root(), |path| below(path, under) && sci_rules::lines::reads(path)).is_empty()
}

/// Where its first place is.
fn file(entry: &Entry) -> &str {
    match entry {
        Entry::Copies(f) => &f.places[0].path,
        Entry::Data(f) => &f.places[0].path,
        Entry::Repeated(f) => &f.places[0].0,
    }
}

/// Lines put together by their file, the files with most of them first, then those of the surest.
fn grouped(lines: Vec<(&str, String)>) -> Vec<(&str, Vec<String>)> {
    let mut out: Vec<(&str, Vec<String>)> = Vec::new();
    let mut at = HashMap::new();
    for (file, line) in lines {
        let n = *at.entry(file).or_insert_with(|| {
            out.push((file, Vec::new()));
            out.len() - 1
        });
        out[n].1.push(line);
    }
    out.sort_by_key(|(_, lines)| std::cmp::Reverse(lines.len()));
    out
}

/// Say of the copies that will be shown where they part.
fn part<'a>(app: &App, shown: impl Iterator<Item = &'a mut Entry>) {
    app.engine().differs(shown.filter_map(|e| match e {
        Entry::Copies(f) if matches!(f.level, Level::Exact | Level::Renamed) => Some(f),
        _ => None,
    }).collect());
}

/// Put first the places that the change wrote; whether it has one.
fn touched(entry: &mut Entry, wrote: &Wrote) -> bool {
    fn first<T>(places: &mut [T], theirs: impl Fn(&T) -> bool) -> bool {
        places.sort_by_key(|p| !theirs(p));
        places.first().is_some_and(theirs)
    }
    match entry {
        Entry::Copies(f) => first(&mut f.places, |p| wrote.touches(&p.path, p.lines)),
        Entry::Data(f) => first(&mut f.places, |p| wrote.touches(&p.path, p.lines)),
        Entry::Repeated(f) => first(&mut f.places, |(path, lines)| wrote.touches(path, *lines)),
    }
}

/// Lines of the list, and what it says of each: its first place, and all it names.
struct Told {
    line: String,
    file: String,
    places: Vec<(String, (u32, u32))>,
}

impl Told {
    fn of(entry: &Entry) -> Self {
        let places = match entry {
            Entry::Copies(f) => f.places.iter().map(|p| (p.path.clone(), p.lines)).collect(),
            Entry::Data(f) => f.places.iter().map(|p| (p.path.clone(), p.lines)).collect(),
            Entry::Repeated(f) => f.places.clone(),
        };
        Self { line: format!("{}{}", if entry.sure() { "* " } else { "" }, line(entry)), file: file(entry).to_owned(), places }
    }

    /// Whether it names both already, each in a place of its own.
    fn has(&self, a: (&str, (u32, u32)), b: (&str, (u32, u32))) -> bool {
        let at = |of: (&str, (u32, u32))| self.places.iter().position(|(path, lines)| path == of.0 && lines.0 <= of.1.1 && of.1.0 <= lines.1);
        matches!((at(a), at(b)), (Some(a), Some(b)) if a != b)
    }
}

/// One line for each function that the change wrote and those there that are most like it, when one may be the one to
/// call. What `told` has already is left out.
fn closest(app: &App, ready: &Ready, wrote: &Wrote, told: &[Told]) -> Vec<Told> {
    let files = ready.functions.files.iter().filter(|(path, _)| !sci_dup::is_test(path));
    let written = files.flat_map(|(path, o)| o.functions.iter().map(move |f| (path, (f.start_line, f.end_line)))).filter(|(path, lines)| wrote.touches(path, *lines));
    let written: HashSet<(String, (u32, u32))> = written.map(|(path, lines)| (path.to_string(), lines)).collect();
    if written.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<(f32, Told)> = Vec::new();
    for w in app.engine().closest(&ready.functions, &written, CLOSEST.0) {
        let known = |c: &Candidate| told.iter().chain(out.iter().map(|(_, t)| t)).any(|t| t.has((&w.path, w.lines), (&c.path, c.lines)));
        let may = |c: &&Candidate| c.told >= Some(CLOSEST.1) && !c.calls && c.twin.is_none() && !sci_dup::is_test(&c.path) && !known(c);
        let found: Vec<&Candidate> = w.candidates.iter().filter(may).collect();
        let Some(chance) = found.first().and_then(|c| c.told) else { continue };
        let named: Vec<(&str, &str, (u32, u32))> = std::iter::once((&*w.path, &*w.name, w.lines)).chain(found.iter().map(|c| (&*c.path, &*c.name, c.lines))).collect();
        let line = format!("closest | {}", places(named.iter().copied()));
        out.push((chance, Told { line, file: w.path.clone(), places: named.iter().map(|(path, _, lines)| (path.to_string(), *lines)).collect() }));
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.into_iter().map(|(_, told)| told).collect()
}

/// One line for each function whose new lines a small one there may do: those lines, then the first ones to call.
fn does(app: &App, ready: &Ready, wrote: &Wrote, told: &[Told]) -> Vec<Told> {
    let functions = &ready.functions;
    let lines = Lines::new(app.engine(), functions);
    let mut out: Vec<(f32, Told)> = Vec::new();
    for (path, outline) in functions.files.iter().filter(|(path, _)| !sci_dup::is_test(path)) {
        let new = outline.functions.iter().filter_map(|f| Some((f, wrote.within(path, (f.start_line, f.end_line))?)));
        let new: Vec<_> = new.collect();
        let Some(text) = new.first().and_then(|_| Text::open(app.engine().root(), path)) else { continue };
        for (f, only) in new {
            let Some(side) = text.function(f.start, f.end) else { continue };
            let mut found = lines.told(&side, Some(only));
            found.retain(|d| d.chance >= DOES.1);
            let Some(first) = found.first() else { continue };
            let (at, chance) = (first.lines, first.chance);
            let named: Vec<(&str, &str, (u32, u32))> = found.iter().take(DOES.0).map(|d| functions.get(d.doc)).map(|(path, _, f)| (path, &*f.name, (f.start_line, f.end_line))).collect();
            if told.iter().any(|t| t.has((path, at), (named[0].0, named[0].2))) {
                continue;
            }
            let all: Vec<_> = std::iter::once((&**path, &*f.name, at)).chain(named).collect();
            let line = format!("may do these lines | {}", places(all.iter().copied()));
            out.push((chance, Told { line, file: path.to_string(), places: all.iter().map(|(path, _, lines)| (path.to_string(), *lines)).collect() }));
        }
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.into_iter().map(|(_, told)| told).collect()
}

/// Each of the two in its own order, and its share of the first ones: what makes one sure says nothing of the other.
fn shared(a: Vec<Told>, b: Vec<Told>) -> Vec<Told> {
    let part = |list: Vec<Told>| {
        let count = list.len() as f32;
        list.into_iter().enumerate().map(move |(n, told)| ((n as f32 + 0.5) / count, told))
    };
    let mut all: Vec<(f32, Told)> = part(a).chain(part(b)).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all.into_iter().map(|(_, told)| told).collect()
}

/// The surest of what touches the lines written since `base`, from [`sci_engine::Engine::since`]: the lines of the
/// list, and the functions that the new ones may have to call.
pub fn of_change(app: &App, ready: &Ready, base: &str) -> std::io::Result<Value> {
    let wrote = app.engine().wrote(base)?;
    let mut told: Vec<Told> = Vec::new();
    if !wrote.is_empty() {
        let mut found = app.engine().list(&ready.state, &ready.functions);
        found.retain_mut(|e| touched(e, &wrote));
        part(app, found.iter_mut().take(CHANGE));
        told.extend(found.iter().map(Told::of));
        let closest = closest(app, ready, &wrote, &told);
        let mut does = does(app, ready, &wrote, &told);
        does.retain(|d| !closest.iter().any(|c| c.places[0].0 == d.places[0].0 && c.places[1..].contains(&d.places[1])));
        told = shared(shared(told, closest), does);
    }
    let total = told.len();
    told.truncate(CHANGE);
    let mut out = json!({"list": by_file(told.iter().map(|t| (t.file.as_str(), t.line.clone())).collect()), "total": total});
    if total > 0 {
        out["how"] = HOW.short(OF_A_CHANGE).into();
    }
    Ok(out)
}

fn by_file(lines: Vec<(&str, String)>) -> Vec<Value> {
    grouped(lines).into_iter().map(|(file, lines)| json!({"path": file, "lines": lines})).collect()
}

/// The surest that were not read yet, `skip` of them, by file. The numbers are those of the whole list.
pub fn list(app: &App, ready: &Ready, under: &str, skip: usize, limit: usize) -> Value {
    let mut found = app.engine().list(&ready.state, &ready.functions);
    found.retain(|e| inside(e, under));
    part(app, found.iter_mut().skip(skip).take(limit.clamp(1, MOST)));
    let shown: Vec<(&str, String)> = found.iter().enumerate().skip(skip).take(limit.clamp(1, MOST)).map(|(n, e)| (file(e), format!("{}{} {}", n + 1, if e.sure() { "*" } else { "" }, line(e)))).collect();
    let next = skip + shown.len();
    let mut out = json!({
        "how": HOW.text(),
        "list": by_file(shown),
        "total": found.len(),
    });
    if next < found.len() {
        out["next"] = next.into();
    }
    if let Some(other) = ready.state.unread() {
        out["not_read"] = other.into();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_said_once() {
        let all = [("a/b/c.py", "C.run", (1, 9)), ("a/b/d.py", "", (4, 4)), ("a/b/d.py", "go", (7, 8)), ("top.py", "top.py", (1, 90)), ("e.py", "x", (1, 2))];
        assert_eq!(places(all.into_iter()), "a/b/c.py:1-9 run ; ./d.py:4 ; :7-8 go ; top.py:1-90 +1");
        assert_eq!(says("constant", &["A  =\n1".into(), "x".repeat(80)]), format!("constant: A = 1, {}…", "x".repeat(39)));
    }

    #[test]
    fn a_file_is_opened_once() {
        let line = |file, n: u32| (file, n.to_string());
        let out = grouped(vec![line("a", 1), line("b", 2), line("c", 3), line("b", 4)]);
        assert_eq!(out, [("b", vec!["2".to_owned(), "4".into()]), ("a", vec!["1".into()]), ("c", vec!["3".into()])]);
    }
}
