//! Candidates: every piece of work that costs, with what repeats it. Nothing is
//! judged here and nothing is worded for a reader: each one carries the signs
//! by which another step chooses. What is unknown is a sign, not a reason to
//! be silent; only a kept answer and what runs once without a loop are left out.
use super::alerts::{All, Place};
use super::cost::Costs;
use super::facts::{At, Turn};
use super::link::{Beat, F};
use super::starts::When;
use super::stores::Stores;
use super::{tables, twice};
use crate::base::plan::{self, Way};
use crate::base::sql::Verb;
use crate::size::{aside, words, Level};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// A call or a loop on the way, with the first line of its function.
#[derive(Clone, Debug, Serialize)]
pub struct Step {
    #[serde(flatten)]
    pub place: Place,
    pub from: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Pair {
    pub kind: &'static str,
    /// The work as it is written.
    pub text: String,
    /// Where the work is; for the same work done twice, each call.
    pub places: Vec<Place>,
    /// From what starts it down to the work.
    pub chain: Vec<Step>,
    /// What starts it, and how often.
    pub when: String,
    /// The loops around it, the outermost first.
    pub over: Vec<Loop>,
    /// What is known to grow, and how; empty when nothing says so.
    pub grows: String,
    pub signs: BTreeMap<&'static str, f64>,
    /// Milliseconds of one run times runs in a second: the order without a model.
    pub weight: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Loop {
    pub over: String,
    /// How long, as far as the source says.
    pub size: String,
}

type Signs = BTreeMap<&'static str, f64>;

/// The same functions and lines are read once, however many calls lead there.
const STEPS: usize = 3_000_000;

pub fn pairs(web: &super::link::Web, shown: &dyn Fn(&str) -> bool) -> Vec<Pair> {
    let base = tables::schema(&web.files);
    let growth = tables::growth(web, &base);
    let a = All { web, base: &base, growth: &growth, shown };
    let stores = Stores::new(web);
    let costs = Costs::new(web, &base, &stores);
    let mut out = a.alone(&costs, &stores);
    out.extend(a.twice(&costs));
    // The same line and the same kind, once: the dearest way there.
    out.sort_by(|a, b| b.weight.total_cmp(&a.weight).then_with(|| key(a).cmp(&key(b))));
    let mut seen = BTreeSet::new();
    out.retain(|p| seen.insert((p.places[0].path.clone(), p.places[0].line, p.kind)));
    out
}

fn key(p: &Pair) -> (&str, u32, &str, &str) {
    (&p.places[0].path, p.places[0].line, p.kind, &p.text)
}

fn log(x: f64) -> f64 {
    ((x.max(1e-6)).log10() * 100.0).round() / 100.0
}

fn has(text: &str, all: &[&str]) -> bool {
    words(text).iter().any(|w| all.contains(&w.as_str()))
}

fn yes(b: bool) -> f64 {
    b as u8 as f64
}

/// One piece of work, before it is known what repeats it.
struct Piece<'a> {
    file: usize,
    at: &'a At,
    kind: &'static str,
    text: String,
    ms: f64,
    grows: String,
    signs: Signs,
}

/// The same once its way is known.
struct Found {
    kind: &'static str,
    text: String,
    places: Vec<Place>,
    chain: Vec<Step>,
    over: Vec<Loop>,
    grows: String,
    at: F,
}

fn loops(c: &Costs, turns: &[(F, &Turn)]) -> Vec<Loop> {
    turns.iter().filter(|t| !t.1.over.is_empty()).map(|(f, t)| {
        let (level, why) = c.size(*f, t.level, &t.why, &t.like);
        let size = match level {
            Level::Fixed => "fixed in the code".to_owned(),
            Level::Few => "a handful".to_owned(),
            Level::Unknown => "length not known".to_owned(),
            _ if why.is_empty() => "looks like data".to_owned(),
            _ => why,
        };
        Loop { over: if crate::size::number(&t.over) { "turn".to_owned() } else { t.over.clone() }, size }
    }).collect()
}

impl All<'_> {
    fn alone(&self, c: &Costs, stores: &Stores) -> Vec<Pair> {
        let mut all: Vec<Piece> = Vec::new();
        for (i, file) in self.web.files.iter().enumerate().filter(|(i, _)| self.visible(*i)) {
            for w in file.costly.iter().chain(&file.minor) {
                use super::work::Work::*;
                let kind = match w.work {
                    ReadFile => "read",
                    WriteFile | Append => "write",
                    ListFiles | WalkFiles => "folder",
                    Copy => "copy",
                    ParseYaml | ParseText => "parse",
                    Spawn => "process",
                    Connect | Open | OpenLocal => "connect",
                    Http => "network",
                    Rows => "rows",
                    Storage | StoreWrite => "storage",
                    Layout => "layout",
                    Build => "build",
                    Sort => "sort",
                    Wait | Sleep | Remote => "wait",
                    Text | Search => "loop",
                };
                let signs = Signs::from([("fixed", yes(w.fixed)), ("walk", yes(w.work == WalkFiles)), ("yaml", yes(w.work == ParseYaml)), ("append", yes(w.work == Append)), ("place_known", yes(w.on.as_ref().is_some_and(|t| !t.moves))), ("dated", yes(self.dated(i, &w.at)))]);
                all.push(Piece { file: i, at: &w.at, kind, text: w.text.clone(), ms: w.work.cost(), grows: String::new(), signs });
            }
            // `polling.delete(frame)` is a query only when `polling` is a table.
            for q in file.asks.iter().filter(|q| !q.orm || q.said.verb == Verb::Select || self.base.table(&q.said.into).is_some()) {
                all.push(self.query(i, q));
            }
            for r in &file.rounds {
                let deep = r.at.turns.iter().filter(|t| !t.over.is_empty()).count();
                let text = r.at.turns.first().map_or(String::new(), |t| t.over.clone());
                all.push(Piece { file: i, at: &r.at, kind: "loop", text, ms: 0.0003, grows: String::new(), signs: Signs::from([("nested", deep as f64), ("picks", yes(r.picks))]) });
            }
            for (at, text) in &file.doubled {
                all.push(Piece { file: i, at, kind: "doubles", text: text.clone(), ms: 1.0, grows: String::new(), signs: Signs::new() });
            }
        }
        for (_, t, (file, at)) in stores.read(self.web) {
            if self.visible(*file) {
                all.push(Piece { file: *file, at, kind: "store", text: t.spot.text.clone(), ms: t.ms(), grows: "the program adds to it".into(), signs: Signs::from([("page", yes(t.page))]) });
            }
        }
        all.into_iter().filter_map(|p| self.pair(c, p)).collect()
    }

