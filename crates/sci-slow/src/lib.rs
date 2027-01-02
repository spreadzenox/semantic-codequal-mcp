//! Work that a maintainer would make faster.
//!
//! `whole` reads the project: its tables and indexes, its queries, who calls
//! them and how often. It tells the queries that read a whole growing table,
//! with the index to add, and the work that a timer, a request, a render or a
//! loop repeats for nothing. Its times are estimates, said as such.
//!
//! The other modules read one loop at a time, in every language. There a finding
//! is a fix with a measured gain, or nothing: `sci-run` executes both versions
//! on growing inputs, compares what they answer and counts what they cost.
#![forbid(unsafe_code)]

pub mod around;
pub mod base;
mod batch;
pub mod edit;
pub mod facts;
pub mod find;
pub mod gain;
mod frame;
mod hoist;
mod io;
mod search;
pub mod size;
mod slice;
pub mod trips;
pub mod whole;
mod words;
mod worth;

pub use worth::seldom;

use edit::Edit;
use facts::{Cx, Shape};
use find::{Cand, What};
use gain::Gain;
use sci_run::{Budget, Verdict};
use sci_uast::{Lang, NodeId, Tree};
use serde::Serialize;
use size::{Level, Size};

/// What the project knows of the calls of this file, when it is resolved.
#[derive(Clone, Debug, Default)]
pub struct Calls {
    /// Full name of the target of a call, by node.
    pub targets: std::collections::HashMap<NodeId, String>,
    /// Relations between models, `(model, name)`, and whether they lead to many.
    pub relations: std::collections::HashMap<(String, String), bool>,
    /// The rows behind a relation, by its name on the other side: their model
    /// and their field that leads back.
    pub related: std::collections::HashMap<String, std::collections::BTreeSet<(String, String)>>,
    /// Relations that some query of the project loads with its rows.
    pub loaded: std::collections::HashSet<String>,
    /// Some query loads relations whose names are computed: any may be loaded.
    pub computed: bool,
    /// Functions that run one query for one key; `None` when the name has
    /// several meanings.
    pub asks: std::collections::HashMap<String, Option<trips::Ask>>,
    /// Rows of a page of the API, when the settings say it.
    pub page: Option<u32>,
    /// Classes that show lists of rows.
    pub listed: std::collections::HashSet<String>,
    /// Functions that do much more with the database than one query.
    pub busy: std::collections::HashSet<String>,
    /// The bases of each class, its traits among them.
    pub extends: std::collections::HashMap<String, Vec<String>>,
    /// What callers give a function's parameter, by (name, place): whether
    /// any caller was seen, whether every one gave a set there, whether one
    /// gave a list there, and the first such caller.
    pub given: std::collections::HashMap<(String, usize), (bool, bool, bool, Option<String>)>,
    /// The shape of a member by (class, member), when every declaration agrees.
    pub members: std::collections::HashMap<(String, String), Shape>,
}

