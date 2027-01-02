//! One sentence of evidence and one of advice for a pair of functions.
use sci_dup::record::What;
use sci_dup::{Diff, Level, Lines};
use sci_engine::copies::{Family, Place};
use sci_engine::pair::Text;
use sci_run::{ParamKind, Parameter, Verdict};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::rc::Rc;

const SHOWN: usize = 4;

/// What executing both showed.
fn ran(verdict: Option<&Verdict>) -> Vec<String> {
    let mut out = Vec::new();
    match verdict {
        Some(Verdict::Equal { worlds, assuming, .. }) => {
            out.push(format!("same results in {worlds} generated situations{}", granted(assuming)));
        }
        // Not run: what differs is said below.
        Some(Verdict::Mergeable { worlds: 0, .. }) => {}
        Some(Verdict::Mergeable { parameters, worlds, assuming, .. }) => {
            let (mut normal, mut types, mut queries): (Vec<String>, Vec<String>, Vec<String>) = (Vec::new(), Vec::new(), Vec::new());
            for p in parameters {
                if p.types {
                    types.push(format!("`{}` / `{}`", short(&p.left), short(&p.right)));
                } else if let Some(beyond) = beyond(p) {
                    let (left, right) = (short(unquoted(&p.left)), short(unquoted(&p.right)));
                    queries.push(match beyond {
                        Beyond::Query => format!("same code around two different queries: `{left}` / `{right}`"),
                        Beyond::Regex => format!("same code around two different regular expressions: `{left}` / `{right}`"),
                        Beyond::Constant => format!("same code around two different constants: `{left}` / `{right}`"),
                        Beyond::Text => format!("same code around two different texts: `{left}` / `{right}`"),
                        Beyond::List(a, b) => {
                            let length = if a != b { format!(" of {a} and {b} entries") } else { String::new() };
                            format!("same code around two different lists{length}: `{left}` / `{right}`")
                        }
                    });
                } else {
                    normal.push(match (p.option, p.left.as_str(), p.right.as_str()) {
                        (true, one, "nothing") | (true, "nothing", one) => format!("doing {} or not", short(one)),
                        // Two values under one name, when that name is one word.
                        (_, one, other) if short(one) == short(other) && word(&short(one)) => format!("the value of `{}`", short(one)),
                        // No name of its own: the two texts that differ, shortened.
                        _ => format!("{} / {}", shown_side(&p.left), shown_side(&p.right)),
                    });
                }
            }
            if !types.is_empty() {
                out.push(format!("their types differ, {}", types.join(", ")));
            }
            out.extend(queries);
            if !normal.is_empty() {
                let one = normal.len() == 1;
                out.push(format!(
                    "same results in {worlds} generated situations once {} {} a parameter{}",
                    list(normal.into_iter()),
                    if one { "is" } else { "are each" },
                    granted(assuming),
                ));
            }
        }
        // It rests on answers made up for what is not known: true somewhere, perhaps, and not here.
        Some(Verdict::Different { proved: false, .. }) => {}
        // A value that cannot be written either way: say that both change it.
        Some(Verdict::Different { left, right, .. }) if left == right && left.strip_prefix("changes ").is_some_and(|name| name.starts_with('`') && name.ends_with('`')) => {
            out.push(format!("both change {}, not to the same value", left.strip_prefix("changes ").unwrap()));
        }
        // A text and the list of its letters: nothing is said of the results.
        Some(Verdict::Different { left, right, .. }) if letters(left, right) => {}
        // Nothing a reader could check, or a parameter that only one of them takes.
        Some(Verdict::Different { input, left, right, .. }) if opaque(left) || opaque(right) || input.contains("arg10") => {}
        // What differs cannot be shown: nothing to say. Two runs that both go
        // on past their lines differ by nothing that can be shown either.
        Some(Verdict::Different { left, right, .. }) if side(left) == side(right) => {}
        Some(Verdict::Different { input, left, right, .. }) if !input.is_empty() => out.push(format!(
            "not interchangeable: with {}, one {} and the other {}",
            short(input),
            side(left),
            side(right)
        )),
        Some(Verdict::Different { left, right, .. }) => {
            out.push(format!("not interchangeable: one {} and the other {}", side(left), side(right)));
        }
        _ => {}
    }
    out
}

/// What was taken for granted, always said.
fn granted(assuming: &[String]) -> String {
    if assuming.is_empty() { String::new() } else { format!(", if {}", assuming.join(" and if ")) }
}

/// The first situation where they differ, in the words of `ran`, when the
/// verdict has a readable input: empty when it has none.
pub fn example(verdict: Option<&Verdict>) -> String {
    ran(verdict).into_iter().find(|s| s.starts_with("not interchangeable: with ")).unwrap_or_default()
}

/// Why these two are worth looking at together.
pub fn evidence(d: &Diff, verdict: Option<&Verdict>) -> String {
    // One text, and other results: something around them differs, which is not said of the code.
    let around = d.same() && matches!(verdict, Some(Verdict::Different { .. }));
    let mut out = if around { Vec::new() } else { ran(verdict) };
    let outside = shown_pieces(
        d.swaps
            .iter()
            .filter(|s| s.what != Some(What::Local))
            .map(|s| (shown_side(&s.a), shown_side(&s.b)))
            .collect(),
    );
    let apart = apart(d);
    if apart == 0 && !d.note.is_empty() {
        out.push("same statements".into());
        out.extend(d.note.iter().cloned());
    } else if apart == 0 && outside.is_empty() && d.rest {
        out.push("alike, not the same code".into());
    } else if apart == 0 && outside.is_empty() {
        out.push("same code, other local names at most".into());
    } else if apart == 0 && !d.rest && matches!(verdict, Some(Verdict::Mergeable { worlds: 1.., .. })) {
        // What differs was just said: it is what must become a parameter.
        out.push("same statements".into());
    } else if apart == 0 {
        let same = if d.rest { "" } else { "same statements; " };
        out.push(format!("{same}they differ by {}{}", list(outside.into_iter()), if d.rest { ", among others" } else { "" }));
    } else {
        // A condition only one side tests is named first; what is said last is
        // where these statements are.
        out.extend(also_tests(d));
        if !outside.is_empty() || !d.inner.is_empty() || !d.extra.is_empty() {
            let by = differ_by(d);
            if !by.is_empty() {
                out.push(format!("they differ by {by}"));
            }
        }
        let differ = counted(d);
        out.push(format!("{differ} statement{}", if differ == 1 { " differs" } else { "s differ" }));
    }
    out.join("; ")
}

/// Conditions only one side tests, inside a statement that differs.
fn also_tests(d: &Diff) -> Vec<String> {
    d.extra
        .iter()
        .filter_map(|e| {
            let headed = e.text.starts_with("|| ") || e.text.starts_with("&& ");
            let tailed = e.text.ends_with(" ||") || e.text.ends_with(" &&");
            if !headed && !tailed {
                return None;
            }
            let mut text = e.text.as_str();
            loop {
                let next = text.strip_prefix("|| ").or_else(|| text.strip_prefix("&& ")).or_else(|| text.strip_suffix(" ||")).or_else(|| text.strip_suffix(" &&"));
                match next {
                    Some(rest) => text = rest,
                    None => break,
                }
            }
            Some(format!("line {} also tests `{}`", e.line, short(text)))
        })
        .collect()
}

/// What two places differ by: swaps outside the statements that differ,
/// pieces inside them and runs only one side has. First three, then the rest.
fn differ_by(d: &Diff) -> String {
    let mut seen: Vec<(&str, &str)> = Vec::new();
    let mut sides: Vec<(String, String)> = Vec::new();
    let mut weights: Vec<usize> = Vec::new();
    for s in d.swaps.iter().chain(d.inner.iter()).filter(|s| s.what != Some(What::Local)) {
        if seen.contains(&(s.a.as_str(), s.b.as_str())) {
            continue;
        }
        seen.push((s.a.as_str(), s.b.as_str()));
        sides.push((shown_side(&s.a), shown_side(&s.b)));
        weights.push(1);
    }
    for e in &d.extra {
        let text = shown_side(&e.text);
        sides.push(if e.first { (text, "nothing".into()) } else { ("nothing".into(), text) });
        weights.push(e.tokens as usize);
    }
    // A side that is only `,` or `;` says nothing when another piece does.
    let more = sides.iter().any(|(a, b)| !punct(a) && !punct(b));
    let (mut total, mut shown) = (0usize, Vec::new());
    for ((a, b), weight) in sides.into_iter().zip(weights) {
        if more && (punct(&a) || punct(&b)) || a == b {
            continue;
        }
        total += weight;
        shown.push(format!("{a} / {b}"));
    }
    let mut out = shown.into_iter().take(3).collect::<Vec<_>>().join(", ");
    if total > 3 {
        out.push_str(&format!(" and {} more in these statements", total - 3));
    }
    out
}

