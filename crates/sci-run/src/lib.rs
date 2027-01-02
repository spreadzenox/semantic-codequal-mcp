//! Do two functions behave the same?
//!
//! Both are interpreted, never run: the interpreter knows the universal tree
//! and has no way to open a file, a connection or a process. They start in the
//! same invented world, where a value nobody knows is decided the first time
//! it is read, and where a function nobody knows gives the same answer to the
//! same question. What they return, raise, write and call is compared.
//!
//! An equality is an observation: the functions agreed in every world tried,
//! in more than one way, all that is written in one of them only was run, and
//! a slip there would have been seen.
#![forbid(unsafe_code)]
#![allow(clippy::enum_variant_names, clippy::needless_range_loop, clippy::type_complexity)]

mod align;
mod apart;
pub mod change;
mod dispatch;
mod grow;
mod interp;
mod jvm;
mod kotlin;
mod known;
mod library;
mod more;
mod ops;
mod regex;
mod rules;
mod text;
mod types;
mod value;
mod world;

pub use align::{ParamKind, Parameter};
pub use grow::{grow, Growth, Work};
pub use known::{run, Outcome, Value};

use align::Aligned;
use apart::Apart;
use interp::{Limits, Prog, Run, M};
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, Tree, NONE};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use value::{Flow, Stop, V};
use world::{kind, Names, PathId, World, P};

/// What a comparison may spend. Counted, not timed: the same everywhere.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    /// Worlds compared.
    pub worlds: u32,
    /// Steps of one run.
    pub steps: u64,
    /// Steps of the whole comparison.
    pub total: u64,
    /// Bytes, roughly, of one run.
    pub memory: u64,
    pub depth: u32,
    /// Most parameters a merged function may have.
    pub parameters: usize,
    /// Always run the functions of the file that are called, never only name them.
    pub inline: bool,
    /// How many times the merged function may have a parameter that says which
    /// statements are done, when most are the same.
    pub options: usize,
    /// Whether a value that differs is always said, even if no world showed
    /// that it matters.
    pub values: bool,
    /// Whether an equality also asks that a slip in what differs would have
    /// been seen. Not needed of a rewrite made by a rule known to be right.
    pub slips: bool,
}