impl Calls {
    /// Adds what a file declares of the database: call it on every file first.
    pub fn learn(&mut self, tree: &Tree, source: &str) {
        self.relations.extend(trips::relations(tree, source));
        for (name, rows) in trips::related(tree, source) {
            self.related.entry(name).or_default().insert(rows);
        }
        self.loaded.extend(trips::loaded(tree, source));
        self.computed |= trips::computed(tree);
        self.listed.extend(frame::listed(tree, source));
        self.page = self.page.or(frame::page(tree, source));
        // What each call gives at each place, set or not.
        let cx = Cx::new(tree, source);
        for id in 0..tree.nodes.len() as NodeId {
            let Some(c) = cx.called(id) else { continue };
            for (pos, a) in c.args.iter().enumerate() {
                let e = self.given.entry((c.name.to_owned(), pos)).or_insert((false, true, false, None));
                e.0 = true;
                e.1 &= search::set_like(&cx, *a);
                if search::list_like(&cx, *a) {
                    e.2 = true;
                    if e.3.is_none() {
                        let h = cx.home(id);
                        if h != 0 && !tree.name(h).is_empty() {
                            e.3 = Some(tree.name(h).to_owned());
                        }
                    }
                }
            }
        }
        for c in (0..tree.nodes.len() as NodeId).filter(|n| tree.node(*n).kind == sci_uast::Kind::Class) {
            for b in tree.with_role(c, sci_uast::Role::Base) {
                let n = tree.node(b);
                let base = source.get(n.start as usize..n.end as usize).unwrap_or("").trim_start_matches(['<', ' ', '\\', ':']);
                let last = |s: &str| s.rsplit([':', '\\']).next().unwrap_or(s).to_owned();
                self.extends.entry(last(tree.name(c))).or_default().push(base.to_owned());
            }
        }
        // What each class declares for its members, for a typed value that reaches them.
        for c in (0..tree.nodes.len() as NodeId).filter(|n| tree.node(*n).kind == sci_uast::Kind::Class) {
            let class = tree.name(c).rsplit(['.', ':', '\\']).next().unwrap_or("").to_owned();
            if class.is_empty() {
                continue;
            }
            let mut spots: Vec<NodeId> = tree.children(c).collect();
            if let Some(body) = tree.child(c, sci_uast::Role::Body) {
                spots.extend(tree.children(body));
            }
            for m in spots {
                let named: Vec<(String, Shape)> = match tree.node(m).kind {
                    sci_uast::Kind::Let | sci_uast::Kind::Assign => {
                        let s = member_shape(&cx, tree.child(m, sci_uast::Role::Type), tree.child(m, sci_uast::Role::Value));
                        tree.with_role(m, sci_uast::Role::Target).map(|x| (tree.name(x).trim_start_matches('$').to_owned(), s)).collect()
                    }
                    sci_uast::Kind::Param => {
                        let s = member_shape(&cx, tree.child(m, sci_uast::Role::Type), tree.child(m, sci_uast::Role::Default));
                        vec![(tree.name(m).trim_start_matches('$').to_owned(), s)]
                    }
                    sci_uast::Kind::Function => match tree.child(m, sci_uast::Role::Type) {
                        Some(ty) => vec![(tree.name(m).to_owned(), member_shape(&cx, Some(ty), None))],
                        None => Vec::new(),
                    },
                    _ => Vec::new(),
                };
                for (name, s) in named {
                    if name.is_empty() || s == Shape::Unknown {
                        continue;
                    }
                    let e = self.members.entry((class.clone(), name)).or_insert(s);
                    if *e != s {
                        *e = Shape::Unknown;
                    }
                }
            }
        }
    }

    /// Adds what was learned elsewhere, of files that come after these.
    pub fn merge(&mut self, other: Self) {
        self.relations.extend(other.relations);
        for (name, rows) in other.related {
            self.related.entry(name).or_default().extend(rows);
        }
        self.loaded.extend(other.loaded);
        self.computed |= other.computed;
        self.listed.extend(other.listed);
        self.page = self.page.or(other.page);
        for (key, (any, all, list, by)) in other.given {
            let e = self.given.entry(key).or_insert((false, true, false, None));
            e.0 |= any;
            e.1 &= all;
            e.2 |= list;
            if e.3.is_none() {
                e.3 = by;
            }
        }
        for (name, bases) in other.extends {
            self.extends.entry(name).or_default().extend(bases);
        }
        for (key, s) in other.members {
            let e = self.members.entry(key).or_insert(s);
            if *e != s {
                *e = Shape::Unknown;
            }
        }
    }

    /// The second pass, once every file was learned: what the functions of a
    /// file ask of the database. Give the results to `ask`.
    pub fn asked(&self, tree: &Tree, source: &str, path: &str) -> Vec<(String, trips::Does)> {
        let mut cx = Cx::new(tree, source);
        cx.project = Some(self);
        trips::asks(&cx, path)
    }

