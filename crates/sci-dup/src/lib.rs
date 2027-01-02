//! Every duplicate family of a repository, in every language, without a budget.
//!
//! 1. [`Record`]: what a file contributes, computed once per content.
//! 2. Equal digests give exact and renamed copies, and skeletons.
//! 3. [`join`]: every pair of functions at least `alike`, exactly.
//! 4. [`region`]: every run of statements found in two places.
//! 5. `near`: blocks that differ by a few names, values or statements.
//!
//! Nothing is capped. What another family already says is counted in
//! [`Stats`], and code nobody would merge is ranked last, not hidden.
pub mod diff;
pub mod join;
mod near;
pub mod record;
pub mod region;
mod regions;
pub use near::Laid;
pub mod store;
pub mod worth;

pub use diff::{Diff, Lines};
pub use record::{Record, Unit};
pub use store::Log;

use record::{mix, trait_};
use serde::{Deserialize, Serialize};
use std::collections::{BinaryHeap, HashMap, HashSet};
use sci_uast::Tree;

/// Whether lines of a file are asked about.
pub type Only<'a> = &'a (dyn Fn(&str, (u32, u32)) -> bool + Sync);

#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Least share of runs of four tokens in common (Jaccard) for a gapped pair.
    pub alike: f64,
    /// Functions smaller than this are only compared by digest: a handful of
    /// tokens looks like any other handful.
    pub least_tokens: usize,
    pub least_statements: u32,
    /// Shortest copied region, in statements.
    pub region: u32,
    pub threads: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self { alike: 0.5, least_tokens: 30, least_statements: 3, region: 4, threads: 4 }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Whole files.
    File,
    Exact,
    Renamed,
    /// Same skeleton, other outside names.
    Shape,
    Gapped,
    Region,
    /// Functions, classes, files and blocks that do the same job in other words: found by whoever
    /// knows what they mean, not here.
    Job,
    Class,
    Module,
    Block,
}

impl Level {
    /// Whether a place is a stretch of steps, not a whole function.
    pub fn stretch(self) -> bool {
        matches!(self, Level::Region | Level::Class | Level::Module | Level::Block)
    }
}

/// Who would merge it, best first.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rank {
    Code,
    Test,
    /// Short functions with only a skeleton or part of the text in common.
    Weak,
    /// Getters, constructors that only assign, tables of data.
    Boilerplate,
    /// Generated, vendored, or migrations already run.
    Foreign,
    /// Versions of one function, of which a build takes one.
    Either,
}