impl Default for Budget {
    fn default() -> Self {
        Budget { worlds: 120, steps: 20_000, total: 3_000_000, memory: 1 << 22, depth: 40, parameters: 4, inline: false, options: 0, values: false, slips: true }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Coverage {
    /// Sides of the branches of both functions, and those reached.
    pub branches: usize,
    pub reached: usize,
    /// Expressions really computed, the smaller of the two functions.
    pub operations: usize,
    /// Different outcomes seen.
    pub outcomes: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    /// The same code, whatever its locals are called. What it does was not seen
    /// to vary, or could not be run: nothing more is said.
    Same,
    /// They agreed in every world, with two outcomes at least, and all that
    /// differs between them was run. `assuming` says what was taken for granted.
    Equal { worlds: u32, coverage: Coverage, assuming: Vec<String> },
    /// `input` is a world where `left` and `right` are what they do. `proved`: it
    /// says it all. Else it also holds answers and values made up for what is
    /// not known, and a reader could not see it happen.
    Different { input: String, left: String, right: String, proved: bool },
    /// One function with these parameters does the work of both. `shared`
    /// expressions are written once instead of twice, and the parameters are
    /// used in `places`: many parameters for few shared expressions is a
    /// template, not a duplicate.
    Mergeable { parameters: Vec<Parameter>, shared: usize, places: usize, worlds: u32, coverage: Coverage, assuming: Vec<String> },
    /// Nothing told them apart, and too little was seen to say more.
    Hollow { worlds: u32, coverage: Coverage },
    Unsupported { what: String },
}

type Side<'t> = (&'t Tree, NodeId);

/// How the parameters of the second function are given.
#[derive(Clone, Debug, PartialEq)]
enum Given {
    /// By this parameter of the first function.
    By(usize),
    Default,
    /// By a value of its own.
    Alone,
}

enum Trial {
    /// `same`: the same text, but for the locals. `shown`: what differs was
    /// run, and changed nothing in worlds that did not all end alike. `lonely`:
    /// one refused an input that the other took.
    Agree { worlds: u32, coverage: Coverage, assuming: BTreeSet<String>, local_call: bool, same: bool, shown: bool, lonely: bool, apart: Apart },
    Differ { input: String, left: String, right: String, proved: bool, local_call: bool },
    Unknown { what: String, local_call: bool },
}

thread_local! {
    static STEPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Steps this thread has run since it was last asked: what a comparison costs, the same on every machine.
pub fn steps() -> u64 {
    STEPS.take()
}

/// Compare two functions. Deterministic, bounded, and never panics.
pub fn compare(a: Side<'_>, b: Side<'_>, budget: &Budget) -> Verdict {
    let run = || judge(a, b, budget);
    // The last line of defence of a server that runs this by default.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
        .unwrap_or_else(|_| Verdict::Unsupported { what: "internal error".into() })
}

/// In how many worlds two functions do the same, when a world where they do not ends nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Alike {
    pub same: u32,
    pub differ: u32,
    /// Worlds that broke the contract of both, of one alone, or could not be run.
    pub outside: u32,
    pub lonely: u32,
    pub refused: u32,
    /// Different outcomes among the worlds where they do the same.
    pub outcomes: u32,
    /// Once they were told apart more often than this, no other world is run.
    pub most: u32,
    /// One world where they differed: the input, and what each did there.
    pub example: Option<(String, String, String, bool)>,
}

/// The best of the ways to match their parameters.
pub fn alike(a: Side<'_>, b: Side<'_>, budget: &Budget, most: u32) -> Alike {
    let ok = |(tree, node): Side<'_>| (node as usize) < tree.nodes.len() && tree.node(node).kind == Kind::Function && tree.child(node, Role::Body).is_some();
    let run = || {
        let none = Alike { most, ..Alike::default() };
        let (mut best, mut spent) = (none.clone(), 0);
        for given in pairings(a, b) {
            let mut one = none.clone();
            tried(a, b, &given, None, true, budget, &mut spent, Some(&mut one));
            let share = |x: &Alike| f64::from(x.same) / f64::from((x.same + x.differ + x.lonely).max(1)) * f64::from(x.outcomes.min(4));
            if share(&one) > share(&best) || best == none {
                best = one;
            }
            if spent > budget.total || best.differ + best.lonely == 0 && best.outcomes > 1 {
                break;
            }
        }
        best
    };
    if !ok(a) || !ok(b) {
        return Alike::default();
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or_default()
}

fn judge(a: Side<'_>, b: Side<'_>, budget: &Budget) -> Verdict {
    for (tree, node) in [a, b] {
        let ok = (node as usize) < tree.nodes.len() && tree.node(node).kind == Kind::Function;
        if !ok || tree.child(node, Role::Body).is_none() {
            return Verdict::Unsupported { what: "not a function with a body".into() };
        }
    }
    let aligned = {
        let mut names = Names::default();
        let (mut p, mut q) = (Prog::new(a.0, a.1, &mut names), Prog::new(b.0, b.1, &mut names));
        align::align(&mut p, &mut q, &mut names, 0)
    };
    let mut spent = 0;
    let mut first: Option<Trial> = None;
    let mut others = None;
    'search: for (i, given) in pairings(a, b).into_iter().enumerate() {
        let natural = i == 0;
        for inline in [false, true] {
            if budget.inline && !inline {
                continue;
            }
            let t = trial(a, b, &given, None, inline, budget, &mut spent);
            let local = match &t {
                // Under one name, two functions that are not the same.
                Trial::Agree { local_call: true, .. } | Trial::Unknown { .. } if !inline && *others.get_or_insert_with(|| helpers(a, b)) => true,
                Trial::Agree { coverage, same: true, .. } if coverage.outcomes < 2 => return Verdict::Same,
                Trial::Agree { worlds, coverage, assuming, local_call, same, shown, apart, .. } => {
                    if *same || *shown && noticed([a, b], apart, inline, budget) {
                        let equal = Verdict::Equal {
                            worlds: *worlds,
                            coverage: *coverage,
                            assuming: assuming.iter().cloned().collect(),
                        };
                        // The same code but for a value: no world showed that
                        // it matters, the value is said all the same.
                        let apart = aligned.filter(|al| budget.values && !al.parameters.is_empty());
                        return guarded(a, b, apart.map_or(Some(equal), |al| merge(a, b, al, identity(a, b), false, budget)).unwrap_or(Verdict::Hollow { worlds: *worlds, coverage: *coverage }));
                    }
                    *local_call
                }
                Trial::Differ { local_call, .. } | Trial::Unknown { local_call, .. } => *local_call,
            };
            // With the functions of the file run in place, a difference is a real
            // one and not an unknown call facing its own body: that answer wins.
            if inline && natural || matches!(first, None | Some(Trial::Unknown { .. })) {
                first = Some(t);
            }
            if spent > budget.total {
                break 'search;
            }
            // Bodies run in place show that a call is its body. When both call
            // the same functions, they only hide what differs.
            if !local || budget.values && matches!(first, Some(Trial::Differ { .. })) && called(a) == called(b) {
                break;
            }
        }
    }
    // Nothing of it could be run to the end, and it is the same text.
    if matches!(first, Some(Trial::Unknown { .. }) | None)
        && apart::apart(a, b, &identity(a, b)).none()
        && !helpers(a, b)
        && dispatch::blocked(a, b, &identity(a, b)).is_none()
    {
        return Verdict::Same;
    }
    // One template: a value apart is no other work, even when too little was
    // seen to say that it is the only thing apart.
    let template = aligned.as_ref().is_some_and(|al| (1..=budget.parameters).contains(&al.parameters.len()));
    let differed = matches!(first, Some(Trial::Differ { .. }));
    let merged = aligned.and_then(|al| merge(a, b, al, identity(a, b), differed, budget));
    let otherwise = || {
        let mut names = Names::default();
        let (mut p, mut q) = (Prog::new(a.0, a.1, &mut names), Prog::new(b.0, b.1, &mut names));
        let al = align::align(&mut p, &mut q, &mut names, budget.options)?;
        let given = al.given.iter().map(|g| g.map_or(Given::Alone, Given::By)).collect();
        merge(a, b, al, given, differed, budget)
    };
    if let Some(verdict) = merged.or_else(|| (budget.options > 0).then(otherwise).flatten()) {
        return guarded(a, b, verdict);
    }
    match first {
        Some(Trial::Agree { worlds, coverage, .. }) => Verdict::Hollow { worlds, coverage },
        Some(Trial::Differ { .. }) if template => Verdict::Hollow { worlds: 0, coverage: Coverage::default() },
        // One gives a promise of what the other gives.
        Some(Trial::Differ { .. }) if (a.0.node(a.1).flags ^ b.0.node(b.1).flags) & flag::ASYNC != 0 => {
            Verdict::Hollow { worlds: 0, coverage: Coverage::default() }
        }
        Some(Trial::Differ { input, left, right, proved, .. }) => Verdict::Different { input, left, right, proved },
        Some(Trial::Unknown { what, .. }) => Verdict::Unsupported { what },
        None => Verdict::Unsupported { what: "nothing to compare".into() },
    }
}

/// A merge whose only differences are names of calls the trial could not
/// run says nothing when the declared return types or the effects set the
/// two apart: no one return type, and not the same effects, cover both.
fn guarded(a: Side<'_>, b: Side<'_>, verdict: Verdict) -> Verdict {
    let Verdict::Mergeable { parameters, worlds, .. } = &verdict else { return verdict };
    let only_calls = *worlds > 0 && !parameters.is_empty() && parameters.iter().all(|p| p.attribute && !p.types && !p.option);
    let apart = align::return_types(a.0, a.1, b.0, b.1).is_some() || (a.0.node(a.1).flags ^ b.0.node(b.1).flags) & (flag::ASYNC | flag::THROW) != 0;
    if only_calls && apart {
        Verdict::Hollow { worlds: 0, coverage: Coverage::default() }
    } else {
        verdict
    }
}

/// Whether it is not known that the two do the same: the types around a
/// call differ where the call may land on another definition, both land
/// surely but on different ones, or `float` faces `double` where the
/// rounding can differ.
pub fn uncertain(a: Side<'_>, b: Side<'_>) -> bool {
    dispatch::blocked(a, b, &identity(a, b)).is_some() || dispatch::differs(a, b)
}

/// Names of the functions a function calls.
pub fn called((tree, f): Side<'_>) -> BTreeSet<&str> {
    let calls = tree.subtree(f).filter(|n| tree.node(*n).kind == Kind::Call);
    calls.filter_map(|n| tree.child(n, Role::Callee)).map(|c| tree.name(c)).collect()
}

/// Do they call by one name two functions of their files, or of their classes,
/// that are not the same?
fn helpers(a: Side<'_>, b: Side<'_>) -> bool {
    let of = |(tree, f): Side<'_>| -> BTreeMap<String, NodeId> {
        let calls = tree.subtree(f).filter(|n| tree.node(*n).kind == Kind::Call).filter_map(|n| tree.child(n, Role::Callee));
        calls.filter_map(|c| Some((tree.name(c).to_owned(), apart::helper((tree, f), c)?))).filter(|(_, g)| *g != f).collect()
    };
    let (x, y) = (of(a), of(b));
    x.iter().any(|(name, f)| {
        y.get(name).is_some_and(|g| !(std::ptr::eq(a.0, b.0) && f == g) && !apart::apart((a.0, *f), (b.0, *g), &identity((a.0, *f), (b.0, *g))).none())
    })
}

