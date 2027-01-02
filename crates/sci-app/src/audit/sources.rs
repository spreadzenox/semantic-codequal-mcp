//! What sci looks for, each behind the same few functions. A better version of
//! one of them changes nothing here but its line in [`all`].
use super::twins::Twins;
use super::{Ground, Item, Kind, Place, Source};
use crate::explain;
use sci_dead::Finding;
use sci_dup::record::What;
use sci_dup::{Level, Rank};
use sci_engine::copies::Family;
use sci_engine::theirs::kit;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;
use std::path::Path;

/// From here on a thing is stated, on answers read by two readers (bench/v5/audit/FLOOR.md).
/// The others are said by `--all` only: a short list that is right is better
/// than ten lines.
const FLOOR: f32 = 0.8;
/// From here on a thing is told to an agent that sorts what it reads: see [`super::Asked::wide`].
const HALF: f32 = 0.5;
/// What readers found useful of the copies that are [`aside`]: 12 and 13 of 34.
const ASIDE_WORTH: f32 = 0.4;
/// Of those under [`STATEMENTS`]. One reader who sorted kept 35 of 94, and the next found 21 of these useful:
/// sorting does not make up for it (bench/v5/audit/FLOOR.md).
const SMALL_WORTH: f32 = 0.45;
/// Of those with four statements or more that differ: 16 of 19 and 14 of 30.
const DEAR: f32 = 0.6;
/// Of unused code under [`FREED`]: 15 and 1 of 19.
const SHORT_WORTH: f32 = 0.42;
/// Of what is rightly said to be unused, what is worth doing from [`FREED`] on: 0.75 where 0.91 were right.
const DONE: f32 = 0.82;
/// What the guard of a commit says of copies, measured as it is.
const GUARD: f32 = 0.5;

/// The sources in the list, with the least chance they speak from. The rules were
/// right too seldom (61 %) ever to pass that chance: they are in the list so
/// that the number held back is the same however it is asked. Slow code is not
/// in it, not even for who asks for all: readers would have changed one place
/// in seven.
/// `commit`: what one brings, which was only measured for copies.
/// `wide`: with those of which half are.
pub fn all(every: bool, commit: bool, wide: bool) -> Vec<(Box<dyn Source>, f32)> {
    let floor = if wide { HALF } else { FLOOR };
    let known: [(bool, f32, Box<dyn Source>); 3] = [
        (true, if commit { GUARD } else { floor }, Box::new(Copies::default())),
        (!commit, floor, Box::new(Unused)),
        (!commit, FLOOR, Box::new(Rules)),
    ];
    known.into_iter().filter(|(on, ..)| every || *on).map(|(_, least, source)| (source, least)).collect()
}

/// `path`, as a shell reads it.
fn quoted(path: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || "/._-@+".contains(c);
    if path.chars().all(plain) { path.to_owned() } else { format!("'{}'", path.replace('\'', "'\\''")) }
}

fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => format!("`{one}`"),
        [one, other] => format!("`{one}` and `{other}`"),
        [one, other, rest @ ..] => format!("`{one}`, `{other}` and {} more", rest.len()),
    }
}

/// Found by what it does, not by its text.
fn alike(level: Level) -> bool {
    matches!(level, Level::Job | Level::Class | Level::Module | Level::Block)
}

/// Folders of code that is kept as it was, stands alone on purpose, or goes to somebody else.
const ASIDE: [&str; 24] = [
    "versions", "alembic", "migrate", "migration", "migrations", "bench", "benches", "benchmark", "benchmarks", "spike", "spikes", "example", "examples", "sample",
    "samples", "demo", "demos", "playground", "fixtures", "samples~", "templates", "experiment", "experiments", "scripts",
];

/// A migration, an example, a measure: once written, nobody keeps it equal to another.
fn aside(path: &str) -> bool {
    let lower = path.to_lowercase();
    let (folders, file) = lower.rsplit_once('/').unwrap_or(("", &lower));
    let digits = file.chars().take_while(char::is_ascii_digit).count();
    let dated = digits >= 4 && file[digits..].starts_with(['-', '_']);
    dated || folders.split('/').any(|f| ASIDE.contains(&f) || ["-parity", "_parity", "_hal_driver"].iter().any(|end| f.ends_with(end))) || file.split(['.', '_', '-']).any(|w| matches!(w, "bench" | "benchmark" | "demo" | "example" | "spike"))
}

/// Lines from which a copy is worth a change to most readers, in each place: of 19
/// of 12 to 14 lines, 6 were to both readers.
const LONG: u32 = 15;
/// The chance of its family from which such a copy is stated.
const CLEAR: f32 = 0.65;

