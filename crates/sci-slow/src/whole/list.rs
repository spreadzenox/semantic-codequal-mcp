//! Functions that may be slow, one entry each, with all that is seen in them:
//! for a reader who opens the code and decides. Nothing is judged here, and
//! what is little known is said rather than left out.
use super::alerts::All;
use super::cost::Costs;
use super::facts::{Arm, At, Costly, File};
use super::link::{Beat, Web, F};
use super::starts::When;
use super::stores::Stores;
use super::work::Work;
use super::{tables, twice};
use crate::base::plan::{self, Way};
use crate::base::sql::{Cmp, Cond, Verb};
use crate::size::{aside, Level};
use sci_uast::NodeId;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// One function, or a part of a file that is not code.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Entry {
    pub path: String,
    pub lines: (u32, u32),
    pub name: String,
    /// What starts it, and through whom.
    pub start: String,
    /// What is seen, the costliest first.
    pub why: Vec<String>,
    /// The same by kind, in milliseconds of one run.
    pub kinds: BTreeMap<&'static str, f64>,
    /// Runs in a second.
    pub rate: f64,
    /// Orders the list; never shown. Set by [`order`].
    pub weight: f64,
    /// The function in the web; past its end for what is not code.
    #[serde(skip)]
    pub of: F,
}

impl Default for Entry {
    fn default() -> Self {
        Entry { path: String::new(), lines: (0, 0), name: String::new(), start: String::new(), why: Vec::new(), kinds: BTreeMap::new(), rate: 0.0, weight: 0.0, of: F::MAX }
    }
}

/// Texts of the source, cut: a line of the list is short.
const WORDS: usize = 34;
const STEPS: usize = 3_000_000;
/// Lines of a function told in parts, and of a part.
const LONG: u32 = 200;
const PART: u32 = 80;

pub fn cut(s: &str, most: usize) -> String {
    sci_uast::cut(&s.split_whitespace().collect::<Vec<_>>().join(" "), most)
}

/// Does a where hold an equality, in any part of it?
fn holds_eq(conds: &[Cond]) -> bool {
    conds.iter().any(|c| match c {
        Cond::Test { cmp, .. } => matches!(cmp, Cmp::Eq | Cmp::In),
        Cond::And(all) | Cond::Or(all) => holds_eq(all),
        _ => false,
    })
}

/// A query cut to its length, keeping its WHERE or LIMIT rather than its columns.
fn shown_query(text: &str, most: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= most {
        return flat;
    }
    let low = flat.to_ascii_lowercase();
    let at = [" where ", " limit ", ".where(", ".limit("].iter().filter_map(|w| low.find(w)).min();
    let Some(at) = at.filter(|p| *p > 0) else { return cut(&flat, most) };
    let (before, clause) = flat.split_at(at);
    let low_before = before.to_ascii_lowercase();
    let head = if let Some(f) = low_before.find(".from(") {
        match before[f..].find(')') {
            Some(end) => before[..f + end + 1].to_owned(),
            None => cut(before, 16).trim_end_matches('…').trim_end().to_owned(),
        }
    } else if let Some(f) = low_before.find(" from ") {
        let first = before.split_whitespace().next().unwrap_or("");
        format!("{first} … {}", before[f..].trim())
    } else {
        cut(before, 16).trim_end_matches('…').trim_end().to_owned()
    };
    let text = format!("{head}{clause}");
    if text.chars().count() <= most {
        return text;
    }
    if let Some(l) = text.to_ascii_lowercase().rfind(" limit ") {
        let (w, lim) = text.split_at(l);
        let room = most.saturating_sub(lim.chars().count() + 1);
        if room >= 8 {
            return format!("{} {}", cut(w, room).trim_end(), lim.trim());
        }
    }
    cut(&text, most)
}

/// Turns for the order: an unknown length is more often long than short here.
fn times(l: Level) -> f64 {
    match l {
        Level::Fixed => 3.0,
        Level::Few => 4.0,
        Level::Unknown => 25.0,
        Level::Many => 60.0,
        Level::Data => 1000.0,
    }
}

/// Runs in a second. A command typed by hand still makes somebody wait.
fn rate(when: When) -> f64 {
    match when {
        When::Once => 0.003,
        w => w.rate().min(5.0),
    }
}