impl Rank {
    /// Whether its places could be written once.
    pub fn merges(self) -> bool {
        !matches!(self, Rank::Foreign | Rank::Either)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Member {
    pub file: u32,
    pub unit: u32,
    pub lines: (u32, u32),
    /// Steps of a region; those of the function otherwise.
    pub steps: (u32, u32),
    /// How many functions this member stands for (its own copies).
    pub copies: u32,
    /// With the first member: share of runs of four tokens for `Gapped`, share
    /// of equal outside names for `Shape`, share of the length for `Region`.
    pub alike: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Family {
    pub level: Level,
    pub rank: Rank,
    pub statements: u32,
    pub members: Vec<Member>,
    /// Pairs of functions it stands for.
    pub pairs: u64,
    pub score: f32,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Stats {
    pub files: usize,
    pub lines: u64,
    pub units: usize,
    pub joined: usize,
    pub grams: usize,
    pub visits: u64,
    pub verified: u64,
    pub gapped_pairs: u64,
    pub steps: usize,
    pub repeats: u64,
    /// Places laid side by side, and the blocks they gave.
    pub seeds: usize,
    pub aligned: usize,
    /// Families left out because a larger one already says it.
    pub covered: u64,
    pub seconds: Vec<(&'static str, f64)>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub families: Vec<Family>,
    pub stats: Stats,
}

pub struct File {
    pub path: String,
    pub record: Record,
}

#[derive(Default)]
pub struct Index {
    pub files: Vec<File>,
}

/// Whether the path alone says test code.
pub fn is_test(path: &str) -> bool {
    sci_uast::is_test(path)
}

/// What the path says of every function below it.
pub fn path_traits(path: &str) -> u16 {
    let place = sci_uast::place(path);
    let path = &*place;
    let lower = path.to_lowercase().replace('\\', "/");
    let (dirs, file) = lower.rsplit_once('/').unwrap_or(("", &lower));
    let mut out = 0;
    if sci_uast::is_test(path) {
        out |= trait_::TEST;
    }
    if dirs.split('/').any(|d| {
        matches!(d, "vendor" | "vendors" | "vendored" | "third_party" | "third-party" | "thirdparty" | "node_modules" | "generated"
            | "external" | "externals" | "dist" | "deps" | "3rdparty"
            // History: once run, nobody edits it.
            | "migrations")
    }) || dirs.ends_with("db/migrate") || [".min.", ".pb.", "_pb2", ".g.cs", ".designer.", ".generated.", "_generated", ".bundle.", "-bundle.", "_bundle.", "assemblyinfo."]
        .iter()
        .any(|m| file.contains(m))
    {
        out |= trait_::GENERATED;
    }
    out
}

/// `sub_401A20`, `FUN_00401a20`: named by a decompiler after its place in a
/// program, whose bytes it has to give back. Its copies are not for merging.
fn by_address(name: &str) -> bool {
    let name = name.rsplit(['.', ':']).next().unwrap_or(name);
    ["sub_", "func_", "FUN_", "fcn_", "fn_"].iter().filter_map(|p| name.strip_prefix(p)).any(|at| {
        (6..=16).contains(&at.len()) && at.bytes().all(|b| b.is_ascii_hexdigit()) && at.bytes().any(|b| b.is_ascii_digit())
    })
}

/// Dense numbers for equal keys.
struct Classes {
    of: Vec<u32>,
    members: Vec<Vec<u32>>,
}

fn classes(keys: impl Iterator<Item = Option<u64>>) -> Classes {
    let mut known = HashMap::new();
    let mut out = Classes { of: Vec::new(), members: Vec::new() };
    for (i, key) in keys.enumerate() {
        out.of.push(match key {
            None => u32::MAX,
            Some(key) => {
                let next = out.members.len() as u32;
                let class = *known.entry(key).or_insert(next);
                if class == next {
                    out.members.push(Vec::new());
                }
                out.members[class as usize].push(i as u32);
                class
            }
        });
    }
    out
}

struct Edge {
    pairs: u64,
    alike: f32,
    a: u32,
    b: u32,
}

/// All functions of all files, under one number.
struct World<'a> {
    files: &'a [File],
    at: Vec<(u32, u32)>,
    first: Vec<u32>,
    traits: Vec<u16>,
}

impl World<'_> {
    fn unit(&self, u: u32) -> &Unit {
        let (f, i) = self.at[u as usize];
        &self.files[f as usize].record.units[i as usize]
    }
    fn parent(&self, u: u32) -> u32 {
        self.first[self.at[u as usize].0 as usize] + self.unit(u).parent
    }
    fn module(&self, u: u32) -> u32 {
        self.first[self.at[u as usize].0 as usize]
    }
    fn inside(&self, inner: u32, outer: u32) -> bool {
        let mut u = inner;
        loop {
            if u == outer {
                return true;
            }
            let p = self.parent(u);
            if p == u {
                return false;
            }
            u = p;
        }
    }
    fn rank(&self, u: u32) -> Rank {
        let t = self.traits[u as usize];
        if t & trait_::GENERATED != 0 {
            Rank::Foreign
        } else if t & (trait_::TRIVIAL | trait_::ASSIGNS | trait_::TABLE) != 0 {
            Rank::Boilerplate
        } else if t & trait_::TEST != 0 {
            Rank::Test
        } else {
            Rank::Code
        }
    }
    fn member(&self, u: u32, copies: usize, alike: f32) -> Member {
        let (file, unit) = self.at[u as usize];
        let x = self.unit(u);
        Member { file, unit, lines: x.lines, steps: x.steps, copies: copies as u32, alike }
    }
}

/// In fewer statements, the outside names that differ are all there is to say:
/// of 17 such pairs read, none was worth merging.
const SHAPE_STATEMENTS: u32 = 4;
/// Below this size a gapped pair needs `SHORT_ALIKE`: between 0.5 and 0.7, 5 of
/// 17 short pairs read were worth merging, 13 of 17 longer ones.
const GAPPED_STATEMENTS: u32 = 8;
const SHORT_ALIKE: f32 = 0.7;

/// Merging needs two places, so the second best decides.
fn second(ranks: impl Iterator<Item = Rank>) -> Rank {
    let mut all: Vec<Rank> = ranks.collect();
    all.sort_unstable();
    all.get(1).or(all.first()).copied().unwrap_or(Rank::Code)
}

fn choose2(n: u64) -> u64 {
    n * n.saturating_sub(1) / 2
}

impl Index {
    pub fn add(&mut self, path: &str, tree: &Tree, source: &str) {
        self.push(path, Record::of(tree, source));
    }

    pub fn push(&mut self, path: &str, record: Record) {
        self.files.push(File { path: path.to_owned(), record });
    }

    /// What `b` changes in `a`.
    pub fn diff(&self, level: Level, a: &Member, b: &Member) -> Diff {
        let side = |m: &Member| {
            diff::Side::new(&self.files[m.file as usize].record, m.unit, level.stretch().then_some(m.steps))
        };
        diff::diff(&side(a), &side(b))
    }

    pub fn name(&self, m: &Member) -> &str {
        let r = &self.files[m.file as usize].record;
        r.text(r.units[m.unit as usize].name)
    }

    fn world(&self) -> World<'_> {
        let mut w = World { files: &self.files, at: Vec::new(), first: Vec::new(), traits: Vec::new() };
        // `x.js` beside `x.min.js` is the readable half of the same build.
        let built: HashSet<String> =
            self.files.iter().filter(|f| f.path.contains(".min.")).map(|f| f.path.replacen(".min.", ".", 1)).collect();
        for (f, file) in self.files.iter().enumerate() {
            w.first.push(w.at.len() as u32);
            let built = if built.contains(&file.path) { trait_::GENERATED } else { 0 };
            let path = path_traits(&file.path) | built;
            for (i, u) in file.record.units.iter().enumerate() {
                w.at.push((f as u32, i as u32));
                let lifted = if by_address(file.record.text(u.name)) { trait_::GENERATED } else { 0 };
                w.traits.push(u.traits | path | lifted);
            }
        }
        w
    }

    /// The functions the exact join compares, one per renamed class, with
    /// their bags: public so that a test can referee the join.
    pub fn bags(&self, options: &Options) -> (Vec<u32>, Vec<Vec<u32>>) {
        let w = self.world();
        let renamed = renamed(&w);
        bags(&w, &renamed, options)
    }

    pub fn families(&self, options: &Options) -> Report {
        self.families_of(options, None)
    }

    /// Those with a place that `only` accepts. Pairs of two others are never
    /// compared, which is most of the work: a family then has the places that are
    /// like the one asked about, not those that are only like one of them.
    pub fn families_of(&self, options: &Options, only: Option<Only>) -> Report {
        self.families_from(options, only, None)
    }

    /// The same, sooner when `laid` comes from the last time: it is made that of this one.
    pub fn families_from(&self, options: &Options, only: Option<Only>, mut laid: Option<&mut Laid>) -> Report {
        let mut stats = Stats {
            files: self.files.len(),
            lines: self.files.iter().map(|f| u64::from(f.record.lines)).sum(),
            ..Stats::default()
        };
        let mut clock = std::time::Instant::now();
        let mut lap = |stats: &mut Stats, name| {
            stats.seconds.push((name, clock.elapsed().as_secs_f64()));
            clock = std::time::Instant::now();
        };
        let w = self.world();
        stats.units = w.at.len();
        let mut out = Vec::new();

        // Equal digests.
        let renamed = renamed(&w);
        // A class of equal functions is compared by its first.
        let mut asked: Vec<bool> = (0..w.at.len()).map(|u| only.is_none_or(|only| only(&self.files[w.at[u].0 as usize].path, w.unit(u as u32).lines))).collect();
        for class in &renamed.members {
            let any = class.iter().any(|u| asked[*u as usize]);
            class.iter().for_each(|u| asked[*u as usize] = any);
        }
        let twin = |a: u32, b: u32, of: &[u32]| a != b && of[a as usize] == of[b as usize] && of[a as usize] != u32::MAX;
        for class in renamed.members.iter().filter(|c| c.len() > 1) {
            let first = w.unit(class[0]);
            let module = first.is(trait_::MODULE);
            // The functions around them are copies too: they say it.
            let above: HashSet<u32> = class.iter().map(|u| w.parent(*u)).collect();
            let one = renamed.of[w.parent(class[0]) as usize];
            if !module && above.len() == class.len() && one != u32::MAX
                && above.iter().all(|p| renamed.of[*p as usize] == one)
            {
                stats.covered += 1;
                continue;
            }
            let exact = class.iter().all(|u| w.unit(*u).exact == first.exact);
            out.push(Family {
                level: if module { Level::File } else if exact { Level::Exact } else { Level::Renamed },
                rank: second(class.iter().map(|u| w.rank(*u))),
                statements: first.statements,
                members: class.iter().map(|u| w.member(*u, 1, 1.0)).collect(),
                pairs: choose2(class.len() as u64),
                score: 0.0,
            });
        }

        // Skeletons: one number per shape, over one function per class.
        let first: Vec<bool> = (0..w.at.len() as u32)
            .map(|u| {
                let c = renamed.of[u as usize];
                c != u32::MAX && renamed.members[c as usize][0] == u && !w.unit(u).is(trait_::MODULE)
            })
            .collect();
        let shapes = classes((0..w.at.len() as u32).map(|u| {
            let x = w.unit(u);
            first[u as usize].then(|| mix(x.shape, x.len() as u64))
        }));
        // Every function takes the shape of its class.
        let shape: Vec<u32> = (0..w.at.len())
            .map(|u| match renamed.of[u] {
                u32::MAX => u32::MAX,
                c => shapes.of[renamed.members[c as usize][0] as usize],
            })
            .collect();
        let copies = |u: u32| renamed.members[renamed.of[u as usize] as usize].len();
        let (ids, sets) = bags(&w, &renamed, options);
        lap(&mut stats, "classes");
        stats.joined = ids.len();
        stats.grams = sets.iter().map(Vec::len).sum();
        let sets = join::Sets::new(&sets);
        lap(&mut stats, "sets");
        let slot: HashMap<u32, u32> = ids.iter().enumerate().map(|(i, u)| (*u, i as u32)).collect();
        let near = |a: u32, b: u32| match (slot.get(&a), slot.get(&b)) {
            (Some(a), Some(b)) => sets.alike(*a, *b),
            _ => 0.0,
        };
        // Those that were alike, and still are what they were; the others are looked for.
        let mut still: Vec<(u32, u32, f32)> = Vec::new();
        let mut these: Option<Vec<bool>> = None;
        if let Some(laid) = laid.as_deref_mut() {
            let told = regions::told(&w, &renamed, &laid.files);
            let own = |u: &u32| {
                let (file, unit) = w.at[*u as usize];
                mix(told[file as usize], unit.into())
            };
            let sets: Vec<u64> = ids.iter().map(own).collect();
            let at: HashMap<u64, u32> = sets.iter().enumerate().map(|(i, own)| (*own, i as u32)).collect();
            let now: Vec<Option<u32>> = laid.sets.iter().map(|own| at.get(own).copied()).collect();
            let mut new = vec![true; sets.len()];
            now.iter().flatten().for_each(|i| new[*i as usize] = false);
            still.extend(laid.alike.iter().filter_map(|(a, b, alike)| Some((now[*a as usize]?, now[*b as usize]?, *alike))));
            these = Some(new);
            laid.sets = sets;
        }
        type Edges = (HashMap<(u32, u32), Edge>, Vec<(u32, u32, f32)>);
        let edge = |edges: &mut HashMap<(u32, u32), Edge>, a: u32, b: u32, alike: f32| {
            let (mut a, mut b) = (ids[a as usize], ids[b as usize]);
            if shape[a as usize] > shape[b as usize] {
                std::mem::swap(&mut a, &mut b);
            }
            let e = edges.entry((shape[a as usize], shape[b as usize])).or_insert(Edge { pairs: 0, alike: 0.0, a, b });
            e.pairs += copies(a) as u64 * copies(b) as u64;
            // Ties by number: the answer must not depend on the threads.
            if (alike, e.a, e.b) > (e.alike, a, b) {
                (e.alike, e.a, e.b) = (alike, a, b);
            }
        };
        // Gapped pairs, summed between skeletons: two groups of generated
        // code are one fact, however many pairs they make.
        let (parts, work) = sets.pairs(
            options.alike,
            options.threads,
            these.as_deref(),
            |a, b| {
                let (a, b) = (ids[a as usize], ids[b as usize]);
                (asked[a as usize] || asked[b as usize])
                    && shape[a as usize] != shape[b as usize]
                    && (w.module(a) != w.module(b) || !w.inside(a, b) && !w.inside(b, a))
            },
            Edges::default,
            |(edges, alike), a, b, how| {
                edge(edges, a, b, how);
                alike.push((a, b, how));
            },
        );
        lap(&mut stats, "join");
        let mut edges: HashMap<(u32, u32), Edge> = HashMap::new();
        still.iter().for_each(|(a, b, alike)| edge(&mut edges, *a, *b, *alike));
        let (parts, new): (Vec<_>, Vec<_>) = parts.into_iter().unzip();
        if let Some(laid) = laid.as_deref_mut() {
            still.extend(new.into_iter().flatten());
            laid.alike = still;
        }
        for (key, e) in parts.into_iter().flatten() {
            match edges.entry(key) {
                std::collections::hash_map::Entry::Vacant(v) => {
                    v.insert(e);
                }
                std::collections::hash_map::Entry::Occupied(mut o) => {
                    let o = o.get_mut();
                    o.pairs += e.pairs;
                    if (e.alike, o.a, o.b) > (o.alike, e.a, e.b) {
                        (o.alike, o.a, o.b) = (e.alike, e.a, e.b);
                    }
                }
            }
        }
        (stats.visits, stats.verified) = (work.visits, work.verified);
        stats.gapped_pairs = edges.values().map(|e| e.pairs).sum();
        let linked = |a: u32, b: u32| {
            let (x, y) = (shape[a as usize], shape[b as usize]);
            x != u32::MAX && y != u32::MAX && (x == y || edges.contains_key(&(x.min(y), x.max(y))))
        };
        // Or are the functions around them linked?
        let around = |a: u32, b: u32| {
            let (mut a, mut b) = (a, b);
            loop {
                let (p, q) = (w.parent(a), w.parent(b));
                if p == a || q == b || p == q {
                    return false;
                }
                if linked(p, q) || twin(p, q, &renamed.of) {
                    return true;
                }
                (a, b) = (p, q);
            }
        };
        let mut live: Vec<(&(u32, u32), &Edge)> = edges.iter().collect();
        live.sort_unstable_by_key(|(k, _)| **k);
        let before = live.len();
        live.retain(|(_, e)| !around(e.a, e.b));
        stats.covered += (before - live.len()) as u64;
        let gapped: HashSet<u32> = live.iter().flat_map(|((a, b), _)| [*a, *b]).collect();
        for group in shapes.members.iter().filter(|g| g.len() > 1) {
            let parents: HashSet<u32> = group.iter().map(|u| w.parent(*u)).collect();
            let one = shape[w.parent(group[0]) as usize];
            // A gapped family lists the whole group.
            let told = group.iter().any(|u| gapped.contains(&shape[*u as usize]));
            if told || parents.len() == group.len() && one != u32::MAX && parents.iter().all(|p| shape[*p as usize] == one) {
                stats.covered += 1;
                continue;
            }
            let n: u64 = group.iter().map(|u| copies(*u) as u64).sum();
            let within: u64 = group.iter().map(|u| choose2(copies(*u) as u64)).sum();
            let rank = second(group.iter().map(|u| w.rank(*u)));
            let short = w.unit(group[0]).statements < SHAPE_STATEMENTS;
            out.push(Family {
                level: Level::Shape,
                rank: if short { rank.max(Rank::Weak) } else { rank },
                statements: w.unit(group[0]).statements,
                members: group
                    .iter()
                    .map(|u| w.member(*u, copies(*u), if *u == group[0] { 1.0 } else { agree(&w, group[0], *u) }))
                    .collect(),
                pairs: choose2(n) - within,
                score: 0.0,
            });
        }

        stars(&live, |centre, spokes, pairs| {
            let mut spokes: Vec<&Edge> = spokes.iter().map(|e| live[*e].1).collect();
            spokes.sort_by(|a, b| b.alike.total_cmp(&a.alike).then((a.a, a.b).cmp(&(b.a, b.b))));
            let end = |e: &Edge| if shape[e.a as usize] == centre { (e.a, e.b) } else { (e.b, e.a) };
            let first = end(spokes[0]).0;
            let mut members = vec![w.member(first, copies(first), 1.0)];
            // Whole groups: a skeleton is not told a second time.
            let mut group = |s: u32| {
                let of = shapes.members[s as usize].iter().filter(|u| **u != first);
                let mut of: Vec<Member> = of.map(|u| w.member(*u, copies(*u), near(first, *u))).collect();
                of.sort_by(|a, b| b.alike.total_cmp(&a.alike));
                members.extend(of);
            };
            group(centre);
            spokes.iter().for_each(|e| group(shape[end(e).1 as usize]));
            let of = |m: &Member| w.first[m.file as usize] + m.unit;
            // A function and the block it hands over are one place: `fun f() = run { … }`.
            let units: Vec<u32> = members.iter().map(of).collect();
            let within = |u: u32| units.iter().any(|o| *o != u && w.module(*o) == w.module(u) && w.inside(u, *o));
            if within(units[0]) {
                members.retain(|m| !within(of(m)));
                members.sort_by_key(|m| (m.file, m.unit));
                let first = of(&members[0]);
                members.iter_mut().for_each(|m| m.alike = if of(m) == first { 1.0 } else { near(first, of(m)) });
                members[1..].sort_by(|a, b| b.alike.total_cmp(&a.alike));
            } else {
                members.retain(|m| !within(of(m)));
            }
            if members.len() < 2 {
                return;
            }
            let statements = members.iter().map(|m| w.unit(of(m)).statements).min().unwrap_or(0);
            let rank = |m: &Member| {
                let weak = statements < GAPPED_STATEMENTS && m.alike < SHORT_ALIKE;
                if weak { w.rank(of(m)).max(Rank::Weak) } else { w.rank(of(m)) }
            };
            out.push(Family {
                level: Level::Gapped,
                rank: second(members.iter().map(rank)),
                statements,
                pairs,
                members,
                score: 0.0,
            });
        });
        lap(&mut stats, "stars");

        regions::regions(&w, &renamed, &asked, options, &mut stats, &|a, b| linked(a, b) || around(a, b), laid, &mut out);
        if let Some(only) = only {
            out.retain(|f| f.members.iter().any(|m| only(&self.files[m.file as usize].path, m.lines)));
        }
        lap(&mut stats, "regions");
        for f in &mut out {
            f.score = score(f);
        }
        out.sort_by(|a, b| {
            a.rank.cmp(&b.rank).then(b.score.total_cmp(&a.score)).then_with(|| {
                let key = |f: &Family| (f.level, f.members[0].file, f.members[0].lines, f.members.len());
                key(a).cmp(&key(b))
            })
        });
        lap(&mut stats, "rank");
        Report { families: out, stats }
    }
}

/// Statements a merge would remove, tempered by how much the copies differ.
fn score(f: &Family) -> f32 {
    let alike = f.members[1..].iter().map(|m| m.alike).sum::<f32>() / f.members[1..].len().max(1) as f32;
    let others = f.members.iter().map(|m| m.copies).sum::<u32>().saturating_sub(1);
    f.statements as f32 * (others as f32).sqrt() * alike * alike
}

fn renamed(w: &World) -> Classes {
    classes((0..w.at.len() as u32).map(|u| {
        let x = w.unit(u);
        // `void setup() {}`: there is nothing in it to be the same.
        (!x.is_empty() && x.statements > 0)
            // A file and a function are never the same thing.
            .then(|| mix(x.renamed, (x.len() as u64) << 1 | u64::from(x.is(trait_::MODULE))))
    }))
}

fn bags(w: &World, renamed: &Classes, options: &Options) -> (Vec<u32>, Vec<Vec<u32>>) {
    let ids: Vec<u32> = renamed
        .members
        .iter()
        .map(|c| c[0])
        .filter(|u| {
            let x = w.unit(*u);
            !x.is(trait_::MODULE) && x.len() >= options.least_tokens && x.statements >= options.least_statements
        })
        .collect();
    let slices: Vec<&[u32]> = ids.chunks(256).collect();
    let sets = parallel(options.threads, &slices, |part, out: &mut Vec<Vec<u32>>| out.extend(part.iter().map(|u| w.files[w.at[*u as usize].0 as usize].record.grams(w.unit(*u)))));
    let sets = sets.into_iter().flatten().collect();
    (ids, sets)
}

/// Share of the outside names two functions of one skeleton have in common.
fn agree(w: &World, a: u32, b: u32) -> f32 {
    let words = |u: u32| {
        let r = &w.files[w.at[u as usize].0 as usize].record;
        let (from, to) = w.unit(u).tokens;
        r.tokens[from as usize..to as usize].iter().map(|t| r.words[*t as usize])
    };
    let (mut same, mut all) = (0, 0);
    for (x, y) in words(a).zip(words(b)) {
        if x.what == record::What::Name || y.what == record::What::Name {
            all += 1;
            same += usize::from(x.named == y.named);
        }
    }
    if all == 0 { 1.0 } else { same as f32 / all as f32 }
}

/// Cover every edge with stars, the largest first: a family always has a
/// member that resembles all the others, unlike a chain of neighbours. An
/// edge between two members of one star is told by it. `each` gets the
/// centre, its spokes, and the pairs of functions the star stands for.
fn stars(edges: &[(&(u32, u32), &Edge)], mut each: impl FnMut(u32, &[usize], u64)) {
    let mut near: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, ((a, b), _)) in edges.iter().enumerate() {
        near.entry(*a).or_default().push(i);
        near.entry(*b).or_default().push(i);
    }
    let mut left: BinaryHeap<(usize, std::cmp::Reverse<u32>)> =
        near.iter().map(|(n, e)| (e.len(), std::cmp::Reverse(*n))).collect();
    let mut used = vec![false; edges.len()];
    while let Some((count, node)) = left.pop() {
        let free: Vec<usize> = near[&node.0].iter().copied().filter(|e| !used[*e]).collect();
        if free.is_empty() {
            continue;
        }
        if free.len() < count {
            left.push((free.len(), node));
            continue;
        }
        let mut pairs = 0;
        let mut take = |e: usize, used: &mut Vec<bool>| {
            if !std::mem::replace(&mut used[e], true) {
                pairs += edges[e].1.pairs;
            }
        };
        let around: HashSet<u32> = free.iter().flat_map(|e| [edges[*e].0 .0, edges[*e].0 .1]).collect();
        free.iter().for_each(|e| take(*e, &mut used));
        for n in &around {
            for e in &near[n] {
                if around.contains(&edges[*e].0 .0) && around.contains(&edges[*e].0 .1) {
                    take(*e, &mut used);
                }
            }
        }
        each(node.0, &free, pairs);
    }
}

/// `work` on each of these slices, on several threads: one result per slice, in order.
fn parallel<T: Sync, R: Default + Send>(threads: usize, slices: &[&[T]], work: impl Fn(&[T], &mut R) + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads.max(1).min(slices.len()) {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(slice) = slices.get(i) else { break };
                let mut out = R::default();
                work(slice, &mut out);
                done.lock().unwrap_or_else(|e| e.into_inner()).push((i, out));
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_else(|e| e.into_inner());
    done.sort_unstable_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

/// Read files in parallel, from `log` when their content is known. Each
/// record is written as soon as it is done. `parse` answers `None` for a file
/// that is not code.
pub fn ingest(
    files: &[(String, std::path::PathBuf)],
    log: Option<&Log>,
    threads: usize,
    parse: impl Fn(&str, &str) -> Option<Tree> + Sync,
) -> (Index, Ingest) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let next = AtomicUsize::new(0);
    let done = std::sync::Mutex::new((Vec::new(), Ingest::default()));
    std::thread::scope(|scope| {
        for _ in 0..threads.max(1) {
            scope.spawn(|| {
                let (mut mine, mut told) = (Vec::new(), Ingest::default());
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((name, path)) = files.get(i) else { break };
                    let Ok(bytes) = std::fs::read(path) else {
                        told.unreadable.push(name.clone());
                        continue;
                    };
                    let source = String::from_utf8_lossy(&bytes);
                    let key = store::key(name, &source);
                    let record = match log.and_then(|l| l.get(&key)) {
                        Some(r) => {
                            told.reused += 1;
                            r
                        }
                        None => {
                            // An adapter that fails must not take the others down.
                            let tree = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| parse(name, &source)));
                            let Ok(tree) = tree else {
                                told.unreadable.push(name.clone());
                                continue;
                            };
                            let Some(tree) = tree else { continue };
                            let r = Record::of(&tree, &source);
                            told.read += 1;
                            if let Some(log) = log {
                                if log.put(key, &r).is_err() {
                                    told.unwritten += 1;
                                }
                            }
                            r
                        }
                    };
                    told.bytes += bytes.len() as u64;
                    mine.push((i, record));
                }
                let mut all = done.lock().unwrap_or_else(|e| e.into_inner());
                all.0.extend(mine);
                all.1.read += told.read;
                all.1.reused += told.reused;
                all.1.unwritten += told.unwritten;
                all.1.bytes += told.bytes;
                all.1.unreadable.extend(told.unreadable);
            });
        }
    });
    let (mut records, mut told) = done.into_inner().unwrap_or_else(|e| e.into_inner());
    // The order of the files, not of the threads.
    records.sort_unstable_by_key(|(i, _)| *i);
    told.unreadable.sort_unstable();
    let mut index = Index::default();
    for (i, record) in records {
        index.push(&files[i].0, record);
    }
    (index, told)
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Ingest {
    pub read: usize,
    pub reused: usize,
    pub unwritten: usize,
    pub bytes: u64,
    pub unreadable: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::is_test;

    #[test]
    fn sources_that_only_tests_have() {
        for path in ["app/src/desktopTest/kotlin/a/Cart.kt", "core/src/auditTest/java/a/Cart.java", "ShopUITests/Cart.swift", "Sources/ShopTestSupport/Cart.swift"] {
            assert!(is_test(path), "{path}");
        }
        for path in ["app/src/latest/kotlin/a/Cart.kt", "app/AbTest/kotlin/a/Cart.kt", "Contests/Cart.swift", "ShopUITests/cart.py"] {
            assert!(!is_test(path), "{path}");
        }
    }
}
