//! A few lines written that a small function of the project already does.
//!
//! The other searches compare functions with functions. Here a function is read by its windows, two to ten
//! statements that follow each other, and each is compared with whole small functions. See `bench/v5/helpers/`.
use crate::helpers::{called, stems};
use crate::laid::{self, laid, Code};
use crate::model::{LINES, LINES_ORDER};
use crate::pair::{Side, Text};
use crate::{Engine, Functions};
use sci_find::terms::{self, Field, FIELDS};
use sci_find::{Doc, Index};
use sci_meaning::{Meaning, Query};
use sci_uast::{flag, Kind, NodeId, Role, Tree};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

/// Lines of the longest function looked for, and of the longest window.
pub const SMALL: u32 = 40;
const LONG: u32 = 25;
/// Statements of a window at most; one alone has [`ALONE`] lines at least.
const SPAN: usize = 10;
const ALONE: u32 = 3;
/// Functions compared window by window: the first by what they share with the whole, by the meaning of a window.
const SHARED: usize = 120;
const MEANT: usize = 40;
/// Of those, read again from their files: with 200 the true one is no more often among the first.
pub const READ: usize = 40;
/// What a term is worth beside how rare it is: title, word, whole, call, operator, shape, constant.
const WORTH: [f32; FIELDS] = [0.0, 0.5, 1.0, 1.5, 0.4, 0.4, 1.5];
/// Added to what a function says: one that says a single word is not held whole by whoever says it.
const LITTLE: f32 = 6.0;

pub const NAMES: [&str; 72] = [
    "alike", "held", "covered", "meaning", "held_word", "held_whole", "held_call", "held_operator", "held_shape", "held_constant", "covered_word", "covered_whole",
    "covered_call", "covered_operator", "covered_shape", "covered_constant", "form_held", "form_covered", "form_run", "says", "window_says", "statements", "window_statements",
    "window_lines", "lines", "name_words", "name_meaning", "params", "inputs", "inputs_params", "outputs", "leaves", "same_file", "same_folder", "near_path", "same_class", "private",
    "callers", "namesakes", "file_uses", "functions", "windows", "less_alike", "less_meaning", "less_form", "calls_it", "rarest", "shared", "whole_words", "less_name",
    "calls_me", "gives", "window_gives", "made_words", "made_meaning", "meaning_best", "less_meaning_best", "named_in_file", "called_in_folder", "less_made", "less_covered", "less_words",
    "left_there", "left_here", "acts_there", "acts_here", "statements_here", "otherwise", "torn", "misfit", "apart", "bound",
];
pub type Features = [f32; NAMES.len()];

pub struct Found {
    pub doc: Doc,
    /// Lines written that it does.
    pub lines: (u32, u32),
    pub features: Features,
    /// Constants that are not those of the function.
    pub values: u32,
}

/// One run of statements.
pub struct Window {
    nodes: Vec<NodeId>,
    /// Places of its statements in the list of all.
    span: std::ops::Range<usize>,
    pub lines: (u32, u32),
    weight: [f32; FIELDS],
}

struct Statement {
    node: NodeId,
    terms: Vec<(u32, Field)>,
}

fn line(source: &str, at: u32) -> u32 {
    source.as_bytes()[..(at as usize).min(source.len())].iter().filter(|b| **b == b'\n').count() as u32 + 1
}

fn last(name: &str) -> &str {
    name.rsplit(['.', ':']).next().unwrap_or(name)
}