/// One thing seen in a function.
struct Seen {
    ms: f64,
    verb: &'static str,
    what: String,
    /// The loops around it.
    over: String,
    line: u32,
    arms: Vec<Arm>,
    node: NodeId,
}

struct Lister<'a> {
    a: All<'a>,
    c: Costs<'a>,
    /// Milliseconds of one run of each function, with what only this list counts.
    ms: Vec<f64>,
    sizes: &'a BTreeMap<String, u64>,
    seen: Vec<Vec<Seen>>,
}

/// `sizes`: the rows of each table, when a base says them.
pub fn list(web: &Web, sizes: &BTreeMap<String, u64>, shown: &dyn Fn(&str) -> bool) -> Vec<Entry> {
    let base = tables::schema(&web.files);
    let growth = tables::growth(web, &base);
    let stores = Stores::new(web);
    let c = Costs::new(web, &base, &stores);
    let a = All { web, base: &base, growth: &growth, shown };
    let ms = dear(web, &c);
    let mut l = Lister { a, c, ms, sizes, seen: (0..web.beats.len()).map(|_| Vec::new()).collect() };
    for i in 0..web.files.len() {
        if shown(&web.files[i].path) {
            l.file(i);
        }
    }
    l.stores(&stores);
    l.calls();
    l.again();
    l.entries()
}

/// What each function costs, once the programs, files and services known by
/// their names alone are counted too.
fn dear(web: &Web, c: &Costs) -> Vec<f64> {
    let mut own = vec![0.0f64; web.beats.len()];
    for (i, file) in web.files.iter().enumerate() {
        for w in file.bulk.iter().filter(|w| !w.at.once && !w.at.rare) {
            let f = web.id(i, w.at.fun);
            own[f] += w.work.cost() * c.turns(f, &w.at).0.min(200.0);
        }
    }
    let mut now = own.clone();
    for _ in 0..6 {
        let mut next = own.clone();
        for e in &web.edges {
            let at = web.at(e);
            if !at.once && !at.rare && at.pace.is_none() && !c.apart(e.to) {
                next[e.from] = (next[e.from] + now[e.to] * c.turns(e.from, at).0.min(5000.0) * if web.fun(e.to).kept { 0.01 } else { 1.0 }).min(20_000.0);
            }
        }
        now = next;
    }
    now.iter().zip(&c.ms).map(|(a, b)| a + b).collect()
}

fn verb(w: Work) -> &'static str {
    match w {
        Work::ReadFile => "reads a file",
        Work::WriteFile | Work::Append => "writes a file",
        Work::ListFiles | Work::WalkFiles => "lists a folder",
        Work::Copy => "copies or serialises",
        Work::ParseYaml | Work::ParseText => "parses",
        Work::Spawn => "starts a program",
        Work::Connect | Work::Open | Work::OpenLocal => "connects",
        Work::Http => "network",
        Work::Rows => "reads all rows",
        Work::Storage | Work::StoreWrite => "browser storage",
        Work::Layout => "page layout",
        Work::Build => "builds",
        Work::Sort => "sorts",
        Work::Wait => "waits for",
        Work::Text => "goes through a text",
        Work::Search => "searches",
        Work::Remote => "asks",
        Work::Sleep => "sleeps",
    }
}