    pub fn ask(&mut self, all: impl IntoIterator<Item = (String, trips::Does)>) {
        for (name, does) in all {
            // A name of one word is that of many functions.
            if matches!(does, trips::Does::Much) && size::words(&name).len() > 1 {
                self.busy.insert(name.clone());
            }
            let one = if let trips::Does::Asks(a) = does { Some(a) } else { None };
            self.asks.entry(name).and_modify(|a| *a = None).or_insert(one);
        }
    }

    /// Does `class` descend from the class of the rows of a library?
    pub(crate) fn is_model(&self, class: &str) -> bool {
        const ROWS: [&str; 9] = ["ApplicationRecord", "ActiveRecord::Base", "Model", "models.Model", "db.Model", "Authenticatable", "Pivot", "Eloquent", "Illuminate\\Database\\Eloquent\\Model"];
        self.above(class).iter().any(|b| ROWS.contains(b) || b.contains("ActiveRecord"))
    }

    /// The bases of a class, and theirs.
    pub(crate) fn above(&self, class: &str) -> Vec<&str> {
        let mut out: Vec<&str> = self.extends.get(class).into_iter().flatten().map(String::as_str).collect();
        let mut i = 0;
        while i < out.len() && out.len() < 40 {
            let last = out[i].rsplit([':', '\\', '.']).next().unwrap_or(out[i]);
            for b in self.extends.get(last).into_iter().flatten() {
                if !out.contains(&b.as_str()) {
                    out.push(b);
                }
            }
            i += 1;
        }
        out
    }
}

/// The shape a declaration gives: its written type first, then its value.
fn member_shape(cx: &Cx, ty: Option<NodeId>, value: Option<NodeId>) -> Shape {
    if let Some(ty) = ty {
        let s = facts::typed(cx.text(ty), cx.t.lang);
        if s != Shape::Unknown {
            return s;
        }
    }
    value.map_or(Shape::Unknown, |v| cx.shape(v))
}

/// Do the original and the fix answer the same?
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Same {
    /// In every invented world tried.
    Checked { worlds: u32 },
    /// The interpreter could not tell.
    Untold { why: String },
}

#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    pub kind: What,
    pub function: String,
    pub line: u32,
    /// Bytes of the costly expression.
    pub start: u32,
    pub end: u32,
    pub message: String,
    pub fix: Vec<Edit>,
    /// Holds the fix true; for the reader to confirm.
    pub provided: Option<String>,
    pub same: Same,
    pub gain: Gain,
    /// The number of elements from which the fix is worth its lines, and the
    /// number to expect here.
    pub pays_from: f64,
    pub expected: f64,
    pub sizes: Vec<Size>,
}

/// Why a candidate was not reported: for whoever tunes this crate.
#[derive(Clone, Debug, Serialize)]
pub struct Silence {
    pub kind: What,
    pub line: u32,
    pub why: String,
}

/// Milliseconds a run must save, at the size to expect, to be worth a line.
const WORTH: f64 = 5.0;
/// In memory, next to the queries and requests of the same page.
const WORTH_HERE: f64 = 20.0;

const SIZES: [usize; 3] = [16, 32, 64];

fn budget() -> Budget {
    Budget { worlds: 32, steps: 600_000, total: 4_000_000, memory: 1 << 26, depth: 30, parameters: 4, inline: false, options: 0, values: false, slips: false }
}

/// What is worth changing in this file.
pub fn findings(tree: &Tree, source: &str, calls: Option<&Calls>) -> Vec<Finding> {
    explained(tree, source, calls, false).0
}