/// Part of the lines that two places of different files have in common, to be stated.
const EQUAL: f32 = 0.85;
/// Values and statements that may differ: see [`dear`].
const VALUES: usize = 1;
const APART: usize = 3;
/// Statements of one place from which a copy is worth a line of the list.
const STATEMENTS: u32 = 8;
/// Lines from which code that nothing uses is, alone or with the rest that is shorter: of 19 lines under
/// it, one reader found 15 worth doing and the other 1; from it on, 27 and 24 of 34.
const FREED: u32 = 16;
/// Said of what is unused in a language where that was wrong too often.
const DOUBTED: &str = "doubtful in this language";
/// Said of what is [`aside`].
const ASIDE_WORD: &str = "test, example or not theirs";
/// Said of what is worth less than a line of the list.
const SHORT: &str = "short";
/// Said of what [`APART`] stops.
const STATEMENTS_WORD: &str = "many statements differ";
/// Said of a value of no account differing under another declared return type.
const TYPES_WORD: &str = "their types differ";
/// Said of what has no better word.
const DOUBTFUL: &str = "doubtful";

/// How often a copy is worth merging, for the list, and the word for what is not
/// stated. The figures are what two readers said of its like (bench/v5/audit/FLOOR.md).
fn worth(f: &Family) -> (f32, &'static str) {
    let long = f.places.iter().all(|p| p.lines.1 - p.lines.0 + 1 >= LONG);
    let kept = f.places.iter().filter(|p| !aside(&p.path) && !sci_dup::is_test(&p.path)).count() > 1;
    match f.chance {
        c if !kept => (c.min(ASIDE_WORTH), ASIDE_WORD),
        c if f.statements < STATEMENTS => (c.min(SMALL_WORTH), SHORT),
        // The next reader found 18 useful of the 20 that the first had kept.
        c if !long => (c.min(HALF), "few lines"),
        c if c >= CLEAR => (FLOOR, ""),
        c => (c, DOUBTFUL),
    }
}

/// Why copies that are clear are still not stated, from their places alone. In two folders
/// the one function has no home yet: 12 of 29 such lines were useful, 94 of 162 of the
/// others. In two files of one, they are nearly the same text or not worth it: of 22 that
/// were not, 4 were useful. The first two places are compared, as when that was measured.
fn far(root: &Path, places: &[Place], twins: &Twins) -> Option<&'static str> {
    let paths: BTreeSet<String> = places.iter().map(|p| twins.one(&p.path)).collect();
    let folders: BTreeSet<&str> = paths.iter().map(|p| p.rsplit_once('/').map_or("", |p| p.0)).collect();
    if folders.len() > 1 {
        return Some("in two folders");
    }
    let text = |p: &Place| String::from_utf8_lossy(&std::fs::read(root.join(&p.path)).unwrap_or_default()).into_owned();
    let texts = [text(&places[0]), text(&places[1])];
    if kit(root, &places[0].path) {
        return Some(ASIDE_WORD);
    }
    let read = |(p, text): (&Place, &String)| {
        let (from, to) = (p.lines.0.max(1) as usize, p.lines.1 as usize);
        text.lines().take(to).skip(from - 1).map(|l| l.trim().to_owned()).filter(|l| !l.is_empty()).collect::<Vec<_>>()
    };
    let mut both = places.iter().zip(&texts).map(read);
    let (a, b) = (both.next()?, both.next()?);
    (paths.len() > 1 && equal(&a, &b) < EQUAL).then_some("too different")
}

/// Why one function in the place of these would cost more than most take: a value that
/// differs is a parameter, a statement an option or a call given to it. Up to one and up to
/// three, 68 of 99 lines were useful to one reader; of the others, 38 of 92.
fn dear(f: &Family) -> Option<&'static str> {
    f.why.iter().chain(f.others.iter().filter_map(|o| o.0.as_ref())).find_map(|d| {
        // From elsewhere than the function: a literal, a call, a field, a type.
        let values: BTreeSet<_> = d.swaps.iter().filter(|s| s.what != Some(What::Local)).map(|s| (&s.a, &s.b)).collect();
        if values.len() > VALUES {
            return Some("many values differ");
        }
        // A value of no account is no parameter when the signatures do not line
        // up, or a type itself is among what differs.
        let blank = |text: &str| {
            let text = text.trim();
            matches!(text, "false" | "nil" | "None" | "null" | "undefined" | "\"\"" | "''") || text.parse::<f64>().is_ok_and(|n| n == 0.0)
        };
        let typed = d.signature || d.swaps.iter().any(|s| s.what.is_none());
        let no_account = d.swaps.iter().filter(|s| s.what.is_some()).all(|s| blank(&s.a) && blank(&s.b));
        // A format whose values have other types is no parameter either:
        // one type cannot format rightly for both copies.
        let format = |text: &str| {
            let text = text.trim().trim_matches('"').trim_matches('\'');
            text.split('%').skip(1).any(|rest| {
                let rest = rest.trim_start_matches(|c: char| matches!(c, '-' | '+' | '#' | ' ' | '0'..='9' | '.' | '*' | 'h' | 'l' | 'L' | 'z' | 'j' | 't' | 'q'));
                rest.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            })
        };
        let formats = d.swaps.iter().any(|s| s.what == Some(What::Literal) && format(&s.a) && format(&s.b));
        if typed && (no_account || formats) && d.swaps.iter().any(|s| s.what.is_some()) {
            return Some(TYPES_WORD);
        }
        (d.changed.len() + d.only_a.len() + d.only_b.len() > APART).then_some(STATEMENTS_WORD)
    })
}