impl Lister<'_> {
    /// A function without a name is told with the one around it.
    fn home(&self, file: usize, mut fun: usize) -> F {
        // What only an event runs is told apart from who registers it.
        while self.a.web.files[file].funs[fun].lambda && self.a.web.files[file].funs[fun].starts.is_empty() {
            match self.a.web.files[file].funs[fun].inside {
                Some(up) => fun = up,
                None => break,
            }
        }
        self.a.web.id(file, fun)
    }

    /// The loops around a place, as said and as counted.
    fn loops(&self, file: usize, at: &At) -> (f64, String) {
        let f = self.a.web.id(file, at.fun);
        let mut n = 1.0;
        let mut said = Vec::new();
        for t in at.turns.iter().rev() {
            let (level, _) = self.c.size(f, t.level, &t.why, &t.like);
            // A loop on a condition, or a few tries.
            if t.over.is_empty() {
                if level != Level::Fixed {
                    n *= 10.0;
                    said.push("turn".to_owned());
                }
                continue;
            }
            n *= times(level);
            let size = match level {
                Level::Data | Level::Many => " (data)",
                Level::Few | Level::Fixed => " (few)",
                Level::Unknown => "",
            };
            let name = if crate::size::number(&t.over) { "turn".to_owned() } else { cut(&t.over, WORDS) + size };
            if !said.contains(&name) {
                said.push(name);
            }
        }
        (n.min(1e6), said.join(" × "))
    }

    fn put(&mut self, file: usize, at: &At, ms: f64, verb: &'static str, what: String) {
        let (n, over) = self.loops(file, at);
        let less = if at.once { 0.01 } else if at.rare { 0.1 } else { 1.0 };
        let home = self.home(file, at.fun);
        self.seen[home].push(Seen { ms: ms * n * less, verb, what, over, line: at.line, arms: at.arms.clone(), node: at.node });
    }

    fn file(&mut self, i: usize) {
        let web = self.a.web;
        let file: &File = &web.files[i];
        for w in file.costly.iter().chain(&file.minor).chain(&file.bulk) {
            // The object and the name of what is called say enough.
            let text = w.text.split_once('(').filter(|t| !t.0.is_empty()).map_or(w.text.as_str(), |t| t.0);
            let said = match w.work {
                Work::Text | Work::Copy | Work::Sort | Work::ReadFile => text.rsplit(['.', ':']).next().unwrap_or(text),
                _ => text.trim_start_matches("await ").trim_start_matches("new "),
            };
            // Nothing is worth a copy of one small thing, outside of what repeats it.
            let said = cut(said, WORDS);
            let said = match &w.maybe {
                Some(r) => format!("{said} if {r} is a list"),
                None => said,
            };
            self.put(i, &w.at, w.work.cost(), verb(w.work), said);
        }
        for q in file.asks.iter().filter(|q| !q.orm || q.said.verb == Verb::Select || self.a.base.table(&q.said.into).is_some()) {
            let tables: Vec<&String> = q.said.blocks.iter().flat_map(|b| &b.from).map(|f| &f.name).chain([&q.said.into]).filter(|n| !n.is_empty()).collect();
            let real = tables.iter().filter_map(|t| Some((*self.sizes.get(&t.to_ascii_lowercase())?, *t))).max();
            let grows = tables.iter().filter_map(|t| self.a.growth.get(&t.to_ascii_lowercase())).max_by(|a, b| a.rows.total_cmp(&b.rows));
            let rows = real.map_or_else(|| grows.map_or(0.0, |g| g.rows), |r| r.0 as f64);
            let found = plan::reads(&q.said, self.a.base);
            // A where with an equality, or a limit, chooses its rows: not whole.
            let chosen = |r: &plan::Read| q.said.blocks[r.block].limit.is_some() || holds_eq(&q.said.blocks[r.block].cond);
            let whole = found.iter().any(|r| matches!(r.way, Way::Scan | Way::All) && !chosen(r));
            let more = match real {
                Some((n, t)) => format!(" ({t}: {n} row{})", if n == 1 { "" } else { "s" }),
                None if grows.is_some() && whole => " (a table that grows)".into(),
                None => String::new(),
            };
            let scans = found.iter().any(|r| matches!(r.way, Way::Scan | Way::All) && q.said.blocks[r.block].limit.is_none());
            let ms = 0.5 + if scans { rows * 0.0002 } else { 0.0 };
            self.put(i, &q.at, ms, if whole { "reads a table whole:" } else { "query" }, shown_query(&q.text, WORDS + 10) + &more);
        }
        for r in &file.rounds {
            self.put(i, &r.at, 0.0003, "loop", String::new());
        }
        for (at, _) in &file.doubled {
            self.put(i, at, 1.0, "calls itself twice for the same", String::new());
        }
        // One wait after another, where nothing says that they need each other.
        let mut waits: BTreeMap<F, Vec<&Costly>> = BTreeMap::new();
        for w in file.costly.iter().chain(&file.minor).chain(&file.bulk).filter(|w| matches!(w.work, Work::Http | Work::Wait | Work::Remote | Work::Spawn) && w.at.turns.is_empty() && !w.at.rare) {
            waits.entry(self.home(i, w.at.fun)).or_default().push(w);
        }
        for (f, mut group) in waits {
            group.sort_by_key(|w| w.at.node);
            let n = independent(&group);
            if n > 1 {
                self.seen[f].push(Seen { ms: n as f64, verb: "waits one after another:", what: n.to_string(), over: String::new(), line: 0, arms: Vec::new(), node: 0 });
            }
        }
    }

    fn stores(&mut self, stores: &Stores) {
        for (_, t, (file, at)) in stores.read(self.a.web) {
            if (self.a.shown)(&self.a.web.files[*file].path) {
                self.put(*file, at, t.ms(), "reads whole", format!("{} (the program adds to it)", cut(&t.spot.text, WORDS)));
            }
        }
    }

    /// What a function makes others do: in a loop, or for many callers.
    fn calls(&mut self) {
        let web = self.a.web;
        for e in &web.edges {
            let (file, _) = web.place(e.from);
            let at = web.at(e);
            let looped = at.turns.iter().any(|t| !t.over.is_empty());
            let apart = web.fun(e.to).lambda || web.fun(e.to).constant || web.files[e.file as usize].sites[e.site as usize].mention;
            let ms = self.ms[e.to] * if web.fun(e.to).kept { 0.01 } else { 1.0 };
            if apart || !(self.a.shown)(&web.files[file].path) || at.pace.is_some() || ms < if looped { 0.0005 } else { 0.05 } {
                continue;
            }
            let home = self.home(file, at.fun);
            let recv = web.files[e.file as usize].sites[e.site as usize].recv.clone();
            self.put(file, at, ms.min(500.0) * if looped { 1.0 } else { 0.5 }, "runs", self.runs_name(home, e.to, &recv));
        }
        for f in 0..web.beats.len() {
            let from: BTreeSet<F> = web.into[f].iter().map(|e| web.edges[*e as usize].from).collect();
            let (file, fun) = web.place(f);
            if from.len() > 1 && self.ms[f] >= 0.05 && fun != 0 && !web.fun(f).kept && !web.fun(f).constant && (self.a.shown)(&web.files[file].path) {
                let home = self.home(file, fun);
                self.seen[home].push(Seen { ms: self.ms[f].min(200.0) * (from.len() as f64).min(6.0) * 0.3, verb: "callers", what: from.len().to_string(), over: String::new(), line: 0, arms: Vec::new(), node: 0 });
            }
        }
    }

    /// The same function run again for the same thing by one run of another.
    fn again(&mut self) {
        let web = self.a.web;
        let mut left = STEPS;
        let mut roots: Vec<(f64, F)> = (0..web.beats.len()).filter(|f| web.place(*f).1 != 0 && !web.fun(*f).constant && self.ms[*f] >= 0.02 && (self.a.shown)(web.path(*f))).map(|f| (web.beats[f].as_ref().map_or(0.01, |b| b.rate.min(20.0)) * self.ms[f], f)).collect();
        roots.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        for (_, f) in roots {
            for s in twice::same(&self.c, f, 0.01, &mut left) {
                let (file, fun) = web.place(f);
                let home = self.home(file, fun);
                let first_edge = &web.edges[s.ways[0][0] as usize];
                let recv = web.files[first_edge.file as usize].sites[first_edge.site as usize].recv.clone();
                let what = format!("{} ×{}", self.runs_name(home, s.what, &recv), s.ways.len().max(2));
                let (verb, what) = if s.over.is_some() { ("runs for the same", self.runs_name(home, s.what, &recv)) } else { ("runs for the same", what) };
                let over = s.over.as_deref().map_or(String::new(), |o| if crate::size::number(o) { "turn".to_owned() } else { cut(o, WORDS) });
                let at = web.at(&web.edges[s.ways[0][0] as usize]);
                self.seen[home].push(Seen { ms: (s.times - 1.0).max(0.5) * self.ms[s.what] * 2.0, verb, what, over, line: at.line, arms: at.arms.clone(), node: at.node });
            }
        }
    }

    fn called(&self, f: F) -> String {
        cut(self.a.web.name(f).rsplit('.').next().unwrap_or(""), WORDS)
    }

    /// The name of `to` as run by `home`: itself for a recursion, else with what
    /// tells it apart from `home` when both share a name.
    fn runs_name(&self, home: F, to: F, recv: &str) -> String {
        if to == home {
            return "itself".to_owned();
        }
        let (file, fun) = self.a.web.place(to);
        if self.home(file, fun) == home {
            return self.called(to);
        }
        let full = self.a.web.name(to);
        let bare = full.rsplit('.').next().unwrap_or("");
        let own = self.a.web.name(home);
        if bare.is_empty() || bare != own.rsplit('.').next().unwrap_or("") {
            return self.called(to);
        }
        if !recv.is_empty() && !matches!(recv, "." | "this" | "self") {
            return cut(&format!("{recv}.{bare}"), WORDS);
        }
        if !full.is_empty() && full != bare {
            return cut(&full, WORDS);
        }
        format!("{} in {}", cut(bare, WORDS), self.a.web.path(to))
    }

    /// The name of `g` on the line of `f`, with what tells it apart when both
    /// share a name; empty when `g` is `f` itself.
    fn chain_name(&self, g: F, f: F) -> String {
        let web = self.a.web;
        let (file, fun) = web.place(g);
        if self.home(file, fun) == f {
            return String::new();
        }
        let full = web.name(g);
        let bare = full.rsplit('.').next().unwrap_or("");
        if bare.is_empty() {
            return String::new();
        }
        let own = web.name(f);
        if bare != own.rsplit('.').next().unwrap_or("") {
            return cut(bare, 28);
        }
        if !full.is_empty() && full != bare {
            cut(&full, 28)
        } else {
            format!("{} in {}", cut(bare, 28), web.path(g))
        }
    }

    /// `timer 2 s > tick > refresh`: what starts it, then who calls it.
    fn start(&self, f: F, beat: Option<&Beat>) -> String {
        let web = self.a.web;
        let name = |f: F| cut(web.name(f).rsplit('.').next().unwrap_or(""), 28);
        let mut path: Vec<String> = Vec::new();
        let first = match beat {
            Some(b) => {
                let said = cut(b.said.trim_start_matches("a request"), 30);
                for g in b.path.iter().filter(|g| **g != f) {
                    let n = self.chain_name(*g, f);
                    if !n.is_empty() && path.last() != Some(&n) && n != said {
                        path.push(n);
                    }
                }
                let kind = match b.when {
                    When::Timer(s) if s <= 0.0 => "endless loop".to_owned(),
                    When::Timer(s) if s < 1.0 => format!("timer {} ms", (s * 1000.0).round()),
                    When::Timer(s) if s < 120.0 => format!("timer {} s", s.round()),
                    When::Timer(s) => format!("timer {} min", (s / 60.0).round()),
                    When::FrameOnce => "at most once a frame".to_owned(),
                    When::FrameWhile => "frame while".to_owned(),
                    w => format!("{w:?}").to_lowercase(),
                };
                format!("{kind} {said}").trim_end().to_owned()
            }
            None => {
                let mut at = f;
                for _ in 0..3 {
                    let Some(up) = web.into[at].iter().map(|e| web.edges[*e as usize].from).filter(|g| *g != at && web.place(*g).1 != 0).min() else { break };
                    at = up;
                    let n = self.chain_name(at, f);
                    if !n.is_empty() && path.last() != Some(&n) && at != f {
                        path.push(n);
                    }
                }
                path.reverse();
                "start not seen".into()
            }
        };
        let own = web.fun(f);
        if let Some(up) = own.inside.filter(|_| own.lambda && !own.starts.is_empty()) {
            let (file, _) = web.place(f);
            path = vec![format!("registered in {}", name(web.id(file, up)))];
        }
        // The two nearest say where to look; the first one is in the start.
        if path.len() > 2 {
            path.drain(..path.len() - 2);
            path.insert(0, "…".to_owned());
        }
        [first].into_iter().chain(path).collect::<Vec<_>>().join(" > ")
    }

    /// A very long function is told in parts: one line cannot say all it does.
    fn parts(&self, f: F, mut seen: Vec<Seen>) -> Vec<((u32, u32), Vec<Seen>)> {
        let web = self.a.web;
        let (file, fun) = web.place(f);
        let own = web.fun(f);
        let whole = if fun == 0 { self.span(file) } else { (own.line, own.end.max(own.line)) };
        if whole.1 - whole.0 < LONG {
            return vec![(whole, seen)];
        }
        seen.sort_by_key(|s| s.line);
        let mut out: Vec<((u32, u32), Vec<Seen>)> = Vec::new();
        for s in seen {
            let line = s.line.max(whole.0);
            match out.last_mut().filter(|p| line < p.0 .0 + PART) {
                Some(p) => {
                    p.0 .1 = p.0 .1.max(line);
                    p.1.push(s);
                }
                None => out.push(((line, line), vec![s])),
            }
        }
        out
    }

    fn entries(mut self) -> Vec<Entry> {
        let web = self.a.web;
        let mut out = Vec::new();
        for f in 0..web.beats.len() {
            let seen = std::mem::take(&mut self.seen[f]);
            let (file, fun) = web.place(f);
            let beat = web.beats[f].as_ref();
            let path = &web.files[file].path;
            if seen.is_empty() || beat.is_some_and(|b| self.a.remembered(b)) {
                continue;
            }
            let mut rate = beat.map_or(0.01, |b| rate(b.when) * (b.rate / b.when.rate()).clamp(0.001, 1000.0));
            if beat.is_some_and(|b| self.a.byhand(b)) || super::seldom(path) {
                rate *= 0.3;
            }
            if aside(path) {
                rate *= 0.1;
            }
            for (lines, seen) in self.parts(f, seen) {
                let mut kinds: BTreeMap<&'static str, f64> = BTreeMap::new();
                seen.iter().for_each(|s| *kinds.entry(s.verb).or_default() += s.ms);
                out.push(Entry { path: path.clone(), lines, name: if fun == 0 { String::new() } else { web.name(f) }, start: self.start(f, beat), why: said(seen), kinds, rate, weight: 0.0, of: f });
            }
        }
        order(&mut out);
        out
    }

    /// Of the code that is in no function: the lines where something is seen.
    fn span(&self, i: usize) -> (u32, u32) {
        let f = &self.a.web.files[i];
        let own = |at: &At| self.home(i, at.fun) == self.a.web.id(i, 0);
        let lines = || f.costly.iter().chain(&f.minor).chain(&f.bulk).map(|w| &w.at).chain(f.asks.iter().map(|q| &q.at)).chain(f.rounds.iter().map(|r| &r.at)).filter(|a| own(a)).map(|a| a.line);
        (lines().min().unwrap_or(1), lines().max().unwrap_or(1))
    }
}