fn lines((from, to): sci_dup::Lines) -> String {
    if from == to { format!("line {from}") } else { format!("lines {from}-{to}") }
}

/// Where the few statements that differ are, then what follows a stretch and was not compared.
fn at(d: &Diff) -> String {
    let beyond = d.beyond;
    let d = &d.apart();
    let changed = d.changed.iter().map(|(a, b)| format!("{} / {}", lines(*a), lines(*b)));
    let first = d.only_a.iter().map(|a| format!("{} of the first alone", lines(*a)));
    let other = d.only_b.iter().map(|b| format!("{} of the other alone", lines(*b)));
    let mut said: Vec<String> = changed.chain(first).chain(other).collect();
    said.dedup();
    if said.len() > SHOWN {
        said.clear();
    }
    let mut out = if said.is_empty() { String::new() } else { format!(" ({})", said.join(", ")) };
    if let Some((a, b)) = beyond {
        let one = |l: sci_dup::Lines, of: &str| if l.0 == 0 { format!("nothing in the {of}") } else { lines(l) };
        out.push_str(&format!("; then the block they open goes on, {} / {}, which is not counted", one(a, "first"), one(b, "other")));
    }
    out
}

/// How far two places are: the same code, other names or values, other statements.
fn far(d: &Diff) -> u8 {
    if d.rest || apart(d) > 0 { 2 } else { u8::from(!d.same()) }
}

/// Statements that one has and the other has not, or not so.
fn apart(d: &Diff) -> usize {
    d.lone()
}

/// Statements that are not the same: those apart, and those where only a value is.
pub(crate) fn counted(d: &Diff) -> usize {
    d.counted()
}

/// Whether the statements that are alike are at least as many as those that
/// differ: a pair where most differ is no pair of copies.
pub(crate) fn alike(f: &Family) -> bool {
    f.differ.is_none_or(|(_, all)| f.statements >= all)
}

/// Whether one statement at least is the same on both sides: two calls in a
/// row and two other calls in a row are no copy.
pub(crate) fn shares(f: &Family) -> bool {
    f.differ.is_none_or(|(apart, _)| apart < f.statements)
}

/// First-place statements that differ from this other place, a value included.
fn apart_lines(d: &Diff) -> BTreeSet<Lines> {
    let n = d.apart();
    n.only_a.iter().chain(n.changed.iter().map(|c| &c.0)).copied().chain(d.swap_lines()).collect()
}

/// Values that differ, apart from local names.
fn values(d: &Diff) -> BTreeSet<(String, String)> {
    d.swaps.iter().filter(|s| s.what != Some(What::Local)).map(|s| (s.a.clone(), s.b.clone())).collect()
}

/// The places after the first with what sets each apart from it, as far as that was looked at.
fn against(f: &Family) -> impl Iterator<Item = Option<&Diff>> {
    std::iter::once(f.why.as_ref()).chain(f.others.iter().map(|(d, _)| d.as_ref()))
}

/// Whether what its level says of a family is true of all its places: the first ones made the level.
pub fn holds(f: &Family) -> bool {
    let most = match f.level {
        Level::Exact => 0,
        Level::Renamed | Level::File => 1,
        _ => return true,
    };
    against(f).flatten().all(|d| far(d) <= most)
}

/// Lines of the places after the first that it has not: they stay whatever is shared.
pub fn stay(f: &Family) -> u32 {
    let span = |l: &sci_dup::Lines| l.1 + 1 - l.0;
    let own = |(p, d): (&Place, Option<&Diff>)| d.map_or(0, |d| d.only_b.iter().chain(d.changed.iter().map(|c| &c.1)).map(span).sum::<u32>().min(span(&p.lines)));
    f.places.iter().skip(1).zip(against(f)).map(own).sum()
}

/// Places told apart from the first two; the count tells the rest.
const ODD: usize = 2;

/// What running a pair said that a group may repeat: the same results, or
/// the same with the same parameters. Nothing, when it said no such thing.
#[derive(PartialEq)]
enum Claim<'a> {
    Equal,
    Mergeable(&'a [sci_run::Parameter]),
}

fn claim(v: Option<&Verdict>) -> Option<Claim<'_>> {
    match v {
        Some(Verdict::Equal { .. }) => Some(Claim::Equal),
        Some(Verdict::Mergeable { parameters, worlds, .. }) if *worlds > 0 => Some(Claim::Mergeable(parameters)),
        _ => None,
    }
}

/// What every place compared with the first has apart from it, told together:
/// every statement that is not the same in all of them, a differing value
/// included. `None` when a place answers otherwise, or says more than this.
fn combined(f: &Family, why: &Diff, runs: bool) -> Option<String> {
    fn kept(v: &Option<Verdict>, runs: bool) -> Option<&Verdict> {
        v.as_ref().filter(|v| runs || !matches!(v, Verdict::Different { .. }))
    }
    // A pair told apart by running it is told of its own place, below.
    let tells_other = |v: &Option<Verdict>| kept(v, runs).is_some_and(|v| matches!(v, Verdict::Different { .. })) && !ran(kept(v, runs)).is_empty();
    if tells_other(&f.verdict) {
        return None;
    }
    let first = claim(f.verdict.as_ref());
    let mut diffs: Vec<&Diff> = vec![why];
    for (d, v) in &f.others {
        if claim(v.as_ref()) != first || tells_other(v) {
            return None;
        }
        diffs.push(d.as_ref()?);
    }
    if diffs.iter().any(|d| far(d) != far(why)) {
        return None;
    }
    if diffs.iter().any(|d| !d.note.is_empty()) {
        return None;
    }
    let (mut own, mut other, mut sides) = (BTreeSet::new(), BTreeSet::new(), Vec::new());
    let mut entries: BTreeMap<Lines, String> = BTreeMap::new();
    for (place, d) in f.places.iter().skip(1).zip(&diffs) {
        let n = d.apart();
        for line in &n.only_a {
            own.insert(*line);
            entries.entry(*line).or_insert_with(|| format!("{} of the first alone", lines(*line)));
        }
        for (a, b) in &n.changed {
            own.insert(*a);
            entries.entry(*a).or_insert_with(|| format!("{} / {}", lines(*a), lines(*b)));
        }
        other.extend(n.only_b.iter().map(|line| (*line, if place.name.is_empty() { place.path.as_str() } else { place.name.as_str() })));
        own.extend(d.swap_lines());
        for s in d.swaps.iter().filter(|s| s.what != Some(What::Local)) {
            let side = (shown_side(&s.a), shown_side(&s.b));
            if !sides.contains(&side) {
                sides.push(side);
            }
        }
    }
    let shown = shown_pieces(sides);
    let total = own.len() + other.len();
    // The first pair says it all.
    if total <= counted(why) && shown.len() <= values(why).len() {
        return None;
    }
    let mut out = ran(kept(&f.verdict, runs));
    if !shown.is_empty() {
        let more = shown.len().saturating_sub(3);
        let mut text = shown.into_iter().take(3).collect::<Vec<_>>().join(", ");
        if more > 0 {
            text += &format!(" and {more} more");
        }
        out.push(format!("they differ by {text}"));
    }
    let mut said: Vec<String> = entries.into_values().collect();
    said.extend(other.iter().map(|(line, name)| format!("{} of {name} alone", lines(*line))));
    let more = said.len().saturating_sub(3);
    said.truncate(3);
    if more > 0 {
        said.push(format!("and {more} more"));
    }
    let at = if said.is_empty() { String::new() } else { format!(" ({})", said.join(", ")) };
    if total > 0 {
        out.push(format!("{total} statement{}{at}", if total == 1 { " differs" } else { "s differ" }));
    }
    Some(out.join("; "))
}

/// The marks of the places told, each file read once.
pub struct Marks {
    root: std::path::PathBuf,
    texts: HashMap<String, Option<Rc<Text>>>,
}