/// Does one function with the parameters of `aligned` do the work of both?
/// `differed`: without the parameters, a world told them apart.
fn merge(a: Side<'_>, b: Side<'_>, aligned: Aligned, given: Vec<Given>, differed: bool, budget: &Budget) -> Option<Verdict> {
    if (1..=budget.parameters).contains(&aligned.parameters.len()) {
        // M with the parameters of A is A itself: only the other side needs a run.
        let t = trial(a, b, &given, Some(&aligned), false, budget, &mut 0);
        if let Trial::Agree { worlds, coverage, assuming, shown, apart, .. } = t {
            // With statements left out, agreeing without computing says nothing.
            let options = aligned.parameters.iter().any(|p| p.option);
            if shown && (differed || coverage.outcomes >= 2) && (!options || solid(&coverage)) && noticed([a, b], &apart.untold([a, b], &aligned), false, budget) {
                let Aligned { parameters, shared, places, .. } = aligned;
                return Some(Verdict::Mergeable { parameters, shared, places, worlds, coverage, assuming: assuming.into_iter().collect() });
            }
        }
    }
    None
}

/// Changes tried on what differs, at most.
const CHANGES: usize = 24;

/// Would a slip in what differs have been seen? If a function does the same
/// in every world once an operand or a statement is taken out of it, that the
/// other one does not have it was not looked at.
fn noticed(both: [Side<'_>; 2], apart: &Apart, inline: bool, budget: &Budget) -> bool {
    let mut spent = 0;
    !budget.slips || both.into_iter().enumerate().all(|(p, (tree, f))| {
        let all = change::changes(tree, f, apart.parts(p));
        all.iter().step_by(all.len().div_ceil(CHANGES).max(1)).all(|change| {
            let other = change.apply(tree);
            let t = trial((tree, f), (&other, f), &identity((tree, f), (&other, f)), None, inline, budget, &mut spent);
            // Another message in an error is said to be left aside.
            let message = |assuming: &BTreeSet<String>| change.is_message(tree) && !assuming.is_empty();
            spent <= budget.total && !matches!(&t, Trial::Agree { lonely: false, assuming, .. } if !message(assuming))
        })
    })
}

/// Was enough executed for an agreement to mean something?
fn solid(c: &Coverage) -> bool {
    c.outcomes >= 2
        && c.operations >= 2
        && c.operations + c.reached >= 4
        && (c.branches == 0 || c.reached * 10 >= c.branches * 6)
}

fn params(tree: &Tree, f: NodeId) -> Vec<NodeId> {
    tree.with_role(f, Role::Param).filter(|p| !matches!(tree.name(*p), "*" | "/")).collect()
}

/// How many parameters a function has.
pub fn parameters(f: Side<'_>) -> usize {
    params(f.0, f.1).len()
}

/// The assertions it makes, by name: one that holds in every world tried, or
/// that is not in the program shipped, may still stop another.
fn checks((tree, f): Side<'_>) -> BTreeMap<&str, usize> {
    let mut made = BTreeMap::new();
    for n in tree.subtree(f) {
        let name = match tree.node(n).kind {
            Kind::Assert if tree.name(n) != "debug_assert" => "assert",
            Kind::Call => tree.child(n, Role::Callee).map_or("", |c| tree.name(c).trim_end_matches('!')),
            _ => continue,
        };
        // `debug_assert` is no check once shipped: two of them against one is nothing.
        if name.to_ascii_lowercase().starts_with("assert") {
            *made.entry(name).or_default() += 1;
        }
    }
    made
}

/// The parameters through which the caller sees what is written, where a
/// parameter is a copy unless it says otherwise.
fn handed_back((tree, f): Side<'_>) -> Vec<bool> {
    let by = |p: NodeId| matches!((tree.lang, tree.node(p).op), (Lang::CSharp | Lang::Swift, Op::RefMut) | (Lang::Php, Op::Ref));
    let mut given: Vec<_> = params(tree, f).into_iter().map(by).collect();
    given.sort_unstable();
    given.retain(|by| *by);
    given
}

fn identity(a: Side<'_>, b: Side<'_>) -> Vec<Given> {
    let n = params(a.0, a.1).len();
    (0..params(b.0, b.1).len()).map(|i| if i < n { Given::By(i) } else { Given::Alone }).collect()
}

/// Ways to match the parameters, the most natural first.
fn pairings(a: Side<'_>, b: Side<'_>) -> Vec<Vec<Given>> {
    let (pa, pb) = (params(a.0, a.1), params(b.0, b.1));
    let optional = |t: &Tree, p: NodeId| t.child(p, Role::Default).is_some() || t.node(p).is(flag::VARIADIC);
    let spare = |j: usize| if optional(b.0, pb[j]) { Given::Default } else { Given::Alone };
    let mut out = vec![(0..pb.len()).map(|i| if i < pa.len() { Given::By(i) } else { spare(i) }).collect::<Vec<_>>()];
    let by_name: Vec<Given> = (0..pb.len())
        .map(|j| {
            let name = b.0.name(pb[j]);
            pa.iter().position(|p| a.0.name(*p) == name).map_or_else(|| spare(j), Given::By)
        })
        .collect();
    if by_name.iter().any(|g| matches!(g, Given::By(_))) && !out.contains(&by_name) {
        out.push(by_name);
    }
    let n = pa.len();
    let same = (0..n.min(pb.len())).all(|i| a.0.name(pa[i]) == b.0.name(pb[i]));
    if n == pb.len() && (2..=4).contains(&n) && !same {
        // One exchange at a time, then the rotations.
        let mut orders: Vec<Vec<usize>> = Vec::new();
        for i in 0..n {
            for j in i + 1..n {
                let mut o: Vec<usize> = (0..n).collect();
                o.swap(i, j);
                orders.push(o);
            }
        }
        orders.push((0..n).map(|i| (i + 1) % n).collect());
        orders.push((0..n).map(|i| (i + n - 1) % n).collect());
        for o in orders {
            let o: Vec<Given> = o.into_iter().map(Given::By).collect();
            if !out.contains(&o) {
                out.push(o);
            }
        }
    }
    out.truncate(7);
    out
}

/// Worlds run first, only to learn the types of the values.
const WARM: u32 = 12;
const RESTARTS: u32 = 400;
/// Guessed types taken back when no world is valid.
const REPAIRS: u32 = 8;
/// Values a parameter like a path is given among the others: the last ones
/// are picked most often, and a leading `..` is where paths are told apart.
const PATHS: [&str; 6] = ["", "/", "./a//b/", "..", "a/../../b", "../../foo"];

struct Ran {
    end: End,
    /// It returned nothing, not null.
    nothing: bool,
    run: Run,
}

#[derive(Debug, PartialEq)]
enum End {
    Returned(String),
    /// The type, and whether the invented input is to blame.
    Raised(String, bool),
    Limit(&'static str),
}

struct Setup<'t> {
    m: M<'t>,
    /// For each function: parameter node, path given, and whether it can be left out.
    given: [Vec<(NodeId, Option<PathId>, bool)>; 2],
    shown: Vec<String>,
    /// Parameters used like a path: `PATHS` are tried for them in alike worlds.
    paths: Vec<PathId>,
}

fn setup<'t>(a: Side<'t>, b: Side<'t>, given: &[Given], holes: Option<&Aligned>, inline: bool, budget: &Budget) -> Setup<'t> {
    let mut names = Names::default();
    let mut progs = vec![Prog::new(a.0, a.1, &mut names), Prog::new(b.0, b.1, &mut names)];
    if let Some(al) = holes.filter(|al| al.optional) {
        // Its names were numbered elsewhere: number them again here.
        let mut third = Prog::new(b.0, b.1, &mut names);
        third.renamed = al.renamed.iter().map(|(n, name)| (*n, names.id(name))).collect();
        progs.push(third);
    }
    if budget.inline {
        progs.iter_mut().for_each(|p| p.beside(&mut names));
    }
    let own = [names.id(a.0.name(a.1)), names.id(b.0.name(b.1))];
    let mut m = M {
        r: progs[0].rules,
        progs,
        names,
        world: World::new(0x5c1_d00d),
        run: Run::default(),
        inline,
        recursive: false,
        yielded: None,
        current: 0,
        limits: Limits { steps: budget.steps, memory: budget.memory, depth: budget.depth },
        spent: 0,
        meter: None,
        real: HashSet::new(),
        sides: HashSet::new(),
        met: Default::default(),
        entered: HashSet::new(),
        heavy: HashSet::new(),
        holes: holes.map(|h| h.holes.clone()).unwrap_or_default(),
        turns: holes.map(|h| h.turns.clone()).unwrap_or_default(),
        extra: Vec::new(),
        own,
        cross: a.0.lang != b.0.lang,
        methods: HashMap::new(),
    };
    for (tree, f) in [a, b] {
        mine(&mut m.world, tree, f);
    }
    let (pa, pb) = (params(a.0, a.1), params(b.0, b.1));
    let mut left = Vec::new();
    let mut shown = Vec::new();
    let mut paths = Vec::new();
    for (i, p) in pa.iter().enumerate() {
        shown.push(a.0.name(*p).to_owned());
        let path = m.path(P::Param(i as u16));
        let twin = given.iter().position(|g| *g == Given::By(i));
        let has_default = a.0.child(*p, Role::Default).is_some();
        let twin_default = twin.map(|j| b.0.child(pb[j], Role::Default).is_some());
        let mut ty = declared(&m.progs[0], *p);
        if let Some(j) = twin {
            ty = types::meet(ty, declared(&m.progs[1], pb[j]));
        }
        teach(&mut m, path, &ty, a.0, *p);
        if path_like(a.0, a.1, *p) {
            paths.push(path);
            for s in PATHS {
                m.world.want(path, &V::Str(s.into()));
            }
        }
        if let Some(j) = twin {
            teach(&mut m, path, &types::Ty::default(), b.0, pb[j]);
            if path_like(b.0, b.1, pb[j]) {
                for s in PATHS {
                    m.world.want(path, &V::Str(s.into()));
                }
            }
        }
        let alone = twin.is_none();
        let path = if alone && (has_default || a.0.node(*p).is(flag::VARIADIC)) { None } else { Some(path) };
        left.push((*p, path, has_default && twin_default == Some(true)));
    }
    let mut right = Vec::new();
    for (j, q) in pb.iter().enumerate() {
        right.push(match given.get(j).unwrap_or(&Given::Default) {
            Given::By(i) => (*q, Some(m.path(P::Param(*i as u16))), left[*i].2),
            Given::Default => (*q, None, false),
            Given::Alone => {
                let path = m.path(P::Param(100 + j as u16));
                let ty = declared(&m.progs[1], *q);
                teach(&mut m, path, &ty, b.0, *q);
                if path_like(b.0, b.1, *q) {
                    paths.push(path);
                    for s in PATHS {
                        m.world.want(path, &V::Str(s.into()));
                    }
                }
                if m.progs.len() > 2 {
                    let name = m.sym(2, *q);
                    m.extra.push((name, V::Sym(path)));
                }
                (*q, Some(path), false)
            }
        });
    }
    Setup { m, given: [left, right], shown, paths }
}

/// Whether a parameter is named or used like a path: `path`, `file`, `dir`,
/// a type of a path, or split on `/` in the function.
fn path_like(tree: &Tree, root: NodeId, param: NodeId) -> bool {
    let name = tree.name(param);
    let lower = name.to_lowercase();
    if lower.contains("path") || lower.contains("file") {
        return true;
    }
    let mut tokens: Vec<String> = Vec::new();
    let mut word = String::new();
    for c in name.chars() {
        if !c.is_alphanumeric() || c.is_uppercase() && word.chars().last().is_some_and(|p| p.is_lowercase()) {
            if !word.is_empty() {
                tokens.push(word.to_lowercase());
                word.clear();
            }
            if !c.is_alphanumeric() {
                continue;
            }
        }
        word.push(c);
    }
    if !word.is_empty() {
        tokens.push(word.to_lowercase());
    }
    if tokens.iter().any(|t| t == "dir") || lower.ends_with("dir") {
        return true;
    }
    if tree.child(param, Role::Type).is_some_and(|t| tree.name(t).to_lowercase().contains("path")) {
        return true;
    }
    let sym = tree.node(param).sym;
    tree.subtree(root).filter(|n| tree.node(*n).kind == Kind::Call).any(|n| {
        let split = tree.child(n, Role::Callee).is_some_and(|c| tree.name(c).to_lowercase().contains("split"));
        split
            && tree.subtree(n).any(|a| tree.node(a).sym == sym)
            && tree.subtree(n).any(|a| {
                tree.node(a).kind == Kind::Literal && matches!(tree.name(a).trim_matches(['\'', '"', '`']), "/" | "\\")
            })
    })
}

fn declared(prog: &Prog<'_>, p: NodeId) -> types::Ty {
    let tree = prog.tree;
    tree.child(p, Role::Type).map_or_else(types::Ty::default, |t| prog.ty(tree.name(t)))
}

/// What the declaration of a parameter says of its values.
fn teach(m: &mut M<'_>, path: PathId, ty: &types::Ty, tree: &Tree, p: NodeId) {
    let node = tree.node(p);
    if node.is(flag::VARIADIC) {
        let (k, inner) = if node.op == Op::MapOf { (kind::MAP, P::Elem(path, 0)) } else { (kind::LIST, P::Elem(path, 0)) };
        m.world.learn(path, |h| {
            h.kinds = k;
            h.variadic = k == kind::LIST && tree.lang == Lang::Python;
        });
        let each = m.path(inner);
        types::apply(&mut m.world, &m.names, each, ty, 0);
        return;
    }
    if ty.hint != world::Hint::default() {
        types::apply(&mut m.world, &m.names, path, ty, 0);
    }
    if let Some(d) = tree.child(p, Role::Default) {
        let k = match tree.node(d).op {
            Op::Null | Op::Undefined => {
                m.world.learn(path, |h| h.null = true);
                0
            }
            Op::Bool => kind::BOOL,
            Op::Int => kind::INT,
            Op::Str => kind::STR,
            _ => 0,
        };
        if m.world.hint(path).kinds == 0 && tree.node(d).kind == Kind::Literal {
            m.world.learn(path, |h| h.kinds |= k);
        }
    }
}

/// Constants of a function are the inputs that reach its branches.
fn mine(world: &mut World, tree: &Tree, f: NodeId) {
    for id in tree.subtree(f) {
        let node = tree.node(id);
        // `{Ki: 1024}` is asked for "Ki".
        if node.kind == Kind::Entry && node.sym != NONE {
            world.mined_next.str(tree.name(id));
        }
        let docstring = node.role == Role::Child && node.op == Op::Str;
        // A value sci added itself, as a marker, is no input of the source.
        if node.kind != Kind::Literal || docstring || node.is(flag::ADDED) {
            continue;
        }
        match text::literal(node.op, tree.name(id), tree.lang, false) {
            Some(V::Int(i)) => world.mined_next.int(i),
            Some(V::Float(x)) if x.abs() < 1e9 => world.mined_next.int(x as i128),
            Some(V::Str(s)) => world.mined_next.str(&s),
            _ => {}
        }
    }
    for id in tree.subtree(f) {
        if tree.node(id).kind == Kind::Catch {
            for ty in tree.with_role(id, Role::Type) {
                let name = tree.name(ty).rsplit(['.', ':', '\\']).next().unwrap_or("").to_owned();
                if !name.is_empty() && name != "StopIteration" && !world.raised.iter().any(|r| **r == *name) {
                    world.raised.push(name.into());
                }
            }
        }
    }
    world.raised.sort();
}

fn go(s: &mut Setup<'_>, side: usize) -> Result<Ran, Stop> {
    let m = &mut s.m;
    m.run = Run::default();
    let mut values = Vec::new();
    for (param, path, optional) in &s.given[side] {
        let left_out = match path {
            Some(p) => *optional && m.world.roll(*p, 77).is_multiple_of(4),
            None => true,
        };
        values.push((*param, path.filter(|_| !left_out).map(V::Sym)));
    }
    let out = m.start(side as u8, values);
    if let Err(Stop::Raise(r)) = &out {
        m.said(&r.value.clone());
    }
    let nothing = matches!(out, Ok(V::Undef));
    let end = match out {
        Ok(v) => {
            let mut text = String::new();
            match m.canon(&v, &mut text, 0) {
                Ok(()) => End::Returned(text),
                Err(e) => ended(e)?,
            }
        }
        Err(e) => ended(e)?,
    };
    match m.finish() {
        Ok(()) => {}
        Err(e) => {
            ended(e)?;
        }
    }
    Ok(Ran { end, nothing, run: std::mem::take(&mut m.run) })
}

fn ended(e: Stop) -> Result<End, Stop> {
    match e {
        Stop::Raise(r) => Ok(End::Raised(r.ty.to_string(), r.domain)),
        Stop::Limit(what) => Ok(End::Limit(what)),
        Stop::Jump(flow) => Ok(End::Returned(match *flow {
            Flow::Return(_) | Flow::Leave(_) | Flow::Next(_) | Flow::Break(_) | Flow::Continue(_) => "null".into(),
        })),
        e => Err(e),
    }
}

enum Seen {
    /// Digest of what both did, and whether one asked what the other did not.
    Same(u64, bool),
    /// The invented world broke the contract of one function alone (`true`) or
    /// of both.
    Outside(bool, (u8, NodeId), Vec<PathId>),
    Skipped(&'static str),
    Differs(String, String, bool),
}

/// Run both functions in the current world.
fn world(s: &mut Setup<'_>, assuming: &mut BTreeSet<String>, local: &mut bool) -> Result<Seen, Stop> {
    let a = go(s, 0)?;
    let b = go(s, 1)?;
    *local |= a.run.local_call || b.run.local_call;
    let c_lang = [0, 1].iter().any(|&i| s.m.progs[i].tree.lang == Lang::C);
    let show = |e: &End| match e {
        End::Returned(t) => {
            // The first value of a lifted block that runs on past its lines is
            // a marker of sci, not a value a reader wrote: say that it goes on.
            if t == "\"goes on after these lines\"" {
                "goes on".into()
            } else if let Some(rest) = t.strip_prefix("(\"goes on after these lines\"") {
                let rest = rest.strip_prefix(',').unwrap_or(rest);
                let rest = rest.strip_suffix(')').unwrap_or(rest).trim_end_matches(',');
                if rest.is_empty() { "goes on".into() } else { format!("goes on with {rest}") }
            } else {
                format!("returns {}", sci_uast::cut(&another(t), 201))
            }
        }
        End::Raised(t, _) if t == "panic" && c_lang => "stops the program".into(),
        End::Raised(t, _) => format!("raises {t}"),
        End::Limit(w) => format!("does not finish ({w})"),
    };
    let proved = a.run.alone(&s.m.world) && b.run.alone(&s.m.world);
    let differs = || Ok(Seen::Differs(show(&a.end), show(&b.end), proved));
    // Both raised: whatever else differed is on a value no caller could give.
    let both_raised = matches!(a.end, End::Raised(..)) && matches!(b.end, End::Raised(..));
    let outside = both_raised.then(|| (a.run.at, a.run.looked.clone()));
    match (&a.end, &b.end) {
        (End::Limit(w), End::Limit(_)) => return Ok(Seen::Skipped(w)),
        (End::Limit(w), _) | (_, End::Limit(w)) => {
            // A loop that waits for the right answer of an unknown function
            // says nothing of the function that loops.
            let asked = if matches!(a.end, End::Limit(_)) { a.run.calls } else { b.run.calls };
            return if *w == "steps" && asked == 0 { differs() } else { Ok(Seen::Skipped(w)) };
        }
        (End::Raised(_, true), End::Raised(_, true)) => return Ok(Seen::Outside(false, a.run.at, a.run.looked)),
        (End::Raised(_, true), _) => return Ok(Seen::Outside(true, a.run.at, a.run.looked)),
        (_, End::Raised(_, true)) => return Ok(Seen::Outside(true, b.run.at, b.run.looked)),
        (End::Raised(x, _), End::Raised(y, _)) if x == y || s.m.cross => {}
        (x, y) if x != y => return if both_raised { Ok(Seen::Outside(false, a.run.at, a.run.looked)) } else { differs() },
        _ => {}
    }
    // A result in a sequence, whose order came from a set on one side only:
    // in the other order the set's order is not the order kept.
    if let End::Returned(text) = &a.end {
        let ordered = text.starts_with('[') || text.starts_with('(') || text.starts_with("iter[");
        if ordered && b.run.unordered.get() && !a.run.unordered.get() {
            return Ok(Seen::Differs(
                format!("{} in the order given", show(&a.end)),
                format!("{} in an order of its own", show(&b.end)),
                proved,
            ));
        }
        if ordered && a.run.unordered.get() && !b.run.unordered.get() {
            assuming.insert("the order of the results does not matter".into());
        }
    }
    if a.run.events != b.run.events {
        if let Some((at, looked)) = &outside {
            return Ok(Seen::Outside(false, *at, looked.clone()));
        }
        let list = |r: &Run| format!("{} call{} for their effect", r.events.len(), if r.events.len() == 1 { "" } else { "s" });
        return Ok(Seen::Differs(format!("{}, {}", show(&a.end), list(&a.run)), format!("{}, {}", show(&b.end), list(&b.run)), proved));
    }
    if a.run.said != b.run.said {
        assuming.insert("the text of an error does not matter".into());
    }
    if a.nothing != b.nothing && !s.m.cross {
        assuming.insert("`null` and `undefined` do the same".into());
    }
    // Writes: what one did not touch must still hold what the other left.
    let paths: BTreeSet<PathId> = a.run.writes.keys().chain(b.run.writes.keys()).copied().collect();
    let (asked_a, asked_b) = (a.run.asked.clone(), b.run.asked.clone());
    let done = a.run.events.concat();
    let mut states = Vec::new();
    let mut texts = Vec::new();
    for run in [a.run, b.run] {
        s.m.run = run;
        let mut all = Vec::new();
        let mut words = Vec::new();
        for p in &paths {
            all.push(s.m.state(*p)?);
            let written = s.m.run.writes.get(p).map(|(_, t)| t.clone());
            words.push(match written {
                Some(t) => Some(t),
                None => {
                    let mut t = String::new();
                    s.m.canon(&V::Sym(*p), &mut t, 0).ok().map(|_| sci_uast::cut(&t, 41))
                }
            });
        }
        states.push(all);
        texts.push(words);
    }
    if let Some(i) = (0..paths.len()).find(|i| states[0][*i] != states[1][*i]) {
        if let Some((at, looked)) = &outside {
            return Ok(Seen::Outside(false, *at, looked.clone()));
        }
        let path = paths.iter().nth(i).copied().unwrap_or(0);
        let name = s.m.world.show(path, &s.m.names, &s.shown);
        let opaque = |t: &str| {
            t.contains('\u{27e8}')
                || t.split('@').skip(1).any(|rest| rest.chars().take(12).count() == 12 && rest.chars().take(12).all(|c| c.is_ascii_hexdigit()))
        };
        let (left, right) = match (&texts[0][i], &texts[1][i]) {
            (Some(a), Some(b)) if a != b && !opaque(a) && !opaque(b) => (format!("leaves {a} in {name}"), format!("leaves {b} in {name}")),
            _ => (format!("changes `{name}`"), format!("changes `{name}`")),
        };
        return Ok(Seen::Differs(left, right, proved));
    }
    if let Some((left, right)) = asked_otherwise(&s.m.world, &asked_a, &asked_b) {
        if let Some((at, looked)) = &outside {
            return Ok(Seen::Outside(false, *at, looked.clone()));
        }
        let show = |p| format!("asks {}", s.m.world.show(p, &s.m.names, &s.shown));
        return Ok(Seen::Differs(show(left), show(right), proved));
    }
    // What only one of them asks was not seen to matter: it is not known not to.
    let granted = !asked_a.keys().eq(asked_b.keys());
    let outcome = match a.end {
        End::Returned(t) => format!("{t} {done} {:?}", states[0]),
        // Failing in several ways is one outcome: it ends the work.
        End::Raised(..) => "raise".into(),
        End::Limit(w) => w.into(),
    };
    Ok(Seen::Same(world::hash_str(&outcome), granted))
}

/// A function nobody knows to which each side gives something the other does
/// not: that its answers changed nothing here does not make it the same work.
fn asked_otherwise(world: &World, a: &Asked, b: &Asked) -> Option<(PathId, PathId)> {
    let questions = |asked: &Asked| -> BTreeMap<(PathId, u64), PathId> {
        let of = |path: &PathId| match world.node(*path) {
            P::Call(callee, given, _) => Some(((world.shape(callee), given), *path)),
            _ => None,
        };
        asked.values().filter_map(of).collect()
    };
    let (a, b) = (questions(a), questions(b));
    let mut left = a.iter().filter(|(q, _)| !b.contains_key(q));
    left.find_map(|((callee, _), path)| {
        let mut right = b.range((*callee, 0)..=(*callee, u64::MAX)).filter(|(q, _)| !a.contains_key(q));
        right.next().map(|(_, other)| (*path, *other))
    })
}

type Asked = BTreeMap<u64, PathId>;

fn trial(a: Side<'_>, b: Side<'_>, given: &[Given], holes: Option<&Aligned>, inline: bool, budget: &Budget, spent: &mut u64) -> Trial {
    tried(a, b, given, holes, inline, budget, spent, None)
}

/// With `alike`, a world that tells them apart is counted and the others are run too.
#[allow(clippy::too_many_arguments)]
fn tried(a: Side<'_>, b: Side<'_>, given: &[Given], holes: Option<&Aligned>, inline: bool, budget: &Budget, spent: &mut u64, mut alike: Option<&mut Alike>) -> Trial {
    // A call may land on another definition on one side, or rounding may
    // differ: the same invented answer on both sides would prove nothing.
    if let Some(what) = dispatch::blocked(a, b, given) {
        if let Some(alike) = alike.as_deref_mut() {
            alike.refused += 1;
        }
        return Trial::Unknown { what: what.into(), local_call: false };
    }
    let mut s = setup(a, b, given, holes, inline, budget);
    let mut assuming = BTreeSet::new();
    let mut local_call = false;
    let (mut same, mut outside, mut refused) = (0u32, 0u32, HashMap::<String, u32>::new());
    let (mut lonely, mut blind, mut granted) = (0u32, 0, false);
    let mut blame = HashMap::<(u8, NodeId), u32>::new();
    let mut outcomes = HashSet::new();
    let mut restarts = 0;
    let mut entered = 0;
    let mut suspects = Vec::new();
    let mut number = 0;
    let (mut warm_ok, mut repairs) = (0, 0);
    while number < WARM + budget.worlds {
        if s.m.spent + *spent > budget.total {
            break;
        }
        s.m.world.next(number as u64);
        // Wanted paths are tried for certain, not left to the pool to pick.
        if alike.is_some() && number >= WARM && (number - WARM) < PATHS.len() as u32 {
            for p in &s.paths {
                s.m.world.fix(*p, V::Str(PATHS[(number - WARM) as usize].into()));
            }
        }
        // Functions run in place bring their own constants.
        if s.m.entered.len() > entered {
            entered = s.m.entered.len();
            let mut all: Vec<_> = s.m.entered.iter().copied().collect();
            all.sort_unstable();
            for (p, f) in all {
                let tree = s.m.progs[p as usize].tree;
                mine(&mut s.m.world, tree, f);
            }
        }
        // What a world that is not compared reached proves nothing.
        let reached = (std::mem::take(&mut s.m.sides), std::mem::take(&mut s.m.real), std::mem::take(&mut s.m.met));
        let seen = loop {
            forget(&mut s.m);
            match world(&mut s, &mut assuming, &mut local_call) {
                Err(Stop::Restart) if restarts < RESTARTS => restarts += 1,
                Err(Stop::Restart) => break Err("types that never settle".to_owned()),
                Err(Stop::Unsupported(what)) => break Err(what),
                Err(_) => break Ok(Seen::Skipped("limit")),
                Ok(seen) => break Ok(seen),
            }
        };
        number += 1;
        if number <= WARM || !matches!(seen, Ok(Seen::Same(..))) {
            forget(&mut s.m);
        }
        s.m.sides.extend(reached.0);
        s.m.real.extend(reached.1);
        s.m.met.join(reached.2);
        if number <= WARM {
            assuming.clear();
            match seen {
                Ok(Seen::Outside(_, _, looked)) => suspects = looked,
                _ => warm_ok += 1,
            }
            if number == WARM && warm_ok == 0 && repairs < REPAIRS {
                // No world is valid: one of the guessed types is wrong.
                repairs += 1;
                if suspects.iter().rev().any(|p| s.m.world.give_up(*p)) {
                    number = 0;
                }
            }
            continue;
        }
        match seen {
            Err(what) => {
                blind += 1;
                *refused.entry(what).or_default() += 1;
            }
            Ok(Seen::Skipped(what)) => *refused.entry(format!("limit: {what}")).or_default() += 1,
            Ok(Seen::Same(outcome, asked)) => {
                same += 1;
                granted |= asked;
                outcomes.insert(outcome);
            }
            Ok(Seen::Outside(one, at, _)) => {
                outside += 1;
                *blame.entry(at).or_default() += 1;
                lonely += u32::from(one);
            }
            Ok(Seen::Differs(left, right, proved)) if alike.is_some() => {
                if let Some(x) = alike.as_deref_mut() {
                    x.differ += 1;
                    if x.example.is_none() {
                        x.example = Some((input(&mut s), left, right, proved));
                    }
                }
            }
            Ok(Seen::Differs(left, right, proved)) => {
                *spent += s.m.spent;
                STEPS.set(STEPS.get() + s.m.spent);
                return Trial::Differ { input: input(&mut s), left, right, proved, local_call };
            }
        }
        let bad: u32 = refused.values().sum();
        if bad > 24 && bad > same * 2 || alike.as_ref().is_some_and(|x| x.differ + lonely > x.most) {
            break;
        }
    }
    *spent += s.m.spent;
    STEPS.set(STEPS.get() + s.m.spent);
    let bad: u32 = refused.values().sum();
    if let Some(alike) = alike {
        (alike.same, alike.outside, alike.lonely, alike.refused, alike.outcomes) = (same, outside, lonely, bad, outcomes.len() as u32);
    }
    if same < 8 || bad > same * 2 || lonely > same {
        let what = refused.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0))).map(|(w, _)| w);
        let what = what.unwrap_or_else(|| {
            let worst = blame.into_iter().max_by_key(|(at, n)| (*n, std::cmp::Reverse(*at)));
            let near = worst.map(|((p, n), _)| align::written(s.m.progs[p as usize].tree, n)).unwrap_or_default();
            format!("no valid world: {outside} of them break a type near `{near}`")
        });
        return Trial::Unknown { what, local_call };
    }
    let coverage = cover(&s.m, [a, b], outcomes.len());
    let apart = apart::apart(a, b, given);
    if apart.numbers {
        assuming.insert("every number fits in the types of both".into());
    }
    if checks(a) != checks(b) {
        assuming.insert("the checks that only one of them makes, or makes in a release build, always hold".into());
    }
    if handed_back(a) != handed_back(b) {
        assuming.insert("the caller does not read again a variable given by reference".into());
    }
    // The merged function runs the other side where the two differ.
    let sides = if holes.is_some() { 1..2 } else { 0..2 };
    // Code without a branch ends in one way however much is tried, and all of
    // it was run: `merge` asks that the parameter was seen to matter.
    let shown = (coverage.outcomes >= 2 || holes.is_some() && coverage.branches == 0)
        && (holes.is_some() || apart.idle() || solid(&coverage))
        // One refuses an input that the other takes.
        && lonely == 0
        && !granted
        // What the worlds that were refused would have reached was not compared.
        && blind * BLIND <= same
        && apart.reached(&s.m, [a, b], sides)
        && (holes.is_some() || !unseen([a, b]));
    Trial::Agree { worlds: same, coverage, assuming, local_call, same: holes.is_none() && apart.none(), shown, lonely: lonely > 0, apart }
}