/// Names told for one kind of work, in one loop.
const NAMES: usize = 5;

/// Each loop once with all that is under it: `each rows (data): runs a, b ×2, query …`.
fn said(seen: Vec<Seen>) -> Vec<String> {
    #[derive(Default)]
    struct Of {
        ms: f64,
        names: BTreeMap<String, (f64, Vec<(Vec<Arm>, NodeId)>)>,
    }
    let mut all: BTreeMap<String, BTreeMap<&'static str, Of>> = BTreeMap::new();
    for s in seen {
        let place = (s.arms.clone(), s.node);
        let of = all.entry(s.over).or_default().entry(s.verb).or_default();
        of.ms += s.ms;
        if !s.what.is_empty() {
            let n = of.names.entry(s.what).or_default();
            n.0 += s.ms;
            n.1.push(place);
        }
    }
    let mut out: Vec<(f64, String)> = Vec::new();
    for (over, verbs) in all {
        let alone = verbs.len() == 1;
        let mut each: Vec<(f64, String)> = verbs.into_iter().filter(|(v, _)| *v != "loop" || alone).map(|(verb, of)| {
            let mut names: Vec<_> = of.names.into_iter().collect();
            names.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0).then_with(|| a.0.cmp(&b.0)));
            let left = names.len().saturating_sub(NAMES);
            let mut text = names.into_iter().take(NAMES).map(|(n, (_, places))| { let k = largest(places.len(), &|a, b| apart(&places[a].0, places[a].1, &places[b].0, places[b].1)); if k > 1 { format!("{n} ×{k}") } else { n } }).collect::<Vec<_>>().join(", ");
            if left > 0 {
                text += &format!(" +{left}");
            }
            let text = if verb == "callers" { format!("{text} callers") } else { format!("{verb} {text}") };
            (of.ms, text.trim_end().to_owned())
        }).collect();
        each.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        if over.is_empty() {
            out.extend(each);
        } else {
            let ms = each.iter().map(|e| e.0).sum();
            let text = each.into_iter().map(|e| e.1).collect::<Vec<_>>().join(", ");
            out.push((ms, if text == "loop" { format!("loop {over}") } else { format!("each {over}: {text}") }));
        }
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    out.into_iter().map(|o| o.1).collect()
}

