//! The statements sent again and again: those that follow the rows stored, then
//! the others, marked `extra`.
use super::{place, seldom, short, way, whole, Frame, Said, Seen, Trace};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Ten times the rows: at least so many times as often, and so often.
const FASTER: u64 = 3;
const OFTEN: u64 = 5;
/// The same question, the same values.
const SOME: u64 = 3;
/// A question for each element of a list handed in: so many times in one unit,
/// with another value nearly each time.
pub const LIST: u64 = 10;
const OTHER: f64 = 0.8;
/// Milliseconds, and share of its unit, of one line that is slow by itself.
const LONG: f64 = 50.0;
const SHARE: f64 = 0.3;

pub type Key<'a> = (&'a str, &'a [Frame]);

/// In one test: how often with its own rows, how often with ten times as many.
pub struct Grew<'a> {
    test: &'a str,
    plain: u64,
    more: u64,
}

/// Every statement by its way → in each test, how often in one unit at most.
fn by_test(traces: &[Trace]) -> BTreeMap<Key<'_>, BTreeMap<&str, u64>> {
    let mut out: BTreeMap<Key, BTreeMap<&str, u64>> = BTreeMap::new();
    for (t, s) in traces.iter().flat_map(|t| t.seen.iter().map(move |s| (t, s))) {
        let tests = out.entry((&t.statements[s.statement].text, &s.way)).or_default();
        for (test, (most, _)) in &s.tests {
            let n = tests.entry(t.tests.get(*test).map_or("", |x| x.0.as_str())).or_default();
            *n = (*n).max(*most);
        }
    }
    out
}

pub struct Growth<'a> {
    /// What is sent more often because there are more rows.
    pub grew: BTreeMap<Key<'a>, Grew<'a>>,
    /// How often in one unit at most, with ten times the rows.
    pub most: BTreeMap<Key<'a>, u64>,
    /// The share of what the first run sent that the second reached too.
    pub reached: f64,
}

pub fn growth<'a>(plain: &'a [Trace], more: &'a [Trace]) -> Growth<'a> {
    let (before, after) = (by_test(plain), by_test(more));
    let reached = before.keys().filter(|k| after.contains_key(*k)).count() as f64 / before.len().max(1) as f64;
    let known: BTreeSet<&str> = plain.iter().flat_map(|t| &t.tests).map(|t| t.0.as_str()).collect();
    let mut grew = BTreeMap::new();
    for (key, tests) in &after {
        let each = tests.iter().filter(|(test, _)| known.contains(*test)).map(|(test, more)| Grew { test, plain: before.get(key).and_then(|b| b.get(test)).copied().unwrap_or(0), more: *more });
        let best = each.filter(|g| g.plain > 0 && g.more >= OFTEN && g.more >= FASTER * g.plain).max_by(|a, b| a.more.cmp(&b.more).then_with(|| b.test.cmp(a.test)));
        if let Some(g) = best {
            grew.insert(*key, g);
        }
    }
    let most = after.iter().map(|(key, tests)| (*key, tests.values().copied().max().unwrap_or(0))).collect();
    Growth { grew, most, reached }
}

/// The same loop, or the same question, whatever led there.
#[derive(Default)]
struct Cause<'a> {
    said: BTreeMap<&'a str, (u64, String)>,
    most: u64,
    way: &'a [Frame],
    also: Vec<&'a Frame>,
    /// The lines of one function that go round, and whether they ask for something.
    at: BTreeSet<&'a Frame>,
    asks: bool,
}

impl<'a> Cause<'a> {
    fn add(&mut self, text: &'a str, n: u64, how: String, way: &'a [Frame]) {
        let one = self.said.entry(text).or_default();
        if n > one.0 {
            *one = (n, how);
        }
        if n > self.most {
            (self.most, self.way) = (n, way);
        }
    }

    fn told(&self, kind: &str, at: &Frame, why: &str) -> Value {
        // What is asked first: what is written is often the work itself.
        let mut said: Vec<(bool, &(u64, String))> = self.said.iter().map(|(text, s)| (writes(text), s)).collect();
        said.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.0.cmp(&a.1.0)).then_with(|| a.1.1.cmp(&b.1.1)));
        let mut one = place(at);
        one["kind"] = kind.into();
        one["why"] = format!("{} sent again at each turn {}{why}", if said.len() == 1 { "One statement is".into() } else { format!("{} statements are", said.len()) }, if self.at.len() > 1 { "in this function" } else { "from this line" }).into();
        one["seen"] = said.into_iter().take(6).map(|s| s.1.1.clone()).collect();
        one["way"] = way(self.way).into();
        one
    }
}