/// The statements of a function, block after block, and its windows. `only`: at least one line of these.
fn windows(side: &Side, only: Option<(u32, u32)>, weight: impl Fn(u32) -> f32) -> (Vec<Statement>, Vec<Window>) {
    let (tree, source) = (&side.text.tree, side.text.source.as_str());
    let (mut all, mut out) = (Vec::new(), Vec::new());
    for block in tree.subtree(side.node).filter(|n| tree.node(*n).kind == Kind::Block) {
        let first = all.len();
        let mut at = Vec::new();
        for n in tree.children(block) {
            let node = tree.node(n);
            at.push((line(source, node.start), line(source, node.end)));
            let mut said: Vec<(u32, Field)> = terms::of(tree, n, "", source).into_iter().map(|t| (t.0, t.1)).collect();
            said.dedup();
            all.push(Statement { node: n, terms: said });
        }
        for from in 0..at.len() {
            let mut seen = HashSet::new();
            let mut sum = [0.0; FIELDS];
            for to in from..at.len().min(from + SPAN) {
                for (term, field) in &all[first + to].terms {
                    if seen.insert((*term, *field)) {
                        sum[*field as usize] += WORTH[*field as usize] * weight(*term);
                    }
                }
                let lines = (at[from].0, at[to].1);
                let long = lines.1 - lines.0 + 1;
                if long > LONG {
                    break;
                }
                if (to == from && long < ALONE) || long < 2 || only.is_some_and(|o| lines.1 < o.0 || o.1 < lines.0) {
                    continue;
                }
                out.push(Window { nodes: all[first + from..=first + to].iter().map(|s| s.node).collect(), span: first + from..first + to + 1, lines, weight: sum });
            }
        }
    }
    (all, out)
}

fn side_text<'a>(side: &'a Side) -> &'a str {
    let node = side.text.tree.node(side.node);
    side.text.source.get(node.start as usize..node.end as usize).unwrap_or("")
}

/// Names bound inside a function.
pub(crate) fn locals<'a>(tree: &'a Tree, function: NodeId) -> HashSet<&'a str> {
    let binds = |n: &NodeId| {
        let node = tree.node(*n);
        node.kind == Kind::Param || node.kind == Kind::Name && matches!(node.role, Role::Target | Role::Pattern)
    };
    let parts = |n: NodeId| tree.subtree(n).filter(|m| matches!(tree.node(*m).kind, Kind::Name | Kind::Param));
    let within = tree.subtree(function).filter(|n| binds(n) || matches!(tree.node(*n).role, Role::Target | Role::Pattern) && matches!(tree.node(*n).kind, Kind::Tuple | Kind::List | Kind::Map));
    within.flat_map(parts).map(|n| tree.name(n)).filter(|n| !n.is_empty()).collect()
}

/// Runs of three words of the tree of some statements, their own names aside.
fn form(tree: &Tree, nodes: &[NodeId], local: &HashSet<&str>) -> Vec<u64> {
    let mut words = Vec::new();
    for n in nodes.iter().flat_map(|n| tree.subtree(*n)) {
        let node = tree.node(n);
        if matches!(node.kind, Kind::Block | Kind::Type | Kind::Param) {
            continue;
        }
        let name = match node.kind {
            Kind::Name if local.contains(tree.name(n)) => "§",
            // What a function gives back, a window puts in a name.
            Kind::Return | Kind::Let | Kind::Assign => "",
            _ => tree.name(n),
        };
        let kind = if matches!(node.kind, Kind::Return | Kind::Let) { Kind::Assign } else { node.kind };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (kind.word(), node.op.word(), name).hash(&mut h);
        words.push(h.finish());
    }
    words
}

fn grams(words: &[u64]) -> HashSet<(u64, u64, u64)> {
    words.windows(3).map(|w| (w[0], w[1], w[2])).collect()
}

/// The longest run of words that both hold.
fn run(a: &[u64], b: &[u64]) -> usize {
    let mut before = vec![0usize; b.len() + 1];
    let mut most = 0;
    for x in a {
        let mut now = vec![0; b.len() + 1];
        for (j, y) in b.iter().enumerate() {
            if x == y {
                now[j + 1] = before[j] + 1;
                most = most.max(now[j + 1]);
            }
        }
        before = now;
    }
    most
}

/// Statements of the body of a function.
pub(crate) fn body(tree: &Tree, f: NodeId) -> Vec<NodeId> {
    match tree.child(f, Role::Body) {
        Some(b) if tree.node(b).kind == Kind::Block => tree.children(b).collect(),
        Some(b) => vec![b],
        None => Vec::new(),
    }
}

/// Same code up to the names bound inside.
pub fn same(a: &Side, b: &Side) -> bool {
    let of = |s: &Side| form(&s.text.tree, &body(&s.text.tree, s.node), &locals(&s.text.tree, s.node));
    let a = of(a);
    !a.is_empty() && a == of(b)
}