    fn query<'q>(&self, file: usize, q: &'q super::facts::Ask) -> Piece<'q> {
        let near = self.base.engine == crate::base::Engine::Sqlite;
        let reads = plan::reads(&q.said, self.base);
        let table = q.said.blocks.iter().flat_map(|b| &b.from).filter_map(|f| self.growth.get(&f.name.to_ascii_lowercase())).max_by(|a, b| a.rows.total_cmp(&b.rows));
        let rows = table.map_or(0.0, |g| g.rows);
        let whole = reads.iter().any(|r| matches!(r.way, Way::Scan | Way::All));
        let ms = if near { 0.2 } else { 1.0 } + if whole { rows * 0.0002 } else { 0.0 };
        let signs = Signs::from([
            ("writes", yes(q.said.verb != Verb::Select)),
            ("orm", yes(q.orm)),
            ("table_known", yes(rows > 0.0)),
            ("rows_log", log(rows.max(1.0))),
            ("scan", yes(reads.iter().any(|r| r.way == Way::Scan))),
            ("all_rows", yes(reads.iter().any(|r| r.way == Way::All))),
            ("one_row", yes(!reads.is_empty() && reads.iter().all(|r| r.way == Way::One))),
            ("limited", yes(q.said.blocks.iter().any(|b| b.limit.is_some()))),
            ("totals", yes(q.said.blocks.iter().any(|b| b.totals))),
            ("correlated", yes(reads.iter().any(|r| r.again))),
            ("open_text", yes(q.said.blocks.iter().any(|b| b.open))),
            ("near", yes(near)),
        ]);
        Piece { file, at: &q.at, kind: "query", text: crate::size::short(&q.text), ms, grows: table.map_or(String::new(), |g| g.why.clone()), signs }
    }

    fn pair(&self, c: &Costs, p: Piece) -> Option<Pair> {
        let f = self.web.id(p.file, p.at.fun);
        let beat = self.web.runs(p.file, p.at);
        let looped = p.at.turns.iter().any(|t| !t.over.is_empty()) || beat.as_ref().is_some_and(|b| !b.loops.is_empty());
        let once = beat.as_ref().is_some_and(|b| b.when == When::Once);
        // One loop alone in what runs once is a program, not a waste.
        let nested = p.signs.get("nested").copied().unwrap_or(2.0) > 1.0 || p.signs.get("picks") == Some(&1.0);
        if p.at.once || once && !(looped && nested) || beat.as_ref().is_some_and(|b| self.remembered(b)) {
            return None;
        }
        let mut signs = p.signs;
        let place = self.place(p.file, p.at);
        let (chain, turns) = self.way(f, beat.as_ref(), p.at, &mut signs);
        let over = loops(c, &turns);
        self.repeated_by(c, f, beat.as_ref(), &turns, &mut signs);
        let file = &self.web.files[p.file];
        // The same kind of work, elsewhere in the same function.
        let same = file.costly.iter().chain(&file.minor).filter(|w| w.at.fun == p.at.fun && w.at.node != p.at.node).count() + file.asks.iter().filter(|q| q.at.fun == p.at.fun && q.at.node != p.at.node).count();
        signs.extend([("others_in_function", same.min(20) as f64), ("tested", yes(p.at.tested)), ("rare", yes(p.at.rare)), ("ms_log", log(p.ms)), ("function_ms_log", log(c.ms[f])), ("function_acts", yes(c.acts[f])), ("function_reads", yes(c.reads[f]))]);
        let rate = beat.as_ref().map_or_else(|| 0.01 * super::link::turns(p.at), |b| b.rate);
        Some(self.finish(Found { kind: p.kind, text: p.text, places: vec![place], chain, over, grows: p.grows, at: f }, beat, signs, rate * p.ms))
    }

    fn finish(&self, found: Found, beat: Option<Beat>, mut signs: Signs, weight: f64) -> Pair {
        let Found { kind, text, places, mut chain, over, grows, at } = found;
        // Nobody seen to start it: at least the highest function that leads there.
        let top = self.top(at);
        if beat.is_none() && top != at {
            let (file, _) = self.web.place(top);
            let line = self.web.fun(top).line;
            chain.insert(0, Step { place: Place { path: self.web.files[file].path.clone(), line, function: self.name(top) }, from: line });
        }
        let by_hand = beat.as_ref().is_some_and(|b| self.byhand(b)) || beat.is_none() && has(&places[0].path, super::often::SELDOM);
        // A page for debugging is drawn at each render too, but seldom opened.
        let weight = if by_hand { weight / 10.0 } else { weight };
        signs.insert("weight_log", log(weight));
        signs.insert("by_hand", yes(by_hand));
        signs.insert("changes", yes(beat.as_ref().is_some_and(super::often::changes)));
        signs.insert("aside", yes(aside(&places[0].path)));
        signs.insert("js", yes(places[0].path.rsplit('.').next().is_some_and(|e| matches!(e, "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "vue" | "svelte"))));
        signs.insert("python", yes(places[0].path.ends_with(".py")));
        Pair { kind, text, places, chain, when: self.when(beat.as_ref().map(|b| Beat { loops: Vec::new(), path: b.path[..1].to_vec(), ..b.clone() }).as_ref()), over, grows, signs, weight }
    }

    /// When nothing is seen to start it: the highest function that leads there.
    fn top(&self, f: F) -> F {
        let mut at = f;
        for _ in 0..8 {
            let Some(up) = self.web.into[at].iter().map(|e| self.web.edges[*e as usize].from).filter(|g| *g != at && self.web.place(*g).1 != 0).min() else { break };
            at = up;
        }
        at
    }

    /// The calls from the start down to `f`, and all the loops crossed.
    fn way<'w>(&'w self, f: F, beat: Option<&Beat>, at: &'w At, signs: &mut Signs) -> (Vec<Step>, Vec<(F, &'w Turn)>) {
        let mut chain = Vec::new();
        let mut turns: Vec<(F, &Turn)> = Vec::new();
        let (mut handed, mut tested, mut rare, mut kept) = (0, 0, 0, 0);
        for w in beat.map_or(&[][..], |b| &b.path).windows(2) {
            let Some(e) = self.web.out[w[0]].iter().map(|e| &self.web.edges[*e as usize]).filter(|e| e.to == w[1]).min_by_key(|e| (self.web.at(e).once, self.web.at(e).rare)) else { continue };
            let a = self.web.at(e);
            handed += self.web.files[e.file as usize].sites[e.site as usize].mention as u32;
            tested += a.tested as u32;
            rare += a.rare as u32;
            kept += (a.once || self.web.fun(w[1]).kept) as u32;
            turns.extend(a.turns.iter().rev().map(|t| (w[0], t)));
            chain.push(Step { place: self.place(e.file as usize, a), from: self.web.fun(w[0]).line });
        }
        turns.extend(at.turns.iter().rev().map(|t| (f, t)));
        chain.push(Step { place: self.place(self.web.place(f).0, at), from: self.web.fun(f).line });
        signs.extend([("depth", chain.len() as f64), ("handed_over", handed as f64), ("tests_on_way", tested as f64), ("errors_on_way", rare as f64), ("kept_on_way", kept as f64), ("callers", self.web.into[f].len().min(50) as f64)]);
        (chain, turns)
    }

    /// What repeats it: the start, and the loops with what is known of them.
    fn repeated_by(&self, c: &Costs, f: F, beat: Option<&Beat>, turns: &[(F, &Turn)], signs: &mut Signs) {
        let at = |w: &str| yes(beat.is_some_and(|b| format!("{:?}", b.when).starts_with(w)));
        signs.extend([("at_frame", at("Frame")), ("at_input", at("Input")), ("at_timer", at("Timer")), ("at_render", at("Render")), ("at_request", at("Request")), ("at_message", at("Message")), ("at_job", at("Job")), ("at_act", at("Act")), ("at_open", at("Open")), ("at_once", at("Once")), ("start_unknown", yes(beat.is_none()))]);
        signs.insert("seconds_log", beat.map_or(0.0, |b| if let When::Timer(s) = b.when { log(s.max(0.01)) } else { 0.0 }));
        signs.insert("seconds_unknown", yes(beat.is_some_and(|b| b.when == When::Timer(0.0))));
        signs.insert("rate_log", beat.map_or(-3.0, |b| log(b.rate)));
        let real: Vec<_> = turns.iter().filter(|t| !t.1.over.is_empty()).collect();
        let level = |t: &(F, &Turn)| c.size(t.0, t.1.level, &t.1.why, &t.1.like).0;
        let number = |l: Level| match l { Level::Fixed => 0.0, Level::Few => 1.0, Level::Unknown => 2.0, Level::Many => 3.0, Level::Data => 4.0 };
        signs.insert("loops", real.len() as f64);
        signs.insert("loops_here", real.iter().filter(|t| t.0 == f).count() as f64);
        signs.insert("longest", real.iter().map(|t| number(level(t))).fold(-1.0, f64::max));
        signs.insert("nearest", real.last().map_or(-1.0, |t| number(level(t))));
        signs.insert("open_loops", turns.iter().filter(|t| t.1.over.is_empty()).count() as f64);
        signs.insert("size_unknown", yes(real.iter().any(|t| level(t) == Level::Unknown)));
        signs.insert("size_bound", yes(real.iter().any(|t| level(t) <= Level::Few)));
        signs.insert("retries", yes(turns.iter().any(|t| has(&t.1.over, &["retry", "retries", "attempt", "attempts", "tries"]))));
        signs.insert("pages", yes(turns.iter().any(|t| has(&t.1.over, &["page", "pages", "batch", "batches", "chunk", "chunks", "cursor"]))));
        signs.insert("work_moves", yes(real.last().is_some_and(|t| t.1.moves)));
    }

    /// The same function run again for the same thing by one run of another.
    fn twice(&self, c: &Costs) -> Vec<Pair> {
        let mut roots: Vec<(f64, F)> = (0..self.web.beats.len()).filter(|f| {
            let (i, j) = self.web.place(*f);
            j != 0 && !self.web.fun(*f).constant && c.ms[*f] >= 0.5 && self.visible(i)
        }).map(|f| (self.web.beats[f].as_ref().map_or(0.01, |b| b.rate.min(20.0)) * c.ms[f], f)).collect();
        roots.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut best: BTreeMap<F, (f64, twice::Same)> = BTreeMap::new();
        let mut left = STEPS;
        for (_, f) in roots {
            let rate = self.web.beats[f].as_ref().map_or(0.01, |b| b.rate.min(20.0));
            for s in twice::same(c, f, 0.2, &mut left) {
                let w = rate * (s.times - 1.0) * c.ms[s.what];
                if best.get(&s.what).is_none_or(|x| x.0 < w) {
                    best.insert(s.what, (w, s));
                }
            }
        }
        best.into_values().filter_map(|(weight, s)| {
            let beat = self.web.beats[s.root].clone();
            let first: Vec<_> = s.ways.iter().filter_map(|w| Some(&self.web.edges[*w.first()? as usize])).collect();
            let mut signs = Signs::from([("times_log", log(s.times)), ("ways", s.ways.len() as f64), ("way_longest", s.ways.iter().map(Vec::len).max().unwrap_or(0) as f64), ("by_loop", yes(s.over.is_some())), ("what_ms_log", log(c.ms[s.what])), ("what_acts", yes(c.acts[s.what])), ("what_reads", yes(c.reads[s.what]))]);
            let at = self.web.at(first.first()?);
            let (mut chain, turns) = self.way(s.root, beat.as_ref(), at, &mut signs);
            let over = loops(c, &turns);
            self.repeated_by(c, s.root, beat.as_ref(), &turns, &mut signs);
            let mut places: Vec<Place> = first.iter().map(|e| self.place(e.file as usize, self.web.at(e))).collect();
            // Down to the calls that ask for the same.
            for e in s.ways.iter().flat_map(|w| &w[1..]).map(|e| &self.web.edges[*e as usize]) {
                chain.push(Step { place: self.place(e.file as usize, self.web.at(e)), from: self.web.fun(e.from).line });
            }
            let (file, _) = self.web.place(s.what);
            let line = self.web.fun(s.what).line;
            chain.push(Step { place: Place { path: self.web.files[file].path.clone(), line, function: self.name(s.what) }, from: line });
            places.dedup_by(|a, b| a.path == b.path && a.line == b.line);
            places.truncate(6);
            chain.truncate(14);
            Some(self.finish(Found { kind: "again", text: self.name(s.what), places, chain, over, grows: String::new(), at: s.root }, beat, signs, weight))
        }).collect()
    }
}