/// The line that goes round: the last function that ran once for all. A
/// `[f(x) for x in …]` is a line of its function, whatever Python makes of it.
fn turn(s: &Seen) -> &Frame {
    let mut i = s.once.clamp(1, s.way.len()) - 1;
    while i > 0 && matches!(s.way[i].2.rsplit('.').next(), Some("<listcomp>" | "<setcomp>" | "<dictcomp>" | "<genexpr>")) && s.way[i - 1].0 == s.way[i].0 {
        i -= 1;
    }
    &s.way[i]
}

/// What a person does once in a while, or the loop of the program itself.
fn aside(at: &Frame, way: &[Frame]) -> bool {
    [at, &way[0]].iter().any(|f| f.2 == "<module>" || seldom(&f.0) || seldom(&f.2))
}

/// Each with the most times in one unit.
pub fn repeats(plain: &[Trace], more: &[Trace], growth: &Growth) -> Vec<(u64, Value)> {
    let kept = Kept::of([plain, more]);
    let mut loops: BTreeMap<(&str, &str), Cause> = BTreeMap::new();
    for (t, s) in more.iter().flat_map(|t| t.seen.iter().map(move |s| (t, s))) {
        let said = &t.statements[s.statement];
        let Some(g) = growth.grew.get(&(said.text.as_str(), &s.way[..])).filter(|_| of_a_table(&said.text)) else { continue };
        let away = aside(turn(s), &s.way);
        let how = format!("{} with the rows of `{}`, {} with ten times as many: {}{}", if g.plain == 1 { "once".into() } else { format!("{} times", g.plain) }, g.test, g.more, short(&said.text), whole(&said.plan));
        let c = loops.entry((&turn(s).0, &turn(s).2)).or_default();
        c.asks |= !away && !writes(&said.text) && !kept.by(turn(s), &said.text);
        c.at.insert(turn(s));
        c.add(&said.text, g.more, how, &s.way);
    }
    // One row written for each element is the work itself; one question for each could be a single one.
    let mut found: Vec<(u64, Value)> = loops.values().filter_map(|c| {
        let mut one = c.told("repeats", c.at.first()?, ", as often as there are rows");
        if !c.asks {
            one["extra"] = true.into();
        }
        Some((c.most, one))
    }).collect();
    let lists = lists(plain, &loops.keys().copied().collect(), &kept);
    let extra = |(n, mut one): (u64, Value)| {
        one["extra"] = true.into();
        (n, one)
    };
    found.extend(lists.values().filter_map(|c| Some((c.most, c.told("list", c.at.first()?, ", once for each element of a list")))).map(extra));
    order(&mut found);
    found.extend(others(plain, &loops.values().chain(lists.values()).flat_map(|c| c.at.iter().copied()).collect()).into_iter().map(extra));
    found
}

/// The loops on what the caller hands in: more or fewer turns from one unit to the next.
fn lists<'a>(plain: &'a [Trace], told: &BTreeSet<(&str, &str)>, kept: &Kept) -> BTreeMap<(&'a str, &'a str), Cause<'a>> {
    let mut out: BTreeMap<(&str, &str), Cause> = BTreeMap::new();
    for (t, s) in plain.iter().flat_map(|t| t.seen.iter().map(move |s| (t, s))) {
        let (said, at) = (&t.statements[s.statement], turn(s));
        let (Some(least), Some(most)) = (s.units.keys().next(), s.units.keys().last()) else { continue };
        let each = *most >= LIST && least < most && s.values as f64 >= OTHER * *most as f64;
        if each && !writes(&said.text) && of_a_table(&said.text) && !aside(at, &s.way) && !kept.by(at, &said.text) && !told.contains(&(at.0.as_str(), at.2.as_str())) {
            let c = out.entry((&at.0, &at.2)).or_default();
            c.at.insert(at);
            c.add(&said.text, *most, times(said, s), &s.way);
        }
    }
    out
}

/// The tables that each loop writes to as it goes. What it asks of them has to
/// be asked at each turn: the turn before may have changed the answer.
struct Kept<'a>(BTreeMap<(&'a str, &'a str), BTreeSet<&'a str>>);

impl<'a> Kept<'a> {
    fn of(runs: [&'a [Trace]; 2]) -> Self {
        let mut all: BTreeMap<(&str, &str), BTreeSet<&str>> = BTreeMap::new();
        for (t, s) in runs.into_iter().flatten().flat_map(|t| t.seen.iter().map(move |s| (t, s))) {
            if let Some(table) = written(&t.statements[s.statement].text).filter(|_| s.units.keys().any(|n| *n > 1)) {
                let at = turn(s);
                all.entry((&at.0, &at.2)).or_default().insert(table);
            }
        }
        Self(all)
    }

    fn by(&self, at: &Frame, text: &str) -> bool {
        self.0.get(&(at.0.as_str(), at.2.as_str())).is_some_and(|tables| words(text).any(|w| tables.contains(w)))
    }
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| !w.is_empty())
}