/// How a window reads: `(names given to it, names it leaves, whether it goes away from the middle)`.
fn flow(side: &Side, window: &Window, local: &HashSet<&str>) -> (usize, HashSet<String>, bool) {
    let tree = &side.text.tree;
    let (mut read, mut made): (HashSet<&str>, HashSet<&str>) = Default::default();
    let mut leaves = false;
    for n in window.nodes.iter().flat_map(|n| tree.subtree(*n)) {
        let (node, name) = (tree.node(n), tree.name(n));
        match node.kind {
            Kind::Name if node.role == Role::Target => { made.insert(name); }
            Kind::Name if local.contains(name) && !made.contains(name) => { read.insert(name); }
            Kind::Return | Kind::Break | Kind::Continue => leaves |= n != *window.nodes.last().unwrap_or(&n),
            _ => {}
        }
    }
    let end = window.nodes.last().map_or(0, |n| n + tree.node(*n).size);
    let after = end..side.node + tree.node(side.node).size;
    let left: HashSet<String> = after.filter(|n| tree.node(*n).kind == Kind::Name).map(|n| tree.name(n)).filter(|n| made.contains(n)).map(str::to_owned).collect();
    (read.len(), left, leaves)
}

/// One number for every function, the best of all windows: to compare ways of searching.
pub struct Levels {
    pub plain: Vec<f32>,
    pub meaning: Vec<f32>,
}

/// A small function that does some of the lines written.
#[derive(Clone, Debug)]
pub struct Does {
    pub doc: Doc,
    /// The lines that a call to it would replace.
    pub lines: (u32, u32),
    /// How often an author put that call: what the model says, not a share that was measured.
    pub chance: f32,
}

/// What the functions asked about one after the other share: found once.
pub struct Lines<'a> {
    engine: &'a Engine,
    functions: &'a Functions,
    namesakes: HashMap<&'a str, u32>,
    /// All that each function says, weighed.
    says: Vec<f32>,
    small: Vec<bool>,
    texts: Mutex<HashMap<String, Option<Arc<Text>>>>,
}

fn weighed(index: &Index, term: u32, field: Field) -> f32 {
    WORTH[field as usize] * index.weight(term)
}

impl<'a> Lines<'a> {
    pub fn new(engine: &'a Engine, functions: &'a Functions) -> Self {
        let mut namesakes = HashMap::new();
        for f in functions.files.iter().flat_map(|x| &x.1.functions) {
            *namesakes.entry(last(&f.name)).or_insert(0) += 1;
        }
        let docs: Vec<Doc> = (0..functions.docs.len() as Doc).collect();
        let small: Vec<bool> = docs.iter().map(|d| {
            let f = functions.get(*d).2;
            f.end_line - f.start_line < SMALL && !matches!(last(&f.name), "main" | "") && f.flags & flag::DECLARATION == 0
        }).collect();
        let index = &functions.index;
        let says = crate::parallel(&docs, |d| if small[*d as usize] { functions.terms(*d).iter().map(|(t, f, _)| weighed(index, *t, *f)).sum() } else { 0.0 });
        Self { engine, functions, namesakes, says, small, texts: Mutex::default() }
    }

    /// The files at these paths, read once.
    fn texts(&self, paths: HashSet<&str>) -> HashMap<String, Arc<Text>> {
        let lock = || self.texts.lock().unwrap_or_else(|e| e.into_inner());
        let new: Vec<&str> = { let known = lock(); paths.iter().copied().filter(|p| !known.contains_key(*p)).collect() };
        let read = crate::parallel(&new, |p| Text::open(self.engine.root(), p).map(Arc::new));
        let mut known = lock();
        known.extend(new.into_iter().map(str::to_owned).zip(read));
        paths.into_iter().filter_map(|p| Some((p.to_owned(), known.get(p)?.clone()?))).collect()
    }