impl Marks {
    pub fn new(root: &Path) -> Self {
        Self { root: root.to_owned(), texts: HashMap::new() }
    }

    /// The marks that change what a call does, on the function at `path:line`.
    pub fn at(&mut self, path: &str, line: u32, name: &str) -> Vec<sci_fix::Mark> {
        if name.is_empty() {
            return Vec::new();
        }
        let text = self.texts.entry(path.to_owned()).or_insert_with(|| Text::open(&self.root, path).map(Rc::new));
        let Some(text) = text.as_ref() else { return Vec::new() };
        let tree = &text.tree;
        let last = name.rsplit(['.', ':']).next().unwrap_or("");
        let named = |f: sci_uast::NodeId| tree.name(f).rsplit(['.', ':']).next().unwrap_or("") == last;
        let node = text.at_line(line).filter(|f| named(*f)).or_else(|| {
            let within = |f: sci_uast::NodeId| {
                let n = tree.node(f);
                let from = text.source[..n.start as usize].bytes().filter(|b| *b == b'\n').count() as u32 + 1;
                let to = text.source[..n.end.saturating_sub(1) as usize].bytes().filter(|b| *b == b'\n').count() as u32 + 1;
                (from..=to).contains(&line)
            };
            tree.functions().filter(|f| named(*f) && within(*f)).min_by_key(|f| tree.node(*f).end - tree.node(*f).start)
        });
        node.map_or_else(Vec::new, |f| sci_fix::marks(text, f))
    }
}

/// What marks set two places apart: one runs under a mark the other has not, or they
/// run under the same one differently.
pub fn runs_under(first: &[sci_fix::Mark], other: &[sci_fix::Mark]) -> Option<String> {
    if first.iter().map(|m| &m.text).eq(other.iter().map(|m| &m.text)) {
        return None;
    }
    fn names(list: &[sci_fix::Mark]) -> Vec<&str> {
        list.iter().map(|m| m.name.as_str()).collect()
    }
    if names(first) == names(other) {
        let i = (0..first.len()).find(|&i| first[i].text != other[i].text)?;
        return Some(format!("they do not run under the same `{}`", first[i].display));
    }
    let count = |list: &[sci_fix::Mark], name: &str| list.iter().filter(|m| m.name == name).count();
    let mark = first.iter().chain(other).find(|m| count(first, &m.name) != count(other, &m.name))?;
    Some(format!("one runs under `{}`", mark.display))
}

/// What is known of a family, first what is true of some of its places only. `runs`: also
/// with one call they answer otherwise.
pub fn family(f: &Family, runs: bool) -> String {
    let said = |d: &Diff, v: &Option<Verdict>| evidence(d, v.as_ref().filter(|v| runs || !matches!(v, Verdict::Different { .. }))) + &at(d);
    let Some(why) = &f.why else { return String::new() };
    let name = |p: &Place| if p.name.is_empty() { format!("{}:{}", p.path, p.lines.0) } else { format!("{} ({}:{})", p.name, p.path, p.lines.0) };
    if f.places.len() > 2 {
        if let Some(line) = combined(f, why, runs) {
            return line;
        }
    }
    // A claim of the first pair is told of the group only when every pair
    // compared with the first says the same: else that place is apart here,
    // even when its diff is the same as theirs.
    let first = claim(f.verdict.as_ref());
    let mut odd: Vec<((u8, usize), String)> = f.places.iter().skip(2).zip(&f.others).filter_map(|(p, (d, v))| {
        let theirs = claim(v.as_ref());
        let apart_claim = (first.is_some() || theirs.is_some()) && first != theirs;
        let d = d.as_ref().filter(|d| far(d) != far(why) || counted(d) > counted(why) || apart_lines(d) != apart_lines(why) || values(d) != values(why) || apart_claim)?;
        Some(((far(d), counted(d)), format!("{} and the first: {}", name(p), said(d, v))))
    }).collect();
    if odd.is_empty() {
        return said(why, &f.verdict);
    }
    // The farthest first.
    odd.sort_by_key(|(far, _)| std::cmp::Reverse(*far));
    let more = odd.len().saturating_sub(ODD);
    let mut out: Vec<String> = odd.into_iter().take(ODD).map(|(_, s)| s).collect();
    if more > 0 {
        out.push(format!("{more} more are not like the first two either"));
    }
    out.push(format!("the first two: {}", said(why, &f.verdict)));
    out.join(". ")
}

/// Why `from` cannot call a function of `path` as it stands: its own language keeps it for its file, its class or
/// its package. `source`: the function, `file`: all of its file.
pub fn kept(from: &str, path: &str, name: &str, source: &str, file: &str) -> Option<&'static str> {
    if from == path {
        return None;
    }
    let ending = path.rsplit_once('.').map_or("", |p| p.1);
    let folder = |p: &'_ str| p.rsplit_once('/').map_or(String::new(), |(d, _)| d.to_owned());
    let comment = |l: &&str| ["//", "/*", "*", "#", "@", "["].iter().any(|m| l.starts_with(m));
    let head: Vec<&str> = source.lines().map(str::trim).filter(|l| !l.is_empty() && !comment(l)).take(3).collect();
    let head = head.join(" ");
    let head = head.split(['{', '(']).next().unwrap_or("");
    let has = |word: &str| head.split(|c: char| !c.is_alphanumeric()).any(|w| w == word);
    let (method, own) = name.rsplit_once(['.', ':']).map_or((false, name), |(_, n)| (true, n));
    if sci_langs::page::inside(path, file, own) {
        return Some(if [".vue", ".svelte", ".astro"].iter().any(|e| path.ends_with(e)) { "inside its component" } else { "inside its page" });
    }
    match ending {
        "c" | "cc" | "cpp" | "cxx" | "m" | "mm" | "ixx" | "cppm" | "ccm" | "cxxm" | "mxx" | "c++m" if has("static") => Some("static"),
        "rs" if !method && has("fn") && !has("pub") && !folder(from).starts_with(path.trim_end_matches(".rs")) => Some("private"),
        "go" if !from.is_empty() && folder(from) != folder(path) && own.starts_with(char::is_lowercase) => Some("not exported"),
        "java" | "cs" | "kt" | "swift" | "php" if has("private") || has("fileprivate") => Some("private"),
        "ts" | "tsx" | "js" | "jsx" | "mjs" if !method && !has("export") && (has("function") || has("const")) => {
            let listed = ["export {", "export default", "export =", "module.exports", "exports."].iter().any(|m| file.contains(m));
            (!listed).then_some("not exported")
        }
        _ => None,
    }
}

/// Why a file cannot call a function as it stands, beyond one word: keep the
/// new one instead, or the two are in modules that do not see each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Away {
    /// One word, as [`kept`] says it.
    Word(&'static str),
    /// The old one's module depends on the new one's: keep the new one and
    /// call it from the old. `named`: it must first be made `public`.
    KeepNew { named: bool },
    /// Neither module depends on the other.
    Apart,
}

/// Why a file in another Swift package target cannot call a function there.
/// `None` when it can, and when that is not known: no Package.swift over
/// either file, a target not in it, or two packages.
/// `from_head` and `head` are the first lines of the two functions.
pub fn swift_away(root: &Path, from: &str, from_head: &str, path: &str, head: &str) -> Option<Away> {
    if !path.ends_with(".swift") || !from.ends_with(".swift") {
        return None;
    }
    let (old_pkg, targets) = package_of(root, path)?;
    let (new_pkg, _) = package_of(root, from)?;
    if old_pkg != new_pkg {
        return None;
    }
    let old = target_of(&old_pkg, &targets, path)?;
    let new = target_of(&new_pkg, &targets, from)?;
    if old == new {
        return None;
    }
    let visible = |text: &str| head_words(text).iter().any(|w| matches!(w.as_str(), "public" | "open" | "package"));
    let private = |text: &str| head_words(text).iter().any(|w| matches!(w.as_str(), "private" | "fileprivate"));
    let sees_old = sees(&targets, &new, &old);
    let sees_new = sees(&targets, &old, &new);
    if sees_old && visible(head) && !private(head) {
        return None;
    }
    if private(head) && !sees_new {
        return None;
    }
    if sees_new && !sees_old {
        return Some(Away::KeepNew { named: !visible(from_head) });
    }
    if !sees_old && !sees_new {
        return Some(Away::Apart);
    }
    Some(Away::Word("internal"))
}