/// Twice the lines in common, in order, over those of both.
fn equal(a: &[String], b: &[String]) -> f32 {
    similar::get_diff_ratio(&similar::capture_diff_slices(similar::Algorithm::Myers, a, b), a.len(), b.len())
}

/// Whether this place is most of a long file: a whole file given as a copy.
fn whole_file(lines: &HashMap<&str, u32>, place: &Place) -> bool {
    let span = place.lines.1.saturating_sub(place.lines.0) + 1;
    lines.get(place.path.as_str()).is_some_and(|total| *total >= 300 && span * 2 > *total)
}

/// Lines the first two places share, of the larger of the two: the larger
/// place without the lines of the statements only it has, or that differ.
/// `None` without two places or a diff between them.
fn shared_lines(f: &Family) -> Option<(u32, u32)> {
    let (first, other) = (f.places.first()?, f.places.get(1)?);
    let diff = f.why.as_ref()?;
    let span = |p: &sci_engine::copies::Place| p.lines.1.saturating_sub(p.lines.0) + 1;
    let lines = |l: &sci_dup::Lines| l.1.saturating_sub(l.0) + 1;
    let apart = diff.apart();
    let (first_lines, other_lines) = (span(first), span(other));
    let (differ, larger) = if first_lines >= other_lines {
        (apart.only_a.iter().map(lines).sum::<u32>() + apart.changed.iter().map(|c| lines(&c.0)).sum::<u32>(), first_lines)
    } else {
        (apart.only_b.iter().map(lines).sum::<u32>() + apart.changed.iter().map(|c| lines(&c.1)).sum::<u32>(), other_lines)
    };
    Some((larger.saturating_sub(differ), larger))
}

#[derive(Default)]
struct Copies(Vec<Family>);

impl Copies {
    /// The families of these items, with the places that they name.
    fn families<'a>(&self, items: Vec<&'a mut Item>) -> (Vec<&'a mut Item>, Vec<Family>) {
        let copy = |f: &Family| Family {
            places: f.places.iter().map(|p| sci_engine::copies::Place { path: p.path.clone(), name: p.name.clone(), ..*p }).collect(),
            also: Vec::new(),
            verdict: None,
            why: None,
            others: Vec::new(), differ: None,
            ..*f
        };
        items.into_iter().filter_map(|i| {
            let mut first = copy(self.0.get(*i.ids.first()?)?);
            // It may have left some to a twin.
            let named = |p: &sci_engine::copies::Place| i.places.iter().any(|q| q.path == p.path && q.lines == p.lines);
            if first.places.iter().filter(|p| named(p)).count() > 1 {
                first.places.retain(named);
            }
            Some((i, first))
        }).unzip()
    }

    fn item(id: usize, f: &Family, (chance, held): (f32, &'static str)) -> Item {
        let span = |p: &sci_engine::copies::Place| p.lines.1 - p.lines.0 + 1;
        let lines = f.places.iter().map(span).sum::<u32>() - f.places.iter().map(span).max().unwrap_or(0);
        Item {
            kind: Kind::Copy,
            places: f.places.iter().map(|p| Place { path: p.path.clone(), lines: p.lines, name: p.name.clone() }).collect(),
            chance,
            lines,
            why: String::new(),
            gain: alike(f.level).then(|| "the same job in other words: what would go is not known".into()),
            next: String::new(),
            also: Vec::new(),
            ids: vec![id],
            held,
            unread: false,
        }
    }

    fn why(f: &Family) -> String {
        let mut names: Vec<String> = Vec::new();
        for p in f.places.iter().filter(|p| !p.name.is_empty()) {
            if !names.contains(&p.name) {
                names.push(p.name.clone());
            }
        }
        let (count, all) = (f.places.len(), listed(&names));
        let parted = |w: &sci_dup::Diff| !w.only_a.is_empty() || !w.only_b.is_empty() || !w.changed.is_empty();
        let near = f.why.iter().chain(f.others.iter().filter_map(|o| o.0.as_ref())).any(parted);
        let same = format!("{} {} statement{}", if near { "nearly the same" } else { "the same" }, f.statements, if f.statements == 1 { "" } else { "s" });
        let whole = explain::holds(f);
        // A type or a file is nearly the same only when what the two share
        // is most of both: of the larger, most of all. Functions keep the
        // measured sentence.
        let pair = matches!(f.level, Level::Class | Level::Module | Level::File).then(|| shared_lines(f)).flatten();
        let most = pair.is_none_or(|(n, m)| 2 * n > m);
        let (few, larger) = pair.unwrap_or_default();
        let what = match (f.level, names.len()) {
            (_, 0) => format!("{same} stand in {count} places"),
            (Level::Region, 1) => format!("{same} stand {count} times in {all}"),
            (Level::Region, _) => format!("{same} stand in {all}"),
            (Level::Exact | Level::Renamed, 1) if whole => format!("{all} is written {count} times"),
            (Level::Exact | Level::Renamed, _) if whole => format!("{all} are the same function"),
            (_, 1) if most => format!("{all} is written {count} times, nearly the same"),
            (_, 1) => format!("{all} share {few} line{} of {larger}", if few == 1 { "" } else { "s" }),
            _ if most => format!("{all} do nearly the same"),
            _ => format!("{all} share {few} line{} of {larger}", if few == 1 { "" } else { "s" }),
        };
        // What one call answers and not the other says little of a whole problem.
        match explain::family(f, false) {
            more if more.is_empty() => what,
            more => format!("{what}: {more}"),
        }
    }
}