/// Only one of the two can happen on one path: other arms of one test, or
/// the earlier stands in a branch that leaves before the later.
fn apart(a: &[Arm], a_node: NodeId, b: &[Arm], b_node: NodeId) -> bool {
    let (a, b) = if a_node <= b_node { (a, b) } else { (b, a) };
    a.iter().any(|x| x.leaves && !b.iter().any(|y| y.at == x.at)) || a.iter().any(|x| b.iter().any(|y| x.at == y.at && x.arm != y.arm))
}

/// The most of `n` that can happen together, none conflicting with another:
/// a clique of the things that go together, by connected part.
fn largest(n: usize, conflict: &dyn Fn(usize, usize) -> bool) -> usize {
    let mut seen = vec![false; n];
    let mut total = 0;
    for i in 0..n {
        if seen[i] {
            continue;
        }
        let mut part = vec![i];
        seen[i] = true;
        let mut at = 0;
        while at < part.len() {
            let v = part[at];
            at += 1;
            for u in 0..n {
                if !seen[u] && conflict(v, u) {
                    seen[u] = true;
                    part.push(u);
                }
            }
        }
        total += clique(&part, conflict);
    }
    total
}

fn clique(members: &[usize], conflict: &dyn Fn(usize, usize) -> bool) -> usize {
    if members.len() <= 1 {
        return members.len();
    }
    let together = |a: usize, b: usize| a != b && !conflict(a, b);
    let mut best = 0;
    let mut rest = members.to_vec();
    while let Some(&v) = rest.iter().max_by_key(|&&v| rest.iter().filter(|&&u| together(v, u)).count()) {
        best += 1;
        rest.retain(|&u| together(v, u));
    }
    fn expand(cand: Vec<usize>, depth: usize, best: &mut usize, together: &dyn Fn(usize, usize) -> bool) {
        let (mut order, mut colors, mut left) = (Vec::new(), Vec::new(), cand);
        let mut color = 0;
        while !left.is_empty() {
            color += 1;
            let mut class: Vec<usize> = Vec::new();
            let mut rest: Vec<usize> = Vec::new();
            for v in left {
                if class.iter().all(|&u| !together(v, u)) {
                    class.push(v);
                    order.push(v);
                    colors.push(color);
                } else {
                    rest.push(v);
                }
            }
            left = rest;
        }
        for i in (0..order.len()).rev() {
            if depth + colors[i] <= *best {
                return;
            }
            let v = order[i];
            let next: Vec<usize> = order[..i].iter().copied().filter(|&u| together(v, u)).collect();
            if next.is_empty() {
                *best = (*best).max(depth + 1);
            } else {
                expand(next, depth + 1, best, together);
            }
        }
    }
    expand(members.to_vec(), 0, &mut best, &together);
    best
}