/// The findings, and the reason of each silence. `any_size` also gives the work
/// that grows on data of which nothing says that it is large.
pub fn explained(tree: &Tree, source: &str, calls: Option<&Calls>, any_size: bool) -> (Vec<Finding>, Vec<Silence>) {
    // Written by a tool, for a machine.
    if source.len() > 50_000 && source.len() / source.lines().count().max(1) > 200 {
        return Default::default();
    }
    let mut cx = Cx::new(tree, source);
    cx.project = calls;
    let (mut out, mut silent): (Vec<Finding>, Vec<Silence>) = Default::default();
    let mut done: Vec<(u32, u32)> = Vec::new();
    let mut asked: Vec<(NodeId, String)> = Vec::new();
    let all = find::candidates(&cx);
    let mut left: Vec<Cand> = Vec::new();
    for (c, parts) in find::together(&cx, &all) {
        if parts.is_empty() {
            left.push(c);
            continue;
        }
        // All in one when the whole fix can be checked: in one loop by a run
        // of it, in several by a run of each. Each alone otherwise.
        let whole = if parts.iter().all(|p| p.turn.node == c.turn.node) {
            judge(&cx, &c, any_size)
        } else {
            parts.iter().map(|p| judge(&cx, p, any_size)).collect::<Result<Vec<_>, _>>().map(|mut each| {
                let first = each.swap_remove(0);
                let message = first.message.replacen(&capital(&parts[0].now), &capital(&c.now), 1);
                Finding { message, fix: c.edits.0.clone(), provided: c.provided.clone(), ..first }
            })
        };
        match whole {
            Ok(f) if any_size || worth::quiet(&cx, &c, &all).is_none() => {
                done.extend(parts.iter().map(|p| (tree.node(p.at).start, tree.node(p.at).end)));
                out.push(f);
            }
            Ok(_) => left.extend(parts),
            Err(why) => {
                silent.push(Silence { kind: c.what, line: cx.line(tree.node(c.at).start), why: format!("as one: {why}") });
                left.extend(parts);
            }
        }
    }
    for c in &left {
        let n = tree.node(c.at);
        // One finding for one place, the outermost.
        if done.iter().any(|(a, b)| *a <= n.start && n.end <= *b) {
            continue;
        }
        // The same query, read three times in a turn, is told once.
        let told = c.now.split_once("` runs ").map_or(c.now.clone(), |(_, q)| q.to_owned());
        if trips_of(c.what) && asked.contains(&(c.turn.node, told.clone())) {
            continue;
        }
        if let Some(why) = worth::quiet(&cx, c, &all).filter(|_| !any_size) {
            silent.push(Silence { kind: c.what, line: cx.line(n.start), why: format!("asked only: {why}") });
            continue;
        }
        match judge(&cx, c, any_size) {
            Ok(f) => {
                done.push((n.start, n.end));
                asked.push((c.turn.node, told));
                out.push(f);
            }
            Err(why) => silent.push(Silence { kind: c.what, line: cx.line(n.start), why }),
        }
    }
    out.sort_by_key(|f| f.start);
    // Pages are short, and what stands beside costs as much: for who asks.
    let frames = if any_size { frame::frames(&cx) } else { Vec::new() };
    out.extend(frames.into_iter().filter(|f| !done.iter().any(|(a, b)| *a <= tree.node(f.at).start && tree.node(f.at).end <= *b)).filter_map(|f| shown(&cx, &f)));
    (out, silent)
}

/// One trip per row shown: the framework runs the loop, so the count is its
/// promise and not a measure.
fn shown(cx: &Cx, f: &frame::Frame) -> Option<Finding> {
    let t = cx.t;
    let runs = |n: usize| sci_run::Work { visits: n as u64, asked: n as u64, ..Default::default() };
    let growth = sci_run::Growth { sizes: SIZES.to_vec(), first: SIZES.map(runs).to_vec(), second: vec![Default::default(); SIZES.len()] };
    let kind = if f.relation { What::Relation } else { What::Query };
    let gain = Gain::of(&growth, t.lang, hidden(kind, t.lang))?;
    let pays = gain.pays(1.0)?;
    let n = t.node(f.at);
    Some(Finding {
        kind,
        function: t.name(f.method).to_owned(),
        line: cx.line(n.start),
        start: n.start,
        end: n.end,
        message: format!("{}. {}. Many rows: {}.", capital(&f.now), capital(&f.then), f.why),
        fix: Vec::new(),
        provided: None,
        same: Same::Untold { why: "the framework calls it for each row".into() },
        gain,
        pays_from: pays,
        expected: f.rows,
        sizes: vec![Size { level: Level::Many, why: f.why.clone(), part: false }],
    })
}