impl Source for Copies {
    fn name(&self) -> &'static str {
        "copies"
    }

    fn find(&mut self, g: &Ground) -> io::Result<Vec<Item>> {
        let ready = &g.ready;
        self.0 = match g.only {
            Some(only) => g.app.engine().copies_of(&ready.state, &ready.functions, only),
            None => g.app.engine().copies(&ready.state, &ready.functions, false),
        };
        if g.only.is_none() {
            let _ = g.size.set(crate::measured::Size::of(&self.0));
        }
        // Whole files are twins, or too short to be: then it is their functions that count.
        let alone = |f: &Family| f.told || f.within.is_some_and(|n| self.0.get(n).is_some_and(|w| w.level == Level::File && w.within.is_none()));
        let tests = |f: &Family| f.rank == Rank::Test || f.places.iter().all(|p| sci_dup::is_test(&p.path));
        let own = |f: &Family| alone(f) && f.rank.merges() && !tests(f) && f.level != Level::File;
        Ok(self.0.iter().enumerate().filter(|(_, f)| own(f) && f.places.iter().any(|p| g.inside(&p.path))).map(|(n, f)| Self::item(n, f, if g.only.is_some() { (f.chance, "") } else { worth(f) })).collect())
    }

    fn weigh(&self, g: &Ground, twins: &Twins, items: Vec<&mut Item>) {
        let root = g.app.engine().root();
        let hold = |i: &mut Item, word| (i.chance, i.held) = (if word == STATEMENTS_WORD { DEAR } else { 0.4 }, word);
        let mut near = Vec::new();
        for i in items.into_iter().filter(|i| i.kind == Kind::Copy) {
            match far(root, &i.places, twins) {
                Some(word) => hold(i, word),
                None => near.push(i),
            }
        }
        let (items, mut families) = self.families(near);
        g.app.engine().differs(families.iter_mut().collect());
        for (i, f) in items.into_iter().zip(&families) {
            if let Some(word) = dear(f) {
                hold(i, word);
            }
        }
    }

    fn detail(&self, g: &Ground, items: Vec<&mut Item>) {
        let (mut items, mut proved) = self.families(items);
        g.app.engine().prove(&mut proved);
        let lines: HashMap<&str, u32> = g.ready.functions.files.iter().map(|(p, o)| (p.as_str(), o.lines)).collect();
        for (item, first) in items.iter_mut().zip(&proved) {
            item.why = Self::why(first);
            item.lines = item.lines.saturating_sub(explain::stay(first)).max(1);
            let Some(at) = item.places.first() else { continue };
            // Whether a correction can be written costs more than the whole list.
            // A copy that is most of a long file is two files doing one job,
            // not lines to move into a function; held back, it says nothing.
            item.next = if (first.level.stretch() || at.name.is_empty()) && whole_file(&lines, at) {
                if item.held.is_empty() { "two files that do the same job".into() } else { String::new() }
            } else if first.level.stretch() || at.name.is_empty() {
                "move these lines into one function and call it from each place".into()
            } else if let Some(away) = item.places.get(1).and_then(|p| g.app.away(&p.path, &at.path, &at.name, at.lines, &g.app.lines_of(&p.path, p.lines, 30))) {
                match away {
                    explain::Away::Word(why) => match why.strip_prefix("inside its ") {
                        Some(where_) => format!("`{}` stays inside its {}: move it to a module that both import.", at.name.rsplit(['.', ':']).next().unwrap_or(&at.name), where_),
                        None => format!("keep one, where the others can call it: `{}` is {why} in {}", at.name, at.path),
                    },
                    explain::Away::KeepNew { named } => format!("keep the new one and call it from `{}` in {}{}", at.name, at.path, if named { "; make it `public`" } else { "" }),
                    explain::Away::Apart => format!("`{}` in {}: they are in modules that do not see each other: move it to one that both use.", at.name, at.path),
                }
            } else if first.why.iter().chain(first.others.iter().filter_map(|o| o.0.as_ref())).any(|d| !d.same()) {
                format!("keep one, given what differs, and call it from the others where that reads well; `sci callers {} --path {}` says who uses it", at.name, quoted(&at.path))
            } else {
                format!("keep one and call it from the others; `sci callers {} --path {}` says who uses it", at.name, quoted(&at.path))
            };
        }
    }
}

struct Rules;