/// The longest set of waits that can happen on one path, of which none
/// reads what another gave, or stands behind an early way out on it.
fn independent(group: &[&Costly]) -> usize {
    largest(group.len(), &|a, b| {
        if a == b {
            return false;
        }
        let (a, b) = if a < b { (a, b) } else { (b, a) };
        group[a].nested.contains(&group[b].at.node) || group[b].nested.contains(&group[a].at.node) || group[a].alongside.contains(&group[b].at.node) || group[b].alongside.contains(&group[a].at.node) || group[b].needs.iter().any(|x| group[a].makes.contains(x)) || apart(&group[a].at.arms, group[a].at.node, &group[b].at.arms, group[b].at.node)
    })
}

/// The place of each among all, for how often it runs, how long it takes and how
/// many lines it has: the three count the same. No number is fitted, for none of
/// the three is known well enough to be weighed.
pub fn order(all: &mut [Entry]) {
    let mut places = vec![0.0; all.len()];
    let long = |e: &Entry| f64::from(e.lines.1 - e.lines.0);
    let by: [&dyn Fn(&Entry) -> f64; 3] = [&|e| e.rate.max(0.003), &|e| e.kinds.values().sum(), &long];
    for f in by {
        let mut at: Vec<(f64, usize)> = all.iter().enumerate().map(|(i, e)| (f(e), i)).collect();
        at.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut n = 0;
        // Those that are equal share the middle of their places.
        for same in at.chunk_by(|a, b| a.0 == b.0) {
            same.iter().for_each(|s| places[s.1] += n as f64 + same.len() as f64 / 2.0);
            n += same.len();
        }
    }
    all.iter_mut().zip(places).for_each(|(e, p)| e.weight = -p);
    all.sort_by(|a, b| b.weight.total_cmp(&a.weight).then_with(|| (&a.path, a.lines).cmp(&(&b.path, b.lines))));
}