fn extension(tree: &Tree, source: &str) -> &'static str {
    match tree.lang {
        Lang::Python => "a.py",
        Lang::JavaScript => "a.js",
        Lang::Go => "a.go",
        Lang::Rust => "a.rs",
        Lang::C => "a.c",
        Lang::Cpp => "a.cpp",
        Lang::CSharp => "a.cs",
        Lang::Java => "a.java",
        Lang::Kotlin => "a.kt",
        Lang::Swift => "a.swift",
        Lang::Ruby => "a.rb",
        Lang::Php => "a.php",
        Lang::TypeScript => {
            let plain = sci_langs::read("a.ts", source).is_some_and(|t| t.nodes.len() == tree.nodes.len() && t.unread == tree.unread);
            if plain { "a.ts" } else { "a.tsx" }
        }
    }
}

/// What one visit costs that the interpreter cannot see, in nanoseconds.
fn hidden(what: What, lang: Lang) -> f64 {
    match what {
        What::Compile => gain::compile(lang),
        // A trip to a database on the same machine, answered at once.
        What::Query | What::Insert | What::Relation => 500_000.0,
        // The database waits for its disk.
        What::Commit => 1_000_000.0,
        // A request to another machine.
        What::Wait => 50_000_000.0,
        _ => 0.0,
    }
}

/// Work done out of the process.
fn trips_of(what: What) -> bool {
    matches!(what, What::Query | What::Insert | What::Relation | What::Commit | What::Wait)
}