impl Source for Rules {
    fn name(&self) -> &'static str {
        "rules"
    }

    fn find(&mut self, g: &Ground) -> io::Result<Vec<Item>> {
        let data = crate::rules::data(g.app, &g.ready.state, &[], &g.under, None, true);
        // Matches on the variants of two different enums are not one table here.
        Ok(data.told.iter().filter(|f| !(f.what == sci_rules::What::Table && f.variants)).map(|f| {
            // A strict part of another is not the same table: what differs is the whole of it.
            let part = f.drift.iter().find(|d| d.contains("are written again in"));
            let shares = f.shares.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
            let more = f.shared.saturating_sub(3);
            let mut why = match part {
                Some(d) => (*d).clone(),
                None => format!("the same {} in {} places: {shares}", crate::rules::what(f.what.word(), f.joined as u64), f.places.len()),
            };
            if part.is_none() {
                if more > 0 {
                    why += &format!(" and {more} more");
                }
                let differs = crate::rules::differs(&f.drift);
                if !differs.is_empty() {
                    why += &format!("; {}", differs.join("; "));
                }
            }
            let next = crate::rules::said(f)["home"].as_str().map(str::to_owned).unwrap_or_else(|| {
                if part.is_some() {
                    "keep both lists: one is part of the other".into()
                } else if f.drift.iter().any(|d| d.contains("same values, not in the same order")) {
                    "same values, not in the same order: the order may mean something".into()
                } else if unlike(f) {
                    "the same value in two languages: change them together".into()
                } else if f.places.iter().all(|p| [".yml", ".yaml", ".json", ".toml", ".ini", ".env"].iter().any(|e| p.path.ends_with(e))) {
                    "these files import nothing from each other: change them together".into()
                } else {
                    "write it once and import it elsewhere".into()
                }
            });
            Item {
                kind: Kind::Rule,
                places: f.places.iter().map(|p| Place { path: p.path.clone(), lines: p.lines, name: p.name.clone() }).collect(),
                // Of its kind, as measured.
                chance: crate::rules::read(f.what).unwrap_or(UNKNOWN),
                lines: written(f),
                why,
                gain: None,
                // As said to an agent: a source may not know where.
                next,
                also: Vec::new(),
                ids: Vec::new(),
                held: DOUBTFUL,
                unread: false,
            }
        }).collect())
    }
}

/// Whether the places are in languages that share no build.
fn unlike(f: &sci_rules::Finding) -> bool {
    let keys: BTreeSet<String> = f
        .places
        .iter()
        .map(|p| match sci_langs::lang_of(&p.path, "").map(|l| l.family()) {
            Some(lang) => lang.word().to_owned(),
            None => match p.path.rsplit('.').next().unwrap_or("") {
                "yml" => "yaml".to_owned(),
                other => other.to_owned(),
            },
        })
        .collect();
    keys.len() > 1
}

/// Lines that say again what the longest place says: one a value at most.
fn written(f: &sci_rules::Finding) -> u32 {
    let lines = f.places.iter().map(|p| (p.lines.1.saturating_sub(p.lines.0) + 1).min(f.shared.max(1) as u32));
    lines.clone().sum::<u32>() - lines.max().unwrap_or(0)
}

/// Nobody measured how often it is right: no figure is shown, and it comes last.
pub(super) const UNKNOWN: f32 = 0.0;

/// Only what `sci unused` says by itself, not what it holds back.
struct Unused;

/// How often a reader would remove what is said to be unused: two readers, 200
/// answers in 133 repositories nobody had opened, one figure for each group of
/// languages, a few answers of the whole added to each. A small sample says no more.
fn removed(path: &str) -> f32 {
    match path.rsplit_once('.').map_or("", |p| p.1) {
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "swift" | "cs" => 0.91,
        "kt" | "kts" => 0.95,
        "py" | "rs" => 0.76,
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "ixx" | "cppm" | "ccm" | "cxxm" | "mxx" | "c++m" => 0.61,
        "go" => 0.48,
        // Two answers for PHP, none for the others.
        _ => 0.7,
    }
}

/// Files of the languages whose unused code is stated, under which it is not looked for.
const FEW: usize = 5;

/// Places of one item: all of them are shown, and each can be looked at.
const TOGETHER: usize = 4;

/// One thing to do for each file, and for a folder where it is short enough.
fn gathered(found: &[Finding]) -> Vec<Vec<&Finding>> {
    let mut files: BTreeMap<(&str, &str), Vec<&Finding>> = BTreeMap::new();
    for f in found {
        files.entry((&f.path, f.group)).or_default().push(f);
    }
    let mut out: BTreeMap<(&str, &str, u32), Vec<Vec<&Finding>>> = BTreeMap::new();
    for ((path, group), list) in files {
        let folder = path.rsplit_once('/').map_or("", |p| p.0);
        // One figure for one item.
        let all = out.entry((folder, group, (removed(path) * 100.0) as u32)).or_default();
        match all.last_mut() {
            Some(last) if last.len() + list.len() <= TOGETHER => last.extend(list),
            _ => all.push(list),
        }
    }
    out.into_values().flatten().collect()
}