/// Forget what a world reached.
fn forget(m: &mut M<'_>) {
    m.sides.clear();
    m.real.clear();
    m.met.clear();
}

/// One world in this many may meet a construct that is not executed.
const BLIND: u32 = 8;

/// Is a key of a table written in one of the two only, or the end of a range?
/// They are run without a word on what they do not say.
fn unseen(sides: [Side<'_>; 2]) -> bool {
    let said = sides.map(|(tree, f)| tree.subtree(f).map(|n| tree.name(n).trim_matches(['"', '\'', ':'])).collect::<HashSet<_>>());
    let key = |tree: &Tree, id: NodeId| -> Option<String> {
        let node = tree.node(id);
        let key = if node.sym != NONE { Some(id) } else { tree.child(id, Role::Key).filter(|k| tree.node(*k).kind == Kind::Literal) };
        key.filter(|_| node.kind == Kind::Entry).map(|k| tree.name(k).trim_matches(['"', '\'', ':']).to_owned())
    };
    // `a..b` and `a..=b` give the same but at one point.
    let ends = sides.map(|(tree, f)| {
        let ranges = tree.subtree(f).map(|n| tree.node(n)).filter(|n| n.kind == Kind::Range);
        ranges.fold((0, 0), |(all, closed), n| (all + 1, closed + usize::from(n.is(flag::INCLUSIVE))))
    });
    ends[0].0 == ends[1].0 && ends[0].1 != ends[1].1
        || (0..2).any(|p| {
            let (tree, f) = sides[p];
            tree.subtree(f).any(|id| key(tree, id).is_some_and(|k| !said[1 - p].contains(k.as_str())))
        })
}

fn cover(m: &M<'_>, sides: [Side<'_>; 2], outcomes: usize) -> Coverage {
    let mut c = Coverage { outcomes, operations: usize::MAX, ..Coverage::default() };
    for (p, (tree, f)) in sides.into_iter().enumerate() {
        for id in tree.subtree(f) {
            let node = tree.node(id);
            if matches!(node.kind, Kind::If | Kind::Loop | Kind::Clause) || node.role == Role::Guard {
                c.branches += 2;
                c.reached += [true, false].iter().filter(|s| m.sides.contains(&(p as u8, id, **s))).count();
            }
        }
        let range = tree.subtree(f);
        let done = m.real.iter().filter(|(q, n)| *q as usize == p && range.contains(n)).count();
        c.operations = c.operations.min(done);
    }
    c
}