fn judge(cx: &Cx, c: &Cand, any_size: bool) -> Result<Finding, String> {
    let t = cx.t;
    let trip = trips_of(c.what);
    let least = c.sizes.iter().min_by_key(|s| s.level).ok_or("no size")?;
    // Ten queries where one would do are seldom what a page waits for.
    let enough = match c.what {
        What::Query | What::Relation | What::Commit => Level::Many,
        // What a person typed in a form is seldom long.
        What::Insert => Level::Data,
        What::Wait => Level::Many,
        _ => Level::Unknown,
    };
    if least.level < if any_size { enough.min(Level::Unknown) } else { enough } {
        return Err(format!("size: {:?} {}", least.level, least.why));
    }
    // Two lists of two hundred are compared in a blink.
    if !trip && !any_size && c.sizes.iter().all(|s| s.level < Level::Data) {
        return Err(format!("size: nothing says it is large {}", least.why));
    }
    if let Some(why) = c.minor.filter(|_| !any_size) {
        return Err(format!("minor: {why}"));
    }
    // The answer is the same by what the library promises, not by a run.
    // A finding with no fix has nothing to run either.
    let apart = trip || c.through.is_some() || c.edits.0.is_empty();
    let none = edit::Edits::default();
    let mut cut = slice::cut(cx, c.turn.node, if apart { &none } else { &c.edits }).ok_or("cannot be cut out")?;
    cut.sized = c.sized.clone();
    let before = cut.slice(cx).ok_or("cannot be cut out")?;
    let watch = before.at(c.through.unwrap_or(c.at)).ok_or("cut out without its cost")?;
    let side = (&before.tree, before.function);
    let fixed = c.edits.apply(cx.src).ok_or("edits overlap")?;
    let after = sci_langs::read(extension(t, cx.src), &fixed).ok_or("language not built in")?;
    if after.unread.len() > t.unread.len() {
        return Err("the fix does not parse".into());
    }
    let run = |other| sci_run::grow(side, other, watch, &SIZES, &budget()).map_err(|e| format!("run: {e}"));
    let (growth, same) = if apart {
        let mut g = run(None)?;
        g.second = vec![Default::default(); SIZES.len()];
        let why = if trip { "the answer comes from elsewhere" } else { "the pattern is written in the source" };
        (g, Same::Untold { why: why.into() })
    } else {
        let cy = Cx::new(&after, &fixed);
        let after = cut.after(&c.edits).slice(&cy).ok_or("the fix cannot be cut out")?;
        let other = (&after.tree, after.function);
        let same = match sci_run::compare(side, other, &Budget { slips: false, ..Budget::default() }) {
            Verdict::Equal { worlds, .. } => Same::Checked { worlds },
            // It compiles or not, whatever the data.
            Verdict::Different { .. } if c.what == What::Compile && c.sizes.len() == 1 => Same::Untold { why: "the pattern is written in the source".into() },
            Verdict::Different { input, left, right, .. } => return Err(format!("differs: {input}: {left} / {right}")),
            Verdict::Mergeable { .. } => return Err("differs by a value".into()),
            Verdict::Hollow { .. } | Verdict::Same => Same::Untold { why: "too little was run".into() },
            Verdict::Unsupported { what } => Same::Untold { why: what },
        };
        (run(Some(other))?, same)
    };
    let gain = Gain::of(&growth, t.lang, hidden(c.what, t.lang)).ok_or("no curve")?;
    let pays = gain.pays(1.0).ok_or_else(|| format!("never pays: {} → {} for 100,000, {} visits", gain::told(gain.at(1e5).0), gain::told(gain.at(1e5).1), growth.first.last().map_or(0, |w| w.visits)))?;
    // Two sizes count as the square that costs the same.
    let expected = c.sizes.iter().map(|s| s.level.usual()).product::<f64>().powf(1.0 / c.sizes.len() as f64);
    // The rows of a query are often those of a page.
    let expected = if trip && least.why.ends_with("is a query") { expected.min(Level::Many.usual()) } else { expected };
    let (now, then) = gain.at(expected);
    let small = now - then < if trip { WORTH } else { WORTH_HERE };
    if small && !any_size {
        return Err(format!("small: {} → {} for {} elements, {:?}", gain::told(now), gain::told(then), thousands(expected), c.sizes.iter().map(|s| s.level).collect::<Vec<_>>()));
    }
    let last = growth.first.last().map_or(0, |w| w.visits);
    if growth.first.first().is_some_and(|w| w.visits * 2 > last) {
        return Err("runs as often for more elements".into());
    }
    let n = t.node(c.at);
    let home = cx.home(c.at);
    let known = c.sizes.iter().max_by_key(|s| s.level).filter(|s| !small && s.level >= Level::Many && !s.why.is_empty());
    // What it would save is only guessed: it chooses what is told, and is not told.
    let because = known.map(|s| format!(" Many elements: {}.", s.why)).unwrap_or_default();
    let message = if c.then.is_empty() {
        format!("{}.{}", capital(&c.now), because)
    } else {
        format!("{}. {}.{because}", capital(&c.now), capital(&c.then))
    };
    Ok(Finding {
        kind: c.what,
        function: if home == 0 { String::new() } else { t.name(home).to_owned() },
        line: cx.line(n.start),
        start: n.start,
        end: n.end,
        message,
        fix: c.edits.0.clone(),
        provided: c.provided.clone(),
        same,
        gain,
        pays_from: pays,
        expected,
        sizes: c.sizes.clone(),
    })
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}

fn thousands(n: f64) -> String {
    // Two digits are all that is known.
    let p = 10f64.powi((n.max(1.0).log10().floor() as i32 - 1).max(0));
    let s = format!("{:.0}", (n / p).round() * p);
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}