fn unused(list: &[&Finding]) -> Item {
    let first = list[0];
    let export = first.group == "local_export";
    let lines = list.iter().map(|f| f.total.max(f.lines)).sum::<u32>();
    let known = removed(&first.path);
    // Right as often, but not worth an item: see `small`.
    let held = match () {
        () if export => "only an export",
        () if aside(&first.path) => ASIDE_WORD,
        () if lines < FREED => SHORT,
        () if known < FLOOR => DOUBTED,
        () => "",
    };
    let mut files: Vec<&str> = list.iter().map(|f| &*f.path).collect();
    files.dedup();
    let folder = files[0].rsplit_once('/').map_or(".", |p| p.0);
    let where_ = if files.len() == 1 { format!("`{}`", files[0]) } else if first.kind == "file" { format!("`{folder}`") } else { format!("{} files of `{}`", files.len(), folder) };
    let names = list.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
    let kind = if list.iter().all(|f| f.kind == first.kind) { first.kind } else { "name" };
    let many = if kind.ends_with('s') { format!("{kind}es") } else { format!("{kind}s") };
    Item {
        kind: Kind::Unused,
        places: list.iter().map(|f| Place { path: f.path.clone(), lines: (f.line, f.end.max(f.line)), name: f.name.clone() }).collect(),
        // Right 97 times in 100, and one word to remove: who asks what is worth a change does not mean that.
        chance: match held {
            "" => known,
            SHORT => SHORT_WORTH,
            DOUBTED => known * DONE,
            _ => ASIDE_WORTH,
        },
        // A dependency has no lines here.
        lines: if export { list.len() as u32 } else { lines.max(1) },
        why: match (list.len(), export) {
            (1, true) => format!("`{}` is exported and no other file uses it", first.name),
            (n, true) => format!("{n} names of {where_} are exported and no other file uses them: {}", listed(&names)),
            (1, false) => format!("nothing uses the {} `{}`: {}", first.kind, first.name, first.why),
            (n, false) => {
                let same = list.iter().all(|f| f.why == first.why);
                let why = if same { first.why.replace(" names it", " names them") } else { listed(&names) };
                format!("nothing uses these {n} {many} of {where_}: {why}")
            }
        },
        gain: export.then(|| "a smaller interface, the code stays".into()),
        next: match list.iter().find_map(|f| f.check.first()) {
            Some(check) if check == sci_dead::MAYBE => format!("{check}: then {}", match list.len() {
                _ if export => "remove the word `export`, not the code",
                1 => "delete it",
                _ => "delete them",
            }),
            _ if export => "remove the word `export`, not the code".into(),
            Some(check) => format!("look at {check}, then delete {}", if list.len() == 1 { "it" } else { "them" }),
            None if list.len() == 1 => "delete it".into(),
            None => "delete them".into(),
        },
        also: list.iter().filter(|_| !export).filter_map(|f| {
            // Things that name each other have no first: what uses this one is among what falls with it.
            let ring: Vec<String> = f.falls_with.iter().filter(|_| f.why == sci_dead::RING).filter_map(|w| w.split_once(' ')).map(|w| w.1.to_owned()).filter(|w| !names.contains(w)).collect();
            if !ring.is_empty() {
                return Some(format!("{}: nothing but these and `{}` names any of them", listed(&ring), f.name));
            }
            // `path:12 name`
            let mut falls: Vec<String> = f.falls_with.iter().filter_map(|w| w.split(' ').next_back()).filter(|w| !names.iter().any(|n| n == w)).map(str::to_owned).collect();
            falls.dedup();
            (!falls.is_empty()).then(|| format!("{}, that only `{}` uses", listed(&falls), f.name))
        }).take(3).collect(),
        ids: Vec::new(),
        held,
        unread: false,
    }
}

/// What is too short for an item each is one together, where that makes one: the same command removes it all.
fn small(short: Vec<Item>, kind: impl Fn(&Place) -> &'static str) -> Vec<Item> {
    let lines = short.iter().map(|i| i.lines).sum::<u32>();
    if short.len() < 2 || lines < FREED {
        return short;
    }
    let chance = short.iter().map(|i| removed(&i.places[0].path)).fold(1.0, f32::min);
    let places: Vec<Place> = short.into_iter().flat_map(|i| i.places).collect();
    let kinds: BTreeSet<&str> = places.iter().map(kind).collect();
    let word = match kinds.first() {
        Some(kind) if kinds.len() == 1 => if kind.ends_with('s') { format!("{kind}es") } else { format!("{kind}s") },
        _ => "small things".into(),
    };
    let files = places.iter().map(|p| &p.path).collect::<BTreeSet<_>>().len();
    vec![Item {
        kind: Kind::Unused,
        why: format!("{} {word} that nothing names, {lines} line{} in {files} file{}", places.len(), if lines == 1 { "" } else { "s" }, if files == 1 { "" } else { "s" }),
        places,
        chance,
        lines,
        gain: None,
        next: "`sci unused` tells each, `sci unused --apply` takes out those it calls safe".into(),
        also: Vec::new(),
        ids: Vec::new(),
        held: "",
        unread: true,
    }]
}