/// The words of a function's head: its first lines that are not comments,
/// up to its parameters or its body.
fn head_words(text: &str) -> Vec<String> {
    let comment = |l: &str| ["//", "/*", "*", "#", "@", "["].iter().any(|m| l.starts_with(m));
    let head: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !comment(l)).take(3).collect();
    let head = head.join(" ");
    let head = head.split(['{', '(']).next().unwrap_or("");
    head.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_owned).collect()
}

struct SwiftTarget {
    name: String,
    deps: Vec<String>,
    dirs: Vec<String>,
}

/// The package over `path`: its folder and its targets, read as text.
fn package_of(root: &Path, path: &str) -> Option<(String, Vec<SwiftTarget>)> {
    let mut dir = path.rsplit_once('/').map_or("", |(d, _)| d).to_owned();
    loop {
        let manifest = if dir.is_empty() { "Package.swift".to_owned() } else { format!("{dir}/Package.swift") };
        if let Ok(text) = std::fs::read_to_string(root.join(&manifest)) {
            return Some((dir, swift_targets(&text)));
        }
        if dir.is_empty() {
            return None;
        }
        dir = dir.rsplit_once('/').map_or("", |(d, _)| d).to_owned();
    }
}

/// The targets a Package.swift declares, with the targets each one depends on.
fn swift_targets(manifest: &str) -> Vec<SwiftTarget> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < manifest.len() {
        let Some(dot) = manifest[i..].find('.').map(|j| j + i) else { break };
        let mut j = dot + 1;
        while j < manifest.len() && manifest.as_bytes()[j].is_ascii_alphanumeric() || manifest.as_bytes().get(j) == Some(&b'_') {
            j += 1;
        }
        let word = &manifest[dot + 1..j];
        if !matches!(word, "target" | "executableTarget" | "testTarget" | "macro") {
            i = j.max(dot + 1);
            continue;
        }
        let mut k = j;
        while k < manifest.len() && manifest.as_bytes()[k].is_ascii_whitespace() {
            k += 1;
        }
        if manifest.as_bytes().get(k) != Some(&b'(') {
            i = j;
            continue;
        }
        let Some(close) = matching(manifest, k, b'(', b')') else { break };
        let clause = &manifest[k + 1..close];
        if let Some(name) = top_string(clause, "name") {
            let deps = top_list(clause, "dependencies").map_or_else(Vec::new, |list| dep_names(&list));
            let mut dirs = Vec::new();
            if let Some(p) = top_string(clause, "path") {
                dirs.push(p.trim_start_matches('/').to_owned());
            }
            dirs.push(if word == "testTarget" { format!("Tests/{name}") } else { format!("Sources/{name}") });
            for root in ["Sources", "Source", "Tests", "Pods", "Plugins", "Benchmarks", "Examples"] {
                dirs.push(format!("{root}/{name}"));
            }
            out.push(SwiftTarget { name, deps, dirs });
        }
        i = close + 1;
    }
    out
}

/// The target whose folder holds `path`, in the package at `pkg`.
fn target_of(pkg: &str, targets: &[SwiftTarget], path: &str) -> Option<String> {
    let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
    for t in targets {
        for d in &t.dirs {
            let full = if pkg.is_empty() { d.clone() } else { format!("{pkg}/{d}") };
            if dir == full || dir.starts_with(&format!("{full}/")) {
                return Some(t.name.clone());
            }
        }
    }
    None
}

/// Whether target `from` depends on target `to`, directly or through others.
fn sees(targets: &[SwiftTarget], from: &str, to: &str) -> bool {
    let mut seen = vec![from.to_owned()];
    let mut stack = vec![from.to_owned()];
    while let Some(at) = stack.pop() {
        if at == to {
            return true;
        }
        if let Some(t) = targets.iter().find(|t| t.name == at) {
            for dep in &t.deps {
                if !seen.contains(dep) {
                    seen.push(dep.clone());
                    stack.push(dep.clone());
                }
            }
        }
    }
    false
}

/// The index just past the bracket that matches the one at `open`.
fn matching(text: &str, open: usize, op: u8, cl: u8) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0u32;
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i = string_end(text, i);
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                i = text[i..].find('\n').map_or(bytes.len(), |j| i + j + 1);
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i = text[i + 2..].find("*/").map_or(bytes.len(), |j| i + 2 + j + 2);
                continue;
            }
            b if b == op => depth += 1,
            b if b == cl => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// The index just past the string that starts at `open`.
fn string_end(text: &str, open: usize) -> usize {
    let bytes = text.as_bytes();
    let mut i = open + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'"' => return i + 1,
            _ => {}
        }
        i += 1;
    }
    bytes.len()
}

/// The string of a `key: "value"` at the top of a clause, if there is one.
fn top_string(clause: &str, key: &str) -> Option<String> {
    let bytes = clause.as_bytes();
    let mut depth = 0i32;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i = string_end(clause, i);
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                i = clause[i..].find('\n').map_or(bytes.len(), |j| i + j + 1);
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i = clause[i + 2..].find("*/").map_or(bytes.len(), |j| i + 2 + j + 2);
                continue;
            }
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b if b.is_ascii_alphabetic() || b == b'_' => {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                if depth == 0 && &clause[start..i] == key {
                    let mut j = i;
                    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if bytes.get(j) == Some(&b':') {
                        j += 1;
                        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                            j += 1;
                        }
                        if bytes.get(j) == Some(&b'"') {
                            let end = string_end(clause, j);
                            return Some(unescape(&clause[j + 1..end.saturating_sub(1)]));
                        }
                    }
                }
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// The inside of a `key: [...]` at the top of a clause, if there is one.
fn top_list(clause: &str, key: &str) -> Option<String> {
    let bytes = clause.as_bytes();
    let mut depth = 0i32;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i = string_end(clause, i);
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                i = clause[i..].find('\n').map_or(bytes.len(), |j| i + j + 1);
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i = clause[i + 2..].find("*/").map_or(bytes.len(), |j| i + 2 + j + 2);
                continue;
            }
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b if b.is_ascii_alphabetic() || b == b'_' => {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                if depth == 0 && &clause[start..i] == key {
                    let mut j = i;
                    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if bytes.get(j) == Some(&b':') {
                        j += 1;
                        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                            j += 1;
                        }
                        if bytes.get(j) == Some(&b'[') {
                            let close = matching(clause, j, b'[', b']')?;
                            return Some(clause[j + 1..close].to_owned());
                        }
                    }
                }
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// The names a dependencies list depends on: plain strings and the `name:`
/// of `.target` and `.byName` in it.
fn dep_names(list: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = list.as_bytes();
    let mut depth = 0i32;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                let end = string_end(list, i);
                if depth == 0 {
                    out.push(unescape(&list[i + 1..end.saturating_sub(1)]));
                }
                i = end;
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                i = list[i..].find('\n').map_or(bytes.len(), |j| i + j + 1);
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i = list[i + 2..].find("*/").map_or(bytes.len(), |j| i + 2 + j + 2);
                continue;
            }
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b'.' => {
                let mut j = i + 1;
                while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                    j += 1;
                }
                if matches!(&list[i + 1..j], "target" | "byName") {
                    let mut k = j;
                    while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                        k += 1;
                    }
                    if bytes.get(k) == Some(&b'(') {
                        if let Some(close) = matching(list, k, b'(', b')') {
                            if let Some(name) = top_string(&list[k + 1..close], "name") {
                                out.push(name);
                            }
                            i = close + 1;
                            continue;
                        }
                    }
                }
                i = j;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    out
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some(n @ ('"' | '\\')) => out.push(n),
                Some(n) => {
                    out.push('\\');
                    out.push(n);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Values the interpreter made up tell a reader nothing.
fn opaque(value: &str) -> bool {
    let made_up = |rest: &str| rest.bytes().take_while(u8::is_ascii_hexdigit).count() >= 12;
    value.contains('⟨') || value.split('@').skip(1).any(made_up)
}

fn list(items: impl ExactSizeIterator<Item = String>) -> String {
    let more = items.len().saturating_sub(SHOWN);
    let mut out = items.take(SHOWN).collect::<Vec<_>>().join(", ");
    if more > 0 {
        out.push_str(&format!(" and {more} more"));
    }
    out
}

/// Whether `text` is one word, fit to stand in backticks.
fn word(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | '-'))
}