/// A made-up value, without the mark sci gives it: `another object`.
fn another(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '@' {
            let mut hex = String::new();
            while chars.peek().is_some_and(|n| n.is_ascii_hexdigit()) {
                hex.push(chars.next().unwrap());
            }
            if hex.len() >= 12 {
                out.push_str("another object");
                continue;
            }
            out.push('@');
            out.push_str(&hex);
        } else {
            out.push(c);
        }
    }
    out
}

/// What has no short writing is one mark inside another value: `rows=[…, …]`.
fn plain(text: &str) -> String {
    let mut parts = text.split('⟨');
    let first = parts.next().unwrap_or("").to_owned();
    parts.fold(first, |out, p| out + "…" + p.split_once('⟩').map_or(p, |(_, rest)| rest))
}

/// The world as a person would write it.
fn input(s: &mut Setup<'_>) -> String {
    let mut parts = Vec::new();
    // A lifted block's locals are its parameters, marked when lifted, but
    // they are not inputs: only what a caller gave is listed.
    let locals: Vec<PathId> = s
        .given
        .iter()
        .enumerate()
        .flat_map(|(side, params)| {
            let prog = &s.m.progs[side];
            params.iter().filter_map(|(p, path, _)| {
                let path = (*path)?;
                (prog.tree.node(prog.root).is(flag::LAMBDA) && prog.tree.node(*p).is(flag::PRIVATE)).then_some(path)
            })
        })
        .collect();
    let mut paths: Vec<PathId> = s.given.iter().flatten().filter_map(|g| g.1).collect();
    paths.dedup();
    paths.truncate(s.given[0].len().max(s.given[1].len()));
    for path in paths {
        if locals.contains(&path) {
            continue;
        }
        let name = s.m.world.show(path, &s.m.names, &s.shown);
        let text = s.m.repr(&V::Sym(path), 0).unwrap_or_else(|_| "?".into());
        if !text.starts_with('⟨') {
            parts.push(format!("{name}={}", sci_uast::cut(&plain(&text), 121)));
        }
    }
    for (path, v) in s.m.decided() {
        if parts.len() >= 12 {
            break;
        }
        let name = s.m.world.show(path, &s.m.names, &s.shown);
        let text = s.m.repr(&v, 0).unwrap_or_else(|_| "?".into());
        if name.len() < 80 && !text.starts_with('⟨') {
            parts.push(format!("{name}={}", sci_uast::cut(&plain(&text), 81)));
        }
    }
    parts.join(", ")
}