impl Source for Unused {
    fn name(&self) -> &'static str {
        "unused"
    }

    fn find(&mut self, g: &Ground) -> io::Result<Vec<Item>> {
        // Reading it all again to state nothing: a few such files are settings of tools.
        let every = g.all || g.wide;
        if !every && g.ready.state.files.iter().filter(|f| removed(&f.path) >= FLOOR).count() < FEW {
            return Ok(Vec::new());
        }
        // What is in these languages alone is not stated: their words are enough.
        let words = |path: &str| matches!(path.rsplit_once('.').map_or("", |p| p.1), "py" | "rs" | "go" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "php" | "rb" | "ixx" | "cppm" | "ccm" | "cxxm" | "mxx" | "c++m");
        let report = sci_dead::code(sci_dead::At { root: g.app.engine().root(), cache: Some(g.app.engine().cache()) }, &g.under, |path| every || !words(path))?.short();
        let root = g.app.engine().root();
        let lists = gathered(&report.found);
        let (short, mut items): (Vec<Item>, Vec<Item>) = lists.iter().map(|list| unused(list)).partition(|i| i.held == SHORT && removed(&i.places[0].path) >= FLOOR && !kit(root, &i.places[0].path));
        items.extend(small(short, |p| report.found.iter().find(|f| f.path == p.path && f.line == p.lines.0 && f.name == p.name).map_or("name", |f| f.kind)));
        Ok(items)
    }

    fn weigh(&self, g: &Ground, _: &Twins, items: Vec<&mut Item>) {
        let root = g.app.engine().root();
        for i in items.into_iter().filter(|i| i.kind == Kind::Unused && kit(root, &i.places[0].path)) {
            (i.chance, i.held) = (ASIDE_WORTH, ASIDE_WORD);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn unused_things_of_one_file_or_folder_are_one_thing_to_do() {
        let found = |path: &str, line: u32, group: &'static str| -> sci_dead::Finding { sci_dead::Finding::named(path, line, &format!("f{line}"), group) };
        let list: Vec<_> = [("a/x.ts", 1), ("a/x.ts", 20), ("a/y.ts", 5), ("a/z.py", 7), ("b/w.ts", 9)].iter().map(|(p, l)| found(p, *l, "unused")).chain((1..9).map(|l| found("c/many.ts", l, "local_export"))).collect();
        let items: Vec<_> = super::gathered(&list).iter().map(|l| super::unused(l)).collect();
        assert_eq!(items.iter().map(|i| (i.places.len(), i.chance)).collect::<Vec<_>>(), [(1, 0.42), (3, 0.42), (1, 0.42), (8, 0.4)]);
        assert!(items[1].why.starts_with("nothing uses these 3 functions of 2 files of `a`") && items[3].gain.is_some(), "{items:?}");
        assert_eq!(items.iter().map(|i| i.held).collect::<Vec<_>>(), ["short", "short", "short", "only an export"]);
        let mut long = found("b/w.ts", 9, "unused");
        long.total = 16;
        assert_eq!((super::unused(&[&long]).chance, super::unused(&[&long]).held), (0.91, ""));
        long.falls_with = vec!["f9.run".into(), "b/w.ts:2 Outer".into()];
        assert_eq!(super::unused(&[&long]).also, ["`f9.run` and `Outer`, that only `f9` uses"]);
        long.why = sci_dead::RING.into();
        assert_eq!(super::unused(&[&long]).also, ["`Outer`: nothing but these and `f9` names any of them"]);
        let short = |lines: [u32; 2]| {
            let list = [("a/x.ts", lines[0]), ("b/w.ts", lines[1])].map(|(p, n)| {
                let mut one = found(p, 3, "unused");
                one.total = n;
                one
            });
            super::small(list.iter().map(|f| super::unused(&[f])).collect(), |_| "function")
        };
        let one = &short([9, 7])[..];
        assert!(one.len() == 1 && one[0].why == "2 functions that nothing names, 16 lines in 2 files" && one[0].held.is_empty() && one[0].lines == 16, "{one:?}");
        assert_eq!(short([9, 6]).iter().map(|i| i.held).collect::<Vec<_>>(), ["short", "short"]);
    }

    #[test]
    fn copies_far_apart_must_be_nearly_the_same_text() {
        let dir = tempfile::tempdir().unwrap();
        let text = |changed: usize| (0..20).map(|n| format!("  {}({n});\n\n", if n < changed { "other" } else { "same" })).collect::<String>();
        for (path, text) in [("a.js", text(0)), ("near.js", text(3)), ("far.js", text(4)), ("one.js", text(0) + &text(9))] {
            std::fs::write(dir.path().join(path), text).unwrap();
        }
        let held = |one: (&str, u32), other: (&str, u32)| {
            let places = [one, other].map(|(p, from)| super::Place { path: p.into(), lines: (from, from + 39), name: String::new() });
            super::far(dir.path(), &places, &super::Twins::default())
        };
        assert_eq!(held(("a.js", 1), ("near.js", 1)), None);
        assert_eq!(held(("a.js", 1), ("far.js", 1)), Some("too different"));
        assert_eq!(held(("one.js", 1), ("one.js", 41)), None);
        assert_eq!(held(("a.js", 1), ("x/a.js", 1)), Some("in two folders"));
    }

    #[test]
    fn a_type_or_file_is_nearly_the_same_only_when_most_is_shared() {
        let family = |level: sci_dup::Level, places: &[(&str, &str, (u32, u32))], only_a: Vec<sci_dup::Lines>, only_b: Vec<sci_dup::Lines>| sci_engine::copies::Family {
            level,
            rank: sci_dup::Rank::Code,
            places: places.iter().map(|(path, name, lines)| sci_engine::copies::Place { path: (*path).into(), name: (*name).into(), lines: *lines, unit: 0, steps: (0, 0) }).collect(),
            statements: 40,
            saved: 40,
            chance: 0.7,
            within: None,
            also: Vec::new(),
            part: false,
            told: true,
            verdict: None,
            why: Some(sci_dup::Diff { only_a, only_b, ..Default::default() }),
            others: Vec::new(), differ: None,
        };
        use sci_dup::Level;
        // Two classes of 280 and 830 lines sharing a few statements: what
        // is shared is not most of the larger.
        let far_types = family(Level::Class, &[("a.cs", "Alpha", (30, 309)), ("b.cs", "Beta", (30, 859))], Vec::new(), vec![(100, 700)]);
        let said = super::Copies::why(&far_types);
        assert!(said.contains("share 229 lines of 830") && !said.contains("do nearly the same"), "{said}");
        // Two classes alike in most of their lines still do nearly the same.
        let near_types = family(Level::Class, &[("a.cs", "Gamma", (1, 100)), ("b.cs", "Delta", (1, 100))], vec![(90, 95)], vec![(90, 95)]);
        let said = super::Copies::why(&near_types);
        assert!(said.contains("`Gamma` and `Delta` do nearly the same"), "{said}");
        // Two files alike: the larger is the first.
        let far_files = family(Level::Module, &[("a.cs", "Alpha.cs", (1, 842)), ("b.cs", "Beta.cs", (1, 446))], vec![(100, 700)], Vec::new());
        let said = super::Copies::why(&far_files);
        assert!(said.contains("share 241 lines of 842") && !said.contains("do nearly the same"), "{said}");
        // Functions keep the measured sentence, however much differs.
        let far_functions = family(Level::Job, &[("a.cs", "alpha", (30, 309)), ("b.cs", "beta", (30, 859))], Vec::new(), vec![(100, 700)]);
        let said = super::Copies::why(&far_functions);
        assert!(said.contains("do nearly the same"), "{said}");
    }

    #[test]
    fn one_function_that_takes_too_much_is_not_asked_for() {
        let swap = |what, a: &str| sci_dup::diff::Swap { what, a: a.into(), b: "other".into(), times: 1, lines: Vec::new() };
        let family = |swaps, only_a| sci_engine::copies::Family {
            level: sci_dup::Level::Gapped, rank: sci_dup::Rank::Code, places: Vec::new(), statements: 12, saved: 12, chance: 0.7, within: None, also: Vec::new(), part: false, told: true,
            verdict: None, why: Some(sci_dup::Diff { swaps, only_a, ..Default::default() }), others: Vec::new(), differ: None,
        };
        use sci_dup::record::What::{Literal, Local, Name};
        assert_eq!(super::dear(&family(vec![swap(Some(Local), "x"), swap(Some(Local), "y"), swap(Some(Literal), "1")], vec![(1, 1); 3])), None);
        assert_eq!(super::dear(&family(vec![swap(None, "A"), swap(Some(Name), "f")], Vec::new())), Some("many values differ"));
        assert_eq!(super::dear(&family(Vec::new(), vec![(1, 1); 4])), Some("many statements differ"));
        // `0` for `nil` under signatures that do not line up: no parameter, held back.
        let zero = |signature: bool| {
            let swap = sci_dup::diff::Swap { what: Some(Literal), a: "0".into(), b: "nil".into(), times: 1, lines: Vec::new() };
            sci_engine::copies::Family { why: Some(sci_dup::Diff { signature, swaps: vec![swap], ..Default::default() }), ..family(Vec::new(), Vec::new()) }
        };
        assert_eq!(super::dear(&zero(true)), Some("their types differ"));
        assert_eq!(super::dear(&zero(false)), None);
    }

    #[test]
    fn code_that_nobody_keeps_equal() {
        for path in ["db/versions/ab12_add.py", "x/20261023_1600-config.py", "core/benches/sort.rs", "examples/a/main.ts", "scripts/bench-map.mjs"] {
            assert!(super::aside(path), "{path}");
        }
        for path in ["src/version.py", "src/123_go.py", "src/workbench.ts", "lib/sampler.rs"] {
            assert!(!super::aside(path), "{path}");
        }
    }

    #[test]
    fn a_whole_long_file_is_not_lines_to_move() {
        let place = |path: &str, lines: (u32, u32)| super::Place { path: path.into(), lines, name: String::new() };
        let sizes: std::collections::HashMap<&str, u32> = [("a.py", 300), ("b.py", 299), ("c.py", 1000)].into_iter().collect();
        // More than half of a file of 300 lines or more.
        assert!(super::whole_file(&sizes, &place("a.py", (10, 160))));
        assert!(super::whole_file(&sizes, &place("c.py", (1, 501))));
        // Half exactly, a shorter file, an unknown file: lines to move.
        assert!(!super::whole_file(&sizes, &place("a.py", (10, 159))));
        assert!(!super::whole_file(&sizes, &place("b.py", (1, 299))));
        assert!(!super::whole_file(&sizes, &place("d.py", (1, 400))));
    }

    #[test]
    fn a_path_is_quoted_only_when_it_must_be() {
        assert_eq!(super::quoted("src/a_b.py"), "src/a_b.py");
        assert_eq!(super::quoted("app/[id]/page.tsx"), "'app/[id]/page.tsx'");
    }
}