    /// The small functions that do some of the lines of `side`, the likeliest first. `only`: the lines that are new.
    pub fn told(&self, side: &Side, only: Option<(u32, u32)>) -> Vec<Does> {
        let mut out: Vec<(f32, Does)> = self.few(side, only, READ, None).into_iter().filter(|f| f.values == 0).map(|f| {
            (LINES_ORDER.score(&f.features), Does { doc: f.doc, lines: f.lines, chance: LINES.chance(&f.features) })
        }).collect();
        out.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.doc.cmp(&b.1.doc)));
        out.into_iter().map(|x| x.1).collect()
    }

    /// The small functions that may do some of the lines of `side`, in no order. `only`: the lines that are new.
    pub fn few(&self, side: &Side, only: Option<(u32, u32)>, read: usize, levels: Option<&mut Levels>) -> Vec<Found> {
        let functions = self.functions;
        let (tree, source, path) = (&side.text.tree, side.text.source.as_str(), side.text.path.as_str());
        let index = &functions.index;
        let (statements, windows) = windows(side, only, |t| index.weight(t));
        if windows.is_empty() {
            return Vec::new();
        }
        let tests = functions.tested();
        let for_tests = sci_dup::is_test(path);
        let own = tree.node(side.node);
        let me = last(&side.name).to_owned();
        let mut above: HashSet<Doc> = HashSet::new();
        for n in 0..if me.is_empty() { 0 } else { 7 } {
            index.each(terms::call(&me, n), |doc, _| { above.insert(doc); });
        }
        let family = tree.lang.family();
        let keep: Vec<bool> = (0..functions.docs.len()).map(|doc| {
            if !self.small[doc] || tests[doc] && !for_tests {
                return false;
            }
            let (p, outline, f) = functions.get(doc as Doc);
            outline.lang.family() == family && !(p == path && (f.start < own.end && own.start < f.end || last(&f.name) == me))
        }).collect();
        // What each says that the whole says too.
        let mut held = vec![0f32; functions.docs.len()];
        let mut said: HashSet<(u32, Field)> = HashSet::new();
        for (term, field) in statements.iter().flat_map(|s| &s.terms) {
            if said.insert((*term, *field)) && WORTH[*field as usize] > 0.0 {
                let gain = weighed(index, *term, *field);
                index.each(*term, |doc, _| held[doc as usize] += gain);
            }
        }
        let some = (0..functions.docs.len() as Doc).filter(|d| keep[*d as usize] && held[*d as usize] > 0.0);
        let all = levels.is_some();
        let mut meant_of = vec![0f32; functions.docs.len()];
        let mut close: Vec<(f32, Doc)> = some.map(|d| (held[d as usize] / (self.says[d as usize] + LITTLE), d)).collect();
        close.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let meanings = functions.meanings();
        let queries: Vec<Query> = crate::parallel(&windows, |w| {
            let (from, to) = (tree.node(w.nodes[0]).start, tree.node(w.nodes[w.nodes.len() - 1]).end);
            Meaning::of(source.get(from as usize..to as usize).unwrap_or("")).query()
        });
        let kept: Vec<Doc> = (0..functions.docs.len() as Doc).filter(|d| keep[*d as usize]).collect();
        let meant = crate::parallel(&kept, |d| queries.iter().map(|q| q.alike(&meanings[*d as usize])).fold(0f32, f32::max));
        kept.iter().zip(&meant).for_each(|(d, m)| meant_of[*d as usize] = *m);
        let mut by_meaning: Vec<(f32, Doc)> = meant.iter().copied().zip(kept.iter().copied()).collect();
        by_meaning.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut looked: Vec<Doc> = close.iter().take(if all { usize::MAX } else { SHARED }).chain(by_meaning.iter().take(MEANT)).map(|x| x.1).collect();
        // The file at hand is where a helper is looked for first.
        looked.extend(kept.iter().filter(|d| functions.get(**d).0 == path));
        looked.sort_unstable();
        looked.dedup();
        let calls: Vec<HashSet<String>> = statements.iter().map(|s| called(tree, s.node)).collect();
        let home = path.rsplit_once('/').map_or("", |x| x.0);
        let mut spoken = HashSet::new();
        for token in side_text(side).split(|c: char| !(c.is_alphanumeric() || c == '_')) {
            terms::words(token, |x| { spoken.insert(terms::stem(x).to_owned()); });
        }
        let look = |doc: &Doc| -> Option<(Doc, usize, f32, Features)> {
            let mine: Vec<(u32, Field, f32)> = functions.terms(*doc).iter().filter(|t| WORTH[t.1 as usize] > 0.0).take(256).map(|(t, f, _)| (*t, *f, weighed(index, *t, *f))).collect();
            let at: HashMap<(u32, Field), usize> = mine.iter().enumerate().map(|(i, t)| ((t.0, t.1), i)).collect();
            let mut whole = [0f32; FIELDS];
            mine.iter().for_each(|t| whole[t.1 as usize] += t.2);
            let says: f32 = whole.iter().sum();
            let marks: Vec<[u64; 4]> = statements.iter().map(|s| {
                let mut m = [0u64; 4];
                s.terms.iter().filter_map(|t| at.get(t)).for_each(|i| m[i / 64] |= 1 << (i % 64));
                m
            }).collect();
            let name = last(&functions.get(*doc).2.name);
            let mut best: Option<(f32, usize, [f32; FIELDS], f32, u32)> = None;
            for (i, w) in windows.iter().enumerate() {
                let mut m = [0u64; 4];
                marks[w.span.clone()].iter().for_each(|s| (0..4).for_each(|k| m[k] |= s[k]));
                if m == [0; 4] || calls[w.span.clone()].iter().any(|c| c.contains(name)) {
                    continue;
                }
                let (mut held, mut rarest, mut shared) = ([0f32; FIELDS], 0f32, 0);
                for (k, bits) in m.iter().enumerate() {
                    let mut bits = *bits;
                    while bits != 0 {
                        let t = &mine[k * 64 + bits.trailing_zeros() as usize];
                        held[t.1 as usize] += t.2;
                        rarest = rarest.max(t.2);
                        shared += 1;
                        bits &= bits - 1;
                    }
                }
                let sum: f32 = held.iter().sum();
                let alike = 2.0 * sum / (says + LITTLE + w.weight.iter().sum::<f32>());
                if best.is_none_or(|b| alike > b.0) {
                    best = Some((alike, i, held, rarest, shared));
                }
            }
            let (alike, i, held, rarest, shared) = best?;
            let w = &windows[i];
            let mut f: Features = [0.0; NAMES.len()];
            let share = |a: f32, b: f32| if b > 0.0 { a / b } else { -1.0 };
            let sum: f32 = held.iter().sum();
            f[0] = alike;
            f[1] = share(sum, says);
            f[2] = share(sum, w.weight.iter().sum());
            f[3] = queries[i].alike(&meanings[*doc as usize]);
            for k in 1..FIELDS {
                f[3 + k] = share(held[k], whole[k]);
                f[9 + k] = share(held[k], w.weight[k]);
            }
            f[19] = says.max(1.0).ln();
            f[20] = w.weight.iter().sum::<f32>().max(1.0).ln();
            f[22] = w.nodes.len() as f32;
            f[23] = (w.lines.1 - w.lines.0 + 1) as f32;
            f[46] = rarest;
            f[47] = shared as f32;
            let (p, _, function) = functions.get(*doc);
            let title = stems(&function.name);
            f[48] = title.intersection(&spoken).count() as f32 / title.len().max(1) as f32;
            f[32] = f32::from(u8::from(p == path));
            f[33] = f32::from(u8::from(p.rsplit_once('/').map_or("", |x| x.0) == home));
            Some((*doc, i, alike, f))
        };
        let mut found: Vec<(Doc, usize, f32, Features)> = crate::parallel(&looked, look).into_iter().flatten().collect();
        if let Some(levels) = levels {
            levels.plain = vec![0.0; functions.docs.len()];
            levels.meaning = vec![0.0; functions.docs.len()];
            found.iter().for_each(|x| levels.plain[x.0 as usize] = x.2);
            by_meaning.iter().for_each(|x| levels.meaning[x.1 as usize] = x.0);
        }
        let first = |x: &(Doc, usize, f32, Features)| x.2 + 0.5 * x.3[3] + 0.2 * x.3[32] + 0.1 * x.3[33] + 0.15 * x.3[48];
        found.sort_by(|a, b| first(b).total_cmp(&first(a)).then(a.0.cmp(&b.0)));
        found.truncate(read);
        let local = locals(tree, side.node);
        // Every word of the file outside the function asked about.
        let mut elsewhere: HashMap<&str, u32> = HashMap::new();
        for part in [source.get(..own.start as usize), source.get(own.end as usize..)] {
            part.unwrap_or("").split(|c: char| !(c.is_alphanumeric() || c == '_')).for_each(|w| *elsewhere.entry(w).or_insert(0) += 1);
        }
        let folder = |p: &str| p.rsplit_once('/').map_or(String::new(), |x| x.0.to_owned());
        let home = folder(path);
        let class = |n: &str| n.rsplit_once('.').map(|x| x.0.to_owned());
        let named: Vec<&str> = tree.functions().map(|n| last(tree.name(n))).collect();
        let mirrored = |doc: Doc| laid::mirrored(&named, &functions.files[functions.docs[doc as usize].0 as usize].1.functions.iter().map(|g| last(&g.name)).collect::<Vec<_>>());
        let texts = self.texts(found.iter().map(|x| functions.get(x.0).0).filter(|p| *p != path).collect());
        let mut out: Vec<Found> = crate::parallel(&found, |(doc, i, _, f)| {
            let (mut f, w) = (*f, &windows[*i]);
            let (p, _, function) = functions.get(*doc);
            let text = if p == path { Some(side.text) } else { texts.get(p).map(|t| &**t) };
            let words = form(tree, &w.nodes, &local);
            f[62..71].fill(9.0);
            let mut values = 0;
            if let Some((t, node)) = text.and_then(|t| {
                let node = t.tree.functions().find(|n| t.tree.node(*n).start == function.start && t.tree.node(*n).end == function.end)?;
                Some((t, node))
            }) {
                let (inside, own) = (body(&t.tree, node), locals(&t.tree, node));
                let theirs = form(&t.tree, &inside, &own);
                let (after, tail) = laid::after(tree, side.node, &w.nodes);
                let l = laid(&Code::new(tree, &w.nodes, &local, None), &Code::new(&t.tree, &inside, &own, Some(node)), function.params.into(), &after);
                let same = class(&function.name) == class(&side.name) && p == path;
                let apart = laid::apart(p, (&t.tree, node), side.node, (p == path, folder(p) == home, same), l.object) || p != path && mirrored(*doc);
                let gives_none = !inside.iter().any(|n| laid::valued(&t.tree, *n)) && !inside.last().is_some_and(|n| !matches!(t.tree.node(*n).kind, Kind::Assign | Kind::Let | Kind::Loop | Kind::Return));
                let away = w.nodes.iter().any(|n| laid::goes(tree, *n, false));
                let ends = tail || w.nodes.last().is_some_and(|n| tree.node(*n).kind == Kind::Return);
                // Two names cannot come out of a call, nor one from what gives nothing, nor a way out from its middle.
                let misfit = l.gives > 1 || l.gives == 1 && gives_none || away && !ends;
                f[62..71].copy_from_slice(&[l.left_there, l.left_here, l.acts_there as f32, l.acts_here as f32, l.statements_here as f32, l.otherwise as f32, l.torn as f32, f32::from(u8::from(misfit)), f32::from(u8::from(apart))]);
                f[71] = l.bound;
                values = l.values;
                let (a, b) = (grams(&words), grams(&theirs));
                let both = a.intersection(&b).count() as f32;
                f[16] = both / b.len().max(1) as f32;
                f[17] = both / a.len().max(1) as f32;
                f[18] = run(&words, &theirs) as f32 / theirs.len().max(1) as f32;
                let mut returns = t.tree.subtree(node).filter(|n| t.tree.node(*n).kind == Kind::Return && t.tree.node(*n).size > 1);
                let short = body(&t.tree, node).last().is_some_and(|n| !matches!(t.tree.node(*n).kind, Kind::Assign | Kind::Let | Kind::Loop | Kind::Return));
                f[51] = if returns.next().is_some() { 2.0 } else { f32::from(u8::from(short)) };
            }
            let (inputs, made, leaves) = flow(side, w, &local);
            let outputs = made.len();
            f[21] = f32::from(function.statements);
            f[24] = (function.end_line - function.start_line + 1) as f32;
            let from = tree.node(w.nodes[0]).start as usize;
            let to = tree.node(w.nodes[w.nodes.len() - 1]).end as usize;
            let mut said = HashSet::new();
            for token in source.get(from..to).unwrap_or("").split(|c: char| !(c.is_alphanumeric() || c == '_')) {
                terms::words(token, |x| { said.insert(terms::stem(x).to_owned()); });
            }
            let title = stems(&function.name);
            f[25] = title.intersection(&said).count() as f32 / title.len().max(1) as f32;
            f[26] = queries[*i].alike(&Meaning::of(&crate::helpers::spaced(&function.name)));
            f[27] = f32::from(function.params);
            f[28] = inputs as f32;
            f[29] = (inputs as f32 - f32::from(function.params)).abs();
            f[30] = outputs as f32;
            f[31] = f32::from(u8::from(leaves));
            let theirs = folder(p);
            let near = theirs.split('/').zip(home.split('/')).take_while(|(a, b)| a == b).count();
            f[34] = near as f32 / theirs.split('/').count().max(home.split('/').count()) as f32;
            f[35] = f32::from(u8::from(p == path && class(&function.name).is_some() && class(&function.name) == class(&side.name)));
            f[36] = f32::from(u8::from(function.flags & flag::PRIVATE != 0 || last(&function.name).starts_with(['_', '#'])));
            let name = last(&function.name);
            f[37] = ((0..7).map(|n| index.count(terms::call(name, n))).sum::<usize>() as f32 + 1.0).ln();
            f[38] = self.namesakes.get(name).copied().unwrap_or(0) as f32;
            let (file, _) = functions.docs[*doc as usize];
            let used = functions.files[file as usize].1.functions.iter().map(|g| last(&g.name)).filter(|g| *g != name).any(|g| calls.iter().any(|c| c.contains(g)));
            f[39] = f32::from(u8::from(used));
            f[40] = (functions.docs.len() as f32).ln();
            f[41] = (windows.len() as f32).ln();
            f[50] = f32::from(u8::from(above.contains(doc)));
            let ends = w.nodes.last().is_some_and(|n| tree.node(*n).kind == Kind::Return);
            f[52] = if ends { 2.0 } else { outputs.min(1) as f32 };
            let mut words = HashSet::new();
            made.iter().for_each(|n| words.extend(stems(n)));
            f[53] = title.intersection(&words).count() as f32 / title.union(&words).count().max(1) as f32;
            let given: Vec<String> = made.iter().map(|n| crate::helpers::spaced(n)).collect();
            f[54] = if given.is_empty() { 0.0 } else { Meaning::of(&given.join(" ")).query().alike(&Meaning::of(&crate::helpers::spaced(&function.name))) };
            f[55] = meant_of[*doc as usize];
            f[57] = (elsewhere.get(last(&function.name)).copied().unwrap_or(0) as f32 + 1.0).ln();
            let mut near = 0;
            (0..7).for_each(|n| index.each(terms::call(last(&function.name), n), |d, _| near += u32::from(folder(functions.get(d).0) == home)));
            f[58] = (near as f32 + 1.0).ln();
            f[45] = f32::from(u8::from(calls.iter().any(|c| c.contains(name))));
            Found { doc: *doc, lines: w.lines, features: f, values }
        });
        for (k, from) in [(42, 0), (43, 3), (44, 16), (49, 26), (56, 55), (59, 53), (60, 2), (61, 25)] {
            let most = out.iter().map(|x| x.features[from]).fold(f32::MIN, f32::max);
            out.iter_mut().for_each(|x| x.features[k] = x.features[from] - most);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_trees_say_what_was_learnt() {
        let rows: Vec<(Vec<f32>, f32, f32)> = serde_json::from_str(include_str!("lines.test.json")).unwrap();
        assert!(rows.len() >= 20);
        for (numbers, order, chance) in rows {
            assert!((LINES_ORDER.score(&numbers) - order).abs() < 1e-3 && (LINES.chance(&numbers) - chance).abs() < 1e-4);
        }
    }
}