fn written(text: &str) -> Option<&str> {
    let after = |w: &str| text.split_once(w).and_then(|x| words(x.1).next());
    match text.split(' ').next()? {
        "INSERT" | "REPLACE" => after("INTO "),
        "UPDATE" => words(text).skip(1).find(|w| !matches!(*w, "OR" | "REPLACE" | "IGNORE" | "ABORT" | "FAIL" | "ROLLBACK")),
        "DELETE" => after("FROM "),
        _ => None,
    }
}

fn order(found: &mut [(u64, Value)]) {
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1["path"].as_str().cmp(&b.1["path"].as_str())).then_with(|| a.1["line"].as_u64().cmp(&b.1["line"].as_u64())));
}

fn writes(text: &str) -> bool {
    ["INSERT ", "UPDATE ", "DELETE ", "REPLACE "].iter().any(|w| text.starts_with(w))
}

fn of_a_table(text: &str) -> bool {
    [" FROM ", "INTO ", "UPDATE "].iter().any(|w| text.contains(w))
}

/// Repeats that nothing shows to grow, the same question asked again, and what
/// a clock found long, once.
fn others(plain: &[Trace], told: &BTreeSet<&Frame>) -> Vec<(u64, Value)> {
    let (mut loops, mut again): (BTreeMap<&Frame, Cause>, BTreeMap<&str, Cause>) = Default::default();
    let mut found: Vec<(u64, Value)> = Vec::new();
    for (t, s) in plain.iter().flat_map(|t| t.seen.iter().map(move |s| (t, s))) {
        let (said, most) = (&t.statements[s.statement], *s.units.keys().last().unwrap_or(&0));
        if most > 1 {
            if !told.contains(turn(s)) {
                loops.entry(turn(s)).or_default().add(&said.text, most, times(said, s), &s.way);
            }
        } else if s.same >= SOME && !s.ways.is_empty() {
            let c = again.entry(&said.text).or_default();
            c.add(&said.text, s.same, format!("{} times in one unit: {}", s.same, short(&said.text)), &s.way);
            c.also.extend(s.ways.iter().filter_map(|w| w.last()));
        } else if s.share >= SHARE && s.share * s.took >= LONG {
            found.push((0, slow(s, said)));
        }
    }
    found.extend(loops.iter().map(|(at, c)| (c.most, c.told("repeats", at, ""))));
    for c in again.values() {
        let Some(last) = c.way.last() else { continue };
        let mut one = place(last);
        one["kind"] = "again".into();
        one["why"] = "The same question with the same values, and nothing was written in between".into();
        one["seen"] = c.said.values().map(|s| s.1.clone()).collect();
        one["way"] = way(c.way).into();
        let mut also: Vec<&Frame> = c.also.iter().copied().filter(|f| *f != last).collect();
        also.sort();
        also.dedup();
        one["also"] = also.into_iter().take(6).map(place).collect();
        found.push((c.most, one));
    }
    order(&mut found);
    found
}

fn slow(s: &Seen, said: &Said) -> Value {
    let mut one = place(&s.way[s.way.len() - 1]);
    one["kind"] = "time".into();
    one["why"] = format!("One statement takes {:.0} ms, {:.0} % of the time of its unit", s.share * s.took, s.share * 100.0).into();
    one["seen"] = json!([format!("{} {} given: {}{}", s.rows, if s.rows == 1 { "row" } else { "rows" }, short(&said.text), whole(&said.plan))]);
    one["way"] = way(&s.way).into();
    one
}

/// `1 to 7 times in one unit (12 units seen), with 7 different values: SELECT …`
fn times(said: &Said, s: &Seen) -> String {
    let (least, most, of) = (s.units.keys().next().unwrap_or(&0), s.units.keys().last().unwrap_or(&0), s.units.values().sum::<u64>());
    let range = if least == most { format!("{most}") } else { format!("{least} to {most}") };
    let with = match s.values {
        0 | 1 => "always with the same values".into(),
        n => format!("with up to {n} different values"),
    };
    let how = if range == "1" { "1 time".to_owned() } else { format!("{range} times") };
    let seen = if of == 1 { "1 unit seen".to_owned() } else { format!("{of} units seen") };
    format!("{how} in one unit ({seen}), {with}: {}{}", short(&said.text), whole(&said.plan))
}