/// One side of a difference: nothing, when there is none.
fn shown_side(text: &str) -> String {
    let text = short(text);
    if text.is_empty() { "nothing".into() } else { text }
}

/// Whether a side is only a comma or a semicolon.
fn punct(text: &str) -> bool {
    matches!(text, "," | ";")
}

/// Pieces of a difference: a side that is only `,` or `;` is left out when
/// another piece says more.
fn shown_pieces(sides: Vec<(String, String)>) -> Vec<String> {
    // Nor two sides that read the same once shown.
    let says = |(a, b): &(String, String)| !punct(a) && !punct(b) && a != b;
    let more = sides.iter().any(says);
    sides
        .into_iter()
        .filter(|side| !more || says(side))
        .map(|(a, b)| format!("{a} / {b}"))
        .collect()
}

fn short(text: &str) -> String {
    // The text itself, shortened. A marker of sci is no value of the source.
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = text.replace("\"goes on after these lines\"", "goes on");
    sci_uast::cut(&text, 60)
}

/// The text without the quotes it was written with.
fn unquoted(text: &str) -> &str {
    text.trim().trim_matches(|c: char| matches!(c, '\'' | '"' | '`'))
}

/// The shape of a query text: names of tables and columns are one mark.
fn query_shape(text: &str) -> String {
    let text = unquoted(text).trim();
    if !text.is_empty() && text.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.') {
        return "?".into();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut out, mut i) = (String::new(), 0);
    while i < chars.len() {
        if chars[i].is_alphanumeric() || chars[i] == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let prev = chars[..start].iter().rev().find(|c| !c.is_whitespace()).copied();
            let next = chars[i..].iter().find(|c| !c.is_whitespace()).copied();
            if (prev == Some('.') || next == Some('.')) && next != Some('(') {
                out.push('?');
            } else {
                out.extend(&chars[start..i]);
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether a text is a query: it opens with a word that opens a statement
/// and holds the word that goes with it, or it is GraphQL or Cypher.
fn sql_like(text: &str) -> bool {
    let mut text = text.trim_start();
    loop {
        if let Some(rest) = text.strip_prefix("--") {
            match rest.find('\n') {
                Some(i) => text = rest[i + 1..].trim_start(),
                None => return false,
            }
        } else if let Some(rest) = text.strip_prefix("/*") {
            match rest.find("*/") {
                Some(i) => text = rest[i + 2..].trim_start(),
                None => return false,
            }
        } else {
            break;
        }
    }
    let words: Vec<String> = text.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).map(|w| w.to_uppercase()).collect();
    let Some(first) = words.first() else { return false };
    let has = |w: &str| words.iter().any(|x| x == w);
    match first.as_str() {
        "SELECT" => has("FROM"),
        "INSERT" | "REPLACE" | "MERGE" => has("INTO"),
        "UPDATE" => has("SET"),
        "DELETE" => has("FROM"),
        "WITH" => has("AS"),
        "CREATE" => has("TABLE"),
        "MATCH" => has("RETURN"),
        "QUERY" | "MUTATION" | "FRAGMENT" | "SUBSCRIPTION" => text.contains('{'),
        _ => false,
    }
}

/// Whether a text holds a quoted text with a space in it, as a message does.
fn quoted_prose(text: &str) -> bool {
    let mut chars = text.char_indices();
    while let Some((i, c)) = chars.next() {
        if matches!(c, '\'' | '"') {
            if let Some(j) = text[i + 1..].find(c) {
                return text[i + 1..i + 1 + j].contains(char::is_whitespace);
            }
        }
    }
    false
}

/// Whether a text has the signs of a pattern: a backslash, a group, brackets.
fn regex_like(text: &str) -> bool {
    let text = unquoted(text);
    text.contains('\\') || text.contains("(?") || text.contains('[') && text.contains(']')
}

/// Whether a text is written as a regular expression: slips around it, a
/// class with a range, or a sign of the short classes.
fn regex_strict(text: &str) -> bool {
    if text.starts_with('/') && text[1..].contains('/') {
        return true;
    }
    let class = text.match_indices('[').any(|(i, _)| text[i + 1..].split(']').next().is_some_and(|inner| inner.contains('-') || inner.contains('^') || inner.starts_with(':')));
    text.contains("(?") || ["\\d", "\\D", "\\w", "\\W", "\\s", "\\S", "\\b", "\\B"].iter().any(|e| text.contains(e)) || class
}

/// Entries of a list written whole, `x = [...]` included.
fn list_len(text: &str) -> Option<u32> {
    let text = text.trim();
    let text = match text.find(" = [") {
        Some(i) => &text[i + 3..],
        None => text,
    };
    if !text.starts_with('[') || !text.ends_with(']') {
        return None;
    }
    let (mut depth, mut commas) = (0i32, 0u32);
    for (n, c) in text.char_indices() {
        match c {
            '[' | '{' | '(' => depth += 1,
            ']' | '}' | ')' => {
                depth -= 1;
                if depth < 0 || depth == 0 && n + 1 < text.len() {
                    return None;
                }
            }
            ',' if depth == 1 => commas += 1,
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    let inner = text[1..text.len() - 1].trim();
    Some(if inner.is_empty() { 0 } else { commas + 1 })
}

/// What two values that differ by more than their names are, in the source.
enum Beyond {
    Query,
    Regex,
    List(u32, u32),
    Constant,
    Text,
}

/// Two values of a query, a list or a constant that differ by more than the
/// names of tables or columns: the kind of text they are.
fn beyond(p: &Parameter) -> Option<Beyond> {
    let (left, right) = (unquoted(&p.left), unquoted(&p.right));
    if left == right || query_shape(left) == query_shape(right) {
        return None;
    }
    match p.kind {
        ParamKind::List(a, b) => return Some(Beyond::List(a, b)),
        ParamKind::Regex => return Some(Beyond::Regex),
        ParamKind::Other => {}
    }
    if let (Some(a), Some(b)) = (list_len(&p.left), list_len(&p.right)) {
        return Some(Beyond::List(a, b));
    }
    if sql_like(left) && sql_like(right) {
        Some(Beyond::Query)
    } else if regex_strict(left) && regex_strict(right) {
        Some(Beyond::Regex)
    } else if regex_like(left) && regex_like(right) {
        Some(Beyond::Constant)
    } else if quoted_prose(&p.left) && quoted_prose(&p.right) {
        Some(Beyond::Text)
    } else {
        None
    }
}

/// One side of a difference, as a reader reads it: a run that goes on past
/// its lines says so, instead of returning a marker of sci.
fn side(text: &str) -> String {
    let text = short(text);
    if text == "returns goes on" {
        return "goes on".into();
    }
    if let Some(rest) = text.strip_prefix("returns (goes on") {
        let rest = rest.strip_prefix(',').unwrap_or(rest);
        let rest = rest.strip_suffix(')').unwrap_or(rest).trim_end_matches(',');
        return if rest.is_empty() { "goes on".into() } else { format!("goes on with {rest}") };
    }
    text
}

/// Whether one result is a text and the other the list of its letters: the
/// reader cannot tell which of the two was read as a text, so nothing is
/// said of the results.
pub(crate) fn letters(left: &str, right: &str) -> bool {
    fn value(text: &str) -> &str {
        text.strip_prefix("returns ").unwrap_or(text)
    }
    let texts = |one: &str, other: &str| {
        let (Some(text), Some(parts)) = (quoted(one), listed(other)) else { return false };
        parts.iter().all(|p| p.chars().count() == 1) && parts.concat() == text
    };
    texts(value(left), value(right)) || texts(value(right), value(left))
}

/// One quoted text, read back: the escapes are those a value is shown with.
fn quoted(text: &str) -> Option<String> {
    let (value, rest) = read_quoted(text.trim())?;
    rest.trim().is_empty().then_some(value)
}

fn read_quoted(text: &str) -> Option<(String, &str)> {
    let mut chars = text.chars();
    let quote = chars.next()?;
    if !matches!(quote, '"' | '\'') {
        return None;
    }
    let mut out = String::new();
    let mut rest = chars.as_str();
    loop {
        let c = rest.chars().next()?;
        rest = &rest[c.len_utf8()..];
        match c {
            c if c == quote => return Some((out, rest)),
            '\\' => {
                let e = rest.chars().next()?;
                rest = &rest[e.len_utf8()..];
                match e {
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    '0' => out.push('\0'),
                    '\\' => out.push('\\'),
                    '"' => out.push('"'),
                    '\'' => out.push('\''),
                    'x' => {
                        let hex: String = rest.chars().take(2).collect();
                        if hex.len() != 2 {
                            return None;
                        }
                        out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                        rest = &rest[hex.len()..];
                    }
                    'u' if rest.starts_with('{') => {
                        let close = rest.find('}')?;
                        out.push(char::from_u32(u32::from_str_radix(&rest[1..close], 16).ok()?)?);
                        rest = &rest[close + 1..];
                    }
                    other => out.push(other),
                }
            }
            c => out.push(c),
        }
    }
}

/// A list of quoted texts, as values are shown: `["a", "b"]`.
fn listed(text: &str) -> Option<Vec<String>> {
    let text = text.trim().strip_prefix('[')?.strip_suffix(']')?;
    let mut parts = Vec::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        let (value, tail) = read_quoted(rest)?;
        parts.push(value);
        rest = tail.trim().strip_prefix(',').unwrap_or(tail).trim();
    }
    Some(parts)
}

/// Two names that say the same thing: `hexToRgb` and `hex2rgb`. A fact, not a chance: in such
/// pairs one may do the job of the other, or call it, or only sound like it. One word alone says
/// too little, and so does the same method of two classes.
pub fn namesakes(name: &str, other: &str) -> bool {
    let split = |n: &str| n.rsplit_once(['.', ':']).map_or((String::new(), n.to_owned()), |(c, n)| (c.to_owned(), n.to_owned()));
    let said = |n: &str| {
        let mut out: Vec<String> = Vec::new();
        sci_find::terms::words(n, |w| {
            out.push(match w {
                "2" => "to".into(),
                "4" => "for".into(),
                w => sci_find::terms::stem(w).to_owned(),
            })
        });
        out
    };
    let ((class, own), (other_class, twin)) = (split(name), split(other));
    let words = said(&own);
    let siblings = !class.is_empty() && !other_class.is_empty() && class != other_class;
    !siblings && words.len() > 1 && words == said(&twin)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_same_code_is_only_said_of_the_same_code() {
        let said = |a: &str, b: &str| {
            let read = |code: &str| sci_engine::pair::Text::read("a.ts", code.into()).unwrap();
            let (a, b) = (read(a), read(b));
            let (a, b) = (a.longest().unwrap(), b.longest().unwrap());
            let index = sci_find::Index::new([&a.terms, &b.terms], Default::default());
            super::evidence(&sci_engine::pair::compare(&a, &b, &index).diff, None)
        };
        let one = "function a(x: number) { const y = x + 1; return y * 2; }";
        assert!(said(one, "function a(z: number) { const w = z + 1; return w * 2; }").contains("same code"));
        assert!(!said(one, "function a(x: number, k: number) { const y = x + k; return y * 2; }").contains("same code"));
        assert!(!said("const a = (x) => x.open;", "const a = (x) => load(x, () => x.name.length);").contains("same code"));
    }

    #[test]
    fn statements_are_counted_once_and_values_are_told_beside_them() {
        let d = |only_b: &[(u32, u32)], swaps: &[(&str, &str)]| super::Diff {
            only_b: only_b.to_vec(),
            swaps: swaps.iter().map(|(a, b)| sci_dup::diff::Swap { what: Some(super::What::Literal), a: (*a).into(), b: (*b).into(), times: 1, lines: Vec::new() }).collect(),
            ..Default::default()
        };
        let said = |d: &super::Diff| super::evidence(d, None) + &super::at(d);
        assert_eq!(said(&d(&[(5, 6), (6, 6), (9, 9)], &[])), "2 statements differ (lines 5-6 of the other alone, line 9 of the other alone)");
        assert_eq!(said(&d(&[(7, 7), (7, 7)], &[])), "2 statements differ (line 7 of the other alone)");
        assert_eq!(said(&d(&[(7, 7)], &[("item", "index")])), "they differ by item / index; 1 statement differs (line 7 of the other alone)");
    }

    #[test]
    fn a_value_that_differs_alone_counts_as_a_statement() {
        let d = super::Diff {
            changed: vec![((4, 4), (13, 13))],
            swaps: vec![sci_dup::diff::Swap { what: Some(super::What::Literal), a: "627".into(), b: "912".into(), times: 1, lines: vec![(10, 10)] }],
            ..Default::default()
        };
        assert_eq!(super::evidence(&d, None) + &super::at(&d), "they differ by 627 / 912; 2 statements differ (line 4 / line 13)");
    }

    #[test]
    fn pieces_of_a_statement_that_differs_are_all_counted() {
        let swap = |a: &str, b: &str| sci_dup::diff::Swap { what: Some(super::What::Literal), a: a.into(), b: b.into(), times: 1, lines: vec![(5, 5)] };
        let d = super::Diff {
            changed: vec![((5, 11), (18, 24))],
            swaps: vec![swap("\"story\"", "\"event\"")],
            inner: (0..9).map(|i| swap(&format!("v{i}"), &format!("w{i}"))).collect(),
            extra: vec![sci_dup::diff::Extra { line: 12, text: "|| pageable == null".into(), first: true, tokens: 4 }],
            ..Default::default()
        };
        let said = super::evidence(&d, None) + &super::at(&d);
        // The condition only the first tests, first; then three pieces and the rest.
        assert!(said.starts_with("line 12 also tests `pageable == null`; they differ by \"story\" / \"event\", v0 / w0, v1 / w1 and 11 more in these statements"), "{said}");
        // One piece in a statement that differs: said plainly, no more to come.
        let d = super::Diff { changed: vec![((5, 5), (9, 9))], inner: vec![swap("a", "b")], ..Default::default() };
        assert_eq!(super::evidence(&d, None) + &super::at(&d), "they differ by a / b; 1 statement differs (line 5 / line 9)");
    }

    #[test]
    fn an_empty_side_is_nothing_and_a_comma_alone_is_not_told() {
        let swap = |a: &str, b: &str| sci_dup::diff::Swap { what: Some(super::What::Literal), a: a.into(), b: b.into(), times: 1, lines: Vec::new() };
        let said = |d: &super::Diff| super::evidence(d, None) + &super::at(d);
        // An empty side is said "nothing", never an empty word.
        let d = super::Diff { swaps: vec![swap("", "close"), swap("open", "shut")], ..Default::default() };
        assert_eq!(said(&d), "same statements; they differ by nothing / close, open / shut");
        // A side that is only a comma is not told when another difference says more.
        let d = super::Diff { changed: vec![((5, 5), (9, 9))], swaps: vec![swap(",", "close"), swap("open", "shut")], ..Default::default() };
        assert_eq!(said(&d), "they differ by open / shut; 1 statement differs (line 5 / line 9)");
        let d = super::Diff {
            changed: vec![((5, 5), (9, 9))],
            swaps: vec![swap("open", "shut")],
            extra: vec![sci_dup::diff::Extra { line: 7, text: ",".into(), first: false, tokens: 1 }],
            ..Default::default()
        };
        assert_eq!(said(&d), "they differ by open / shut; 1 statement differs (line 5 / line 9)");
        // A comma alone is all there is: told.
        let d = super::Diff {
            changed: vec![((5, 5), (9, 9))],
            extra: vec![sci_dup::diff::Extra { line: 7, text: ",".into(), first: false, tokens: 1 }],
            ..Default::default()
        };
        assert_eq!(said(&d), "they differ by nothing / ,; 1 statement differs (line 5 / line 9)");
    }

    #[test]
    fn three_copies_count_what_each_has_apart_from_the_first() {
        use sci_engine::copies::{Family, Place};
        let place = |name: &str, line: u32| Place { path: "s.js".into(), name: name.into(), lines: (line, line + 8), unit: 0, steps: (0, 0) };
        let alone = || super::Diff { only_a: vec![(4, 4)], ..Default::default() };
        let third = super::Diff {
            changed: vec![((4, 4), (22, 22))],
            swaps: vec![sci_dup::diff::Swap { what: Some(super::What::Literal), a: "627".into(), b: "912".into(), times: 1, lines: vec![(10, 10)] }],
            ..Default::default()
        };
        let group = |why: super::Diff, other: super::Diff| Family {
            level: sci_dup::Level::Gapped,
            rank: sci_dup::Rank::Code,
            places: vec![place("fullScale", 3), place("bankFullScale", 12), place("bankScale", 21)],
            statements: 10,
            saved: 20,
            chance: 0.67,
            within: None,
            part: false,
            also: vec![],
            told: true,
            verdict: None,
            why: Some(why),
            others: vec![(Some(other), None)],
            differ: None,
        };
        assert_eq!(super::family(&group(alone(), third), true), "they differ by 627 / 912; 2 statements differ (line 4 of the first alone)");
        assert_eq!(super::family(&group(alone(), alone()), true), "1 statement differs (line 4 of the first alone)");
    }

    #[test]
    fn a_pair_where_most_statements_differ_is_not_alike() {
        use sci_engine::copies::{Family, Place};
        let place = |line: u32| Place { path: "s.cpp".into(), name: "SetConfig".into(), lines: (line, line + 2), unit: 0, steps: (0, 0) };
        let why = super::Diff { only_a: vec![(17, 17), (18, 18), (19, 19)], ..Default::default() };
        let family = |statements: u32| Family {
            level: sci_dup::Level::Block,
            rank: sci_dup::Rank::Code,
            places: vec![place(17), place(20)],
            statements,
            saved: 5,
            chance: 0.32,
            within: None,
            part: false,
            also: vec![],
            told: false,
            verdict: None,
            why: None,
            others: vec![],
            differ: Some((why.lone() as u32, why.counted() as u32)),
        };
        assert!(!super::alike(&family(2)));
        assert!(super::alike(&family(3)));
        assert!(super::alike(&family(10)));
    }

    #[test]
    fn what_a_file_keeps_for_itself_is_not_to_be_called_from_another() {
        let kept = |path: &str, source: &str| super::kept("x/other", path, "ask", source, source);
        for (path, source, word) in [
            ("a.c", "/* Asks. */\nstatic int ask(int n) {", "static"),
            ("a.rs", "#[inline]\nfn ask(n: u32) -> u32 {", "private"),
            ("a/b.go", "func ask(n int) int {", "not exported"),
            ("A.java", "private static int ask(int n) {", "private"),
            ("a.ts", "function ask(n: number) {", "not exported"),
        ] {
            assert_eq!(kept(path, source), Some(word), "{path}");
        }
        for (path, source) in [("a.c", "int ask(int n) {"), ("a.rs", "pub(crate) fn ask() {"), ("a.ts", "export const ask = (n) => {"), ("a.js", "function ask() {}\nmodule.exports = { ask };"), ("a.py", "def ask(n):"), ("A.java", "public int ask(int n) {")] {
            assert_eq!(kept(path, source), None, "{path}");
        }
    }

    #[test]
    fn a_swift_package_says_who_sees_whom() {
        let manifest = "// swift-tools-version: 5.9\nimport PackageDescription\nlet package = Package(\n    name: \"Demo\",\n    targets: [\n        .executableTarget(name: \"App\", dependencies: [.target(name: \"Core\"), \"Util\"]),\n        .target(name: \"Core\", dependencies: [.byName(name: \"Util\")]),\n        .testTarget(name: \"CoreTests\", dependencies: [\"Core\"]),\n        .macro(name: \"Macros\", dependencies: [.product(name: \"Ignored\")]),\n        .target(name: \"Else\", path: \"Elsewhere/Else\"),\n    ]\n)\n";
        let targets = super::swift_targets(manifest);
        let names: Vec<&str> = targets.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["App", "Core", "CoreTests", "Macros", "Else"]);
        let deps = |name: &str| targets.iter().find(|t| t.name == name).unwrap().deps.clone();
        assert_eq!(deps("App"), ["Core", "Util"]);
        assert_eq!(deps("Core"), ["Util"]);
        assert_eq!(deps("Macros"), Vec::<String>::new());
        assert!(super::sees(&targets, "App", "Util"));
        assert!(super::sees(&targets, "CoreTests", "Util"));
        assert!(!super::sees(&targets, "Core", "App"));
        assert_eq!(super::target_of("", &targets, "Sources/Core/Dup.swift"), Some("Core".into()));
        assert_eq!(super::target_of("", &targets, "Tests/CoreTests/T.swift"), Some("CoreTests".into()));
        assert_eq!(super::target_of("", &targets, "Elsewhere/Else/E.swift"), Some("Else".into()));
        assert_eq!(super::target_of("", &targets, "Sources/Other/O.swift"), None);
        // Not known: no Package.swift there.
        let dir = tempfile::tempdir().unwrap();
        assert!(super::swift_away(dir.path(), "Sources/Core/Dup.swift", "", "Sources/App/Client.swift", "static func extract").is_none());
    }

    #[test]
    fn two_equal_texts_are_no_difference() {
        let differs = |left: &str, right: &str| super::ran(Some(&sci_run::Verdict::Different { input: "n=1".into(), left: left.into(), right: right.into(), proved: true }));
        assert!(differs("returns 1", "returns 1").is_empty());
        assert_eq!(differs("returns 1", "returns 2"), ["not interchangeable: with n=1, one returns 1 and the other returns 2"]);
        // A run that goes on past its lines says so, and two of them are no difference.
        assert_eq!(differs("returns \"goes on after these lines\"", "returns 1"), ["not interchangeable: with n=1, one goes on and the other returns 1"]);
        assert!(differs("returns \"goes on after these lines\"", "returns (\"goes on after these lines\",)").is_empty());
        assert_eq!(differs("returns (\"goes on after these lines\",3,)", "returns 1"), ["not interchangeable: with n=1, one goes on with 3 and the other returns 1"]);
        // A text and the list of its letters: nothing is said of the results.
        assert!(differs("returns \"ab\"", "returns [\"a\", \"b\"]").is_empty());
        assert!(differs("returns [\"a\", \"b\"]", "returns \"ab\"").is_empty());
        assert!(differs("returns \"\"", "returns []").is_empty(), "empty text and empty list");
        assert!(!differs("returns \"ab\"", "returns [\"a\", \"c\"]").is_empty());
        assert!(!differs("returns \"ab\"", "returns [\"ab\"]").is_empty());
        assert_eq!(
            super::ran(Some(&sci_run::Verdict::Different { input: String::new(), left: "changes `rendered`".into(), right: "changes `rendered`".into(), proved: true })),
            ["both change `rendered`, not to the same value"]
        );
        assert_eq!(
            super::ran(Some(&sci_run::Verdict::Different { input: String::new(), left: "leaves 3 in out".into(), right: "leaves 4 in out".into(), proved: true })),
            ["not interchangeable: one leaves 3 in out and the other leaves 4 in out"]
        );
        // What was made up to see it is not something to tell.
        let guessed = sci_run::Verdict::Different { input: "no input".into(), left: "returns []".into(), right: "raises x".into(), proved: false };
        assert!(super::ran(Some(&guessed)).is_empty());
        // The example says the first differing situation, and nothing when
        // the verdict has no readable input.
        assert_eq!(super::example(Some(&sci_run::Verdict::Different { input: "n=1".into(), left: "returns 1".into(), right: "returns 2".into(), proved: true })), "not interchangeable: with n=1, one returns 1 and the other returns 2");
        assert_eq!(super::example(Some(&sci_run::Verdict::Different { input: String::new(), left: "leaves 3 in out".into(), right: "leaves 4 in out".into(), proved: true })), "");
        assert_eq!(super::example(Some(&guessed)), "");
    }

    #[test]
    fn a_claim_of_one_pair_is_told_of_that_pair_only() {
        use sci_engine::copies::{Family, Place};
        use sci_run::{Coverage, Parameter, Verdict};
        let place = |name: &str, line: u32| Place { path: "json_out.c".into(), name: name.into(), lines: (line, line + 7), unit: 0, steps: (0, 0) };
        let mergeable = || Verdict::Mergeable {
            parameters: vec![Parameter { left: "\"%lld\"".into(), right: "\"%d\"".into(), attribute: false, option: false, types: false, kind: sci_run::ParamKind::Other }],
            shared: 3,
            places: 1,
            worlds: 120,
            coverage: Coverage::default(),
            assuming: vec![],
        };
        let diff = |right: &str| super::Diff {
            swaps: vec![sci_dup::diff::Swap { what: Some(super::What::Literal), a: "\"%lld\"".into(), b: right.into(), times: 1, lines: Vec::new() }],
            ..super::Diff::default()
        };
        let group = |third: Verdict| Family {
            level: sci_dup::Level::Renamed,
            rank: sci_dup::Rank::Code,
            places: vec![place("json_ll_opt", 8), place("json_int_opt", 16), place("json_dbl_opt", 24)],
            statements: 4,
            saved: 8,
            chance: 0.5,
            within: None,
            part: false,
            also: vec![],
            told: true,
            verdict: Some(mergeable()),
            why: Some(diff("\"%d\"")),
            others: vec![(Some(diff("\"%.3f\"")), Some(third))],
            differ: None,
        };
        // The third prints a double: its pair with the first is different, so
        // the claim is told of the first two only, and of the third its own words.
        let apart = group(Verdict::Different { input: "val=1.5".into(), left: "prints 1".into(), right: "prints 1.500".into(), proved: true });
        let said = super::family(&apart, true);
        assert!(said.contains("json_dbl_opt (json_out.c:24) and the first: not interchangeable"), "{said}");
        assert!(said.contains("the first two: same results in 120 generated situations once \"%lld\" / \"%d\" is a parameter"), "{said}");
        assert_eq!(said.matches("same results in 120 generated situations").count(), 1, "{said}");
        // Every pair says the same: the claim is told of the group.
        let together = group(mergeable());
        let said = super::family(&together, true);
        assert!(said.starts_with("same results in 120 generated situations once \"%lld\" / \"%d\" is a parameter"), "{said}");
        assert!(!said.contains("the first two"), "{said}");
    }

    #[test]
    fn what_has_no_name_is_told_by_its_two_texts() {
        use sci_run::{Coverage, Parameter, Verdict};
        let once = |left: &str, right: &str| {
            super::ran(Some(&Verdict::Mergeable {
                parameters: vec![Parameter { left: left.into(), right: right.into(), attribute: false, option: false, types: false, kind: sci_run::ParamKind::Other }],
                shared: 1,
                places: 1,
                worlds: 120,
                coverage: Coverage::default(),
                assuming: vec![],
            }))
            .join(" ")
        };
        let said = once("if x then return 1", "if y then return 2");
        assert!(said.contains("if x then return 1 / if y then return 2"), "{said}");
        assert!(!said.contains("the value of"), "{said}");
        assert!(once("point(a)", "qpoint(a)").contains("point(a) / qpoint(a)"));
        // One word under both: its value, in backticks, as before.
        assert!(once("total", "total").contains("the value of `total`"));
    }

    #[test]
    fn signatures_are_said_instead_of_the_trial() {
        use sci_run::{Coverage, Verdict};
        let d = super::Diff { note: vec!["they return Int? and UInt64?".into(), "the second can throw".into()], ..Default::default() };
        let verdict = Verdict::Hollow { worlds: 0, coverage: Coverage::default() };
        assert_eq!(super::evidence(&d, Some(&verdict)), "same statements; they return Int? and UInt64?; the second can throw");
    }

    #[test]
    fn two_different_queries_are_not_made_a_parameter() {
        use sci_run::{Coverage, Parameter, Verdict};
        let tell = |parameters: Vec<Parameter>| {
            super::ran(Some(&Verdict::Mergeable { parameters, shared: 1, places: 1, worlds: 120, coverage: Coverage::default(), assuming: vec![] })).join("; ")
        };
        let pair = |left: &str, right: &str| Parameter { left: left.into(), right: right.into(), attribute: false, option: false, types: false, kind: sci_run::ParamKind::Other };
        let said = tell(vec![
            pair("'category'", "'pt'"),
            pair("'SELECT LOWER(category.slug) FROM category WHERE LOWER(category.slug) = LOWER(:slug)'", "'SELECT pt.slug FROM pt WHERE pt.slug = :slug'"),
            pair("'category.deletedAt IS NULL'", "'pt.deletedAt IS NULL'"),
        ]);
        assert!(said.contains("same code around two different queries: `SELECT LOWER(category.slug) FROM category WHERE…` / `SELECT pt.slug FROM pt WHERE pt.slug = :slug`"), "{said}");
        assert!(!said.contains("once 'SELECT"), "{said}");
        // A piece of a query is a text, and a statement without its second word is no query.
        let said = tell(vec![pair("'LOWER(category.slug) = LOWER(:slug)'", "'pt.slug = :slug'")]);
        assert!(said.contains("same code around two different texts:"), "{said}");
        let said = tell(vec![pair("'SELECT 1'", "'SELECT 2'")]);
        assert!(said.contains("same code around two different texts:") && !said.contains("queries"), "{said}");
        // A message that holds SQL words is a text.
        let said = tell(vec![pair("'This value must end with one of: {{ values }}.'", "'This value must start with one of: {{ values }}.'")]);
        assert!(said.contains("same code around two different texts:") && !said.contains("two different queries"), "{said}");
        // Differing only by the name of a table: still a parameter.
        let said = tell(vec![pair("'category.deletedAt IS NULL'", "'pt.deletedAt IS NULL'")]);
        assert!(said.contains("once 'category.deletedAt IS NULL' / 'pt.deletedAt IS NULL' is a parameter") && !said.contains("two different queries"), "{said}");
        // Two patterns that accept other texts, likewise.
        let said = tell(vec![pair("\"\\d+-\\d+\"", "\"\\d+-\\w+\"")]);
        assert!(said.contains("same code around two different regular expressions:"), "{said}");
    }

    #[test]
    fn two_different_lists_are_no_regular_expressions() {
        use sci_run::{Coverage, ParamKind, Parameter, Verdict};
        let tell = |parameters: Vec<Parameter>| {
            super::ran(Some(&Verdict::Mergeable { parameters, shared: 1, places: 1, worlds: 120, coverage: Coverage::default(), assuming: vec![] })).join("; ")
        };
        let pair = |left: &str, right: &str, kind: ParamKind| Parameter { left: left.into(), right: right.into(), attribute: false, option: false, types: false, kind };
        // Lists in the source, of different lengths: the lengths are said.
        let said = tell(vec![pair("h = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0]", "h = [0x6a09_e667, 0xbb67_ae85, 0x3c6e_f372, 0xa54f_f53a, 0x510e_527f, 0x9b05_688c, 0x1f83_d9ab, 0x5be0_cd19]", ParamKind::List(5, 8))]);
        assert!(said.contains("same code around two different lists of 5 and 8 entries:"), "{said}");
        assert!(!said.contains("regular expressions"), "{said}");
        // Lists of one length: no length said.
        let said = tell(vec![pair("[1, 2, 3]", "[4, 5, 6]", ParamKind::List(3, 3))]);
        assert!(said.contains("two different lists:") && !said.contains("entries"), "{said}");
        // A bracketed text that is neither a list nor a pattern in the source:
        // two different constants.
        let said = tell(vec![pair("\"[abc]\"", "\"[def]\"", ParamKind::Other)]);
        assert!(said.contains("two different constants:"), "{said}");
        // A pattern in the source stays a pattern.
        let said = tell(vec![pair("/[a-z]+/", "/[0-9]+/", ParamKind::Regex)]);
        assert!(said.contains("two different regular expressions:"), "{said}");
    }

    #[test]
    fn a_value_of_no_account_under_other_types_is_no_parameter() {
        use sci_run::{Coverage, Parameter, Verdict};
        let tell = |parameter: Parameter| {
            super::ran(Some(&Verdict::Mergeable { parameters: vec![parameter], shared: 1, places: 1, worlds: 120, coverage: Coverage::default(), assuming: vec![] })).join(" ")
        };
        let said = tell(Parameter { left: "int".into(), right: "[]string".into(), attribute: false, option: false, types: true, kind: sci_run::ParamKind::Other });
        assert_eq!(said, "their types differ, `int` / `[]string`");
        // Under one return type, `0` and `nil` remain a parameter.
        let said = tell(Parameter { left: "0".into(), right: "nil".into(), attribute: false, option: false, types: false, kind: sci_run::ParamKind::Other });
        assert!(said.contains("once 0 / nil is a parameter"), "{said}");
    }

    #[test]
    fn names_that_say_the_same() {
        assert!(super::namesakes("hexToRgb", "hex2rgb"));
        assert!(super::namesakes("parse_dates", "parseDate"));
        assert!(!super::namesakes("rgbToLab", "lab2rgb"));
        assert!(!super::namesakes("render", "render"));
        assert!(!super::namesakes("Card.render_title", "Chip.render_title"));
    }
}
