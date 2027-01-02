//! Blocks that are the same but for some names, values or a statement or two.
//!
//! Every place of the text is laid beside the few places that go on like it
//! for the longest. Two places then grow together on both sides, as strings do
//! in a local alignment: what they share pays, what only one has costs, and
//! they stop when the cost has eaten too much.
use crate::regions::{long, siblings, Glyph, Place, Text};
use crate::record::{mix, Tag, What};
use crate::{region, stars, Edge, Family, Options, Stats};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// Places each one is laid beside, by shape and by name.
const NEIGHBOURS: usize = 6;
/// Earlier places with the same statement each one is laid beside: what was
/// copied is often close to its source.
const EARLIER: usize = 2;
/// Tokens two places share before they are looked at.
const SEED: u32 = 10;
/// Tokens that may be lost before two places part.
const DROP: f32 = 24.0;
/// Least worth of a pair, in tokens shared.
const LEAST: f32 = 20.0;
/// The same for two whole functions, however short: their limits are no accident.
const LEAST_WHOLE: f32 = 12.0;
/// Two places cut in the middle of a block must share this much more than the
/// whole statements in them.
const CUT: f32 = 1.5;
/// What opening a gap costs, and each token in it.
const GAP: (f32, f32) = (2.0, 0.5);
/// Pairs of statements looked at from one place, on each side. Only machines
/// of hundreds of alike cases ask for more.
const CELLS: usize = 1 << 13;
/// Tokens of one statement that are compared with another.
const LONGEST: usize = 64;

/// Two places and what they share, in tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pair {
    a: Place,
    b: Place,
    statements: u32,
    score: f32,
    /// Ends or starts inside a block.
    cut: bool,
}

struct Aligner<'t, 'a> {
    text: &'t Text<'a>,
    /// Other end of each block, on both its ends.
    twin: Vec<u32>,
}

/// Two symbols laid side by side, and what it brings.
type Step = (u32, u32, f32);

impl<'t, 'a> Aligner<'t, 'a> {
    fn new(text: &'t Text<'a>) -> Self {
        let mut twin: Vec<u32> = (0..text.glyphs.len() as u32).collect();
        let mut open: Vec<u32> = Vec::new();
        for (i, g) in text.glyphs.iter().enumerate() {
            while open.last().is_some_and(|o| text.glyphs[*o as usize].owner != g.owner && g.tag != Tag::Break) {
                open.pop();
            }
            match g.tag {
                Tag::Open => open.push(i as u32),
                Tag::Close => {
                    if let Some(o) = open.pop() {
                        (twin[o as usize], twin[i]) = (i as u32, o);
                    }
                }
                _ => {}
            }
        }
        Self { text, twin }
    }

    /// What two symbols side by side bring; `None` when they cannot be.
    fn gain(&self, a: u32, b: u32) -> Option<f32> {
        let (a, b) = (a as usize, b as usize);
        let (x, y): (&Glyph, &Glyph) = (&self.text.glyphs[a], &self.text.glyphs[b]);
        if !x.tag.statement() || !y.tag.statement() {
            return (x.tag == y.tag && x.tag != Tag::Break).then_some(0.0);
        }
        let (p, q) = (self.text.words(x), self.text.words(y));
        let (small, large) = (p.len().min(q.len()) as f32, p.len().max(q.len()) as f32);
        if self.text.named[a] == self.text.named[b] {
            return Some(small);
        }
        if self.text.shape[a] == self.text.shape[b] {
            let (mut names, mut same) = (0, 0);
            for (v, w) in p.zip(q).filter(|(v, w)| v.what == What::Name || w.what == What::Name) {
                names += 1;
                same += usize::from(v.named == w.named);
            }
            return Some(small * (0.2 + 0.8 * same as f32 / names.max(1) as f32));
        }
        let mut free = q.clone().take(LONGEST).enumerate().fold(0u64, |m, (i, _)| m | 1 << i);
        let mut shared = 0;
        for v in p.take(LONGEST) {
            let twin = q.clone().take(LONGEST).enumerate().find(|(i, w)| free >> i & 1 == 1 && w.named == v.named);
            if let Some((i, _)) = twin {
                free &= !(1 << i);
                shared += 1;
            }
        }
        Some(2.0 * shared as f32 - 1.2 * large)
    }

    /// Lay the places from `a` and `b` on side by side, going right or left,
    /// `room` symbols at most.
    fn grow(&self, a: u32, b: u32, right: bool, room: (u32, u32)) -> Vec<Step> {
        let at = |from: u32, k: u32| if right { from + k } else { from - k };
        // Where a gap that starts at the `k`th symbol ends, and its cost.
        let skip = |from: u32, k: u32| {
            let g = at(from, k);
            let end = match (self.text.glyphs[g as usize].tag, right) {
                (Tag::Open, true) | (Tag::Close, false) => self.twin[g as usize],
                (t, _) if t.statement() => g,
                _ => return None,
            };
            let place = (g.min(end), g.max(end) + 1);
            (end != g || self.text.glyphs[g as usize].tag.statement())
                .then(|| (k + place.1 - place.0, GAP.0 + GAP.1 * self.text.tokens(place) as f32))
        };
        // Reached cells, in an order where each comes after those it grows from.
        type Cell = (f32, (u32, u32), bool);
        // The next one is the last of `open`, and those it reaches are not far; `done` is in order.
        let mut open: Vec<((u32, u32), Cell)> = vec![((0, 0), (0.0, (0, 0), false))];
        let mut done: Vec<((u32, u32), Cell)> = Vec::new();
        let mut best = (0.0, (0, 0));
        while let Some((here, cell)) = open.pop().filter(|_| done.len() < CELLS) {
            let (i, j) = here;
            let score = cell.0;
            if score < best.0 - DROP {
                continue;
            }
            done.push((here, cell));
            if cell.2 && score > best.0 {
                best = (score, here);
            }
            let mut reach = |to: (u32, u32), score: f32, side: bool| {
                let place = open.len() - open.iter().rev().take_while(|o| o.0 < to).count();
                if place == 0 || open[place - 1].0 != to {
                    open.insert(place, (to, (score, here, side)));
                } else if score > open[place - 1].1 .0 {
                    open[place - 1].1 = (score, here, side);
                }
            };
            let (left, down) = (i < room.0, j < room.1);
            if left && down {
                if let Some(g) = self.gain(at(a, i), at(b, j)) {
                    reach((i + 1, j + 1), score + g, true);
                }
            }
            if left {
                if let Some((to, cost)) = skip(a, i).filter(|s| s.0 <= room.0) {
                    reach((to, j), score - cost, false);
                }
            }
            if down {
                if let Some((to, cost)) = skip(b, j).filter(|s| s.0 <= room.1) {
                    reach((i, to), score - cost, false);
                }
            }
        }
        let cell = |here: &(u32, u32)| done[done.binary_search_by_key(here, |d| d.0).expect("it was reached")].1;
        let mut out = Vec::new();
        let mut here = best.1;
        while here != (0, 0) {
            let (score, from, side) = cell(&here);
            if side {
                out.push((at(a, from.0), at(b, from.1), score - cell(&from).0));
            }
            here = from;
        }
        out.reverse();
        out
    }

    /// The blocks around two places that are alike. `seen` holds the symbols
    /// already laid side by side.
    fn around(&self, (a, b): (u32, u32), seen: &mut Seen, out: &mut Vec<Pair>) {
        let n = self.text.glyphs.len() as u32;
        // Two places of one text must not run into each other.
        let right = self.grow(a, b, true, (b - a, n - b));
        let Some(end) = right.last().map(|s| s.0 + 1) else { return };
        let mut path = if a > 0 { self.grow(a - 1, b - 1, false, (a, b - end)) } else { Vec::new() };
        path.reverse();
        path.extend(right);
        seen.extend(path.iter().map(|s| (s.0, s.1)));
        let (first, last) = (path[0].0, path[path.len() - 1]);
        let opens = |i: u32| self.text.glyphs.get(i as usize).is_some_and(|g| g.tag == Tag::Open);
        let cut = opens(last.0 + 1) || opens(last.1 + 1);
        let before = out.len();
        for (from, to) in siblings(&self.text.glyphs[first as usize..=last.0 as usize], cut) {
            let inside = (first + from as u32, first + to as u32);
            let from = path.partition_point(|s| s.0 < inside.0);
            let to = path.partition_point(|s| s.0 < inside.1);
            out.extend(self.whole(&path[from..to]));
        }
        let whole = out[before..].iter().map(|p| p.score).fold(LEAST, f32::max);
        self.apart(&path, &mut |path| {
            let (first, last) = (path[0], path[path.len() - 1]);
            out.extend(self.pair(path, (first.0, last.0 + 1), (first.1, last.1 + 1), true).filter(|p| p.score >= CUT * whole));
        });
    }

    /// The parts of a path that stand in one function each, from a statement to a statement: the end of one and the
    /// start of the next cannot be moved together, nor a function without its end.
    fn apart(&self, path: &[Step], out: &mut impl FnMut(&[Step])) {
        let statement = |s: &Step| self.text.glyphs[s.0 as usize].tag.statement();
        let (Some(from), Some(to)) = (path.iter().position(statement), path.iter().rposition(statement)) else { return };
        let path = &path[from..=to];
        let (first, last) = (path[0], path[to - from]);
        // A function that ends with the last statement is whole.
        let ends = |to: u32| to + self.text.glyphs[to as usize + 1..].iter().take_while(|g| g.tag == Tag::Close).count() as u32;
        let (one, other) = (ends(last.0), ends(last.1));
        let crosses = |i: u32, from: u32, to: u32| self.text.glyphs[i as usize].lambda && !(from..=to).contains(&self.twin[i as usize]);
        let Some(at) = path.iter().position(|s| crosses(s.0, first.0, one) || crosses(s.1, first.1, other)) else { return out(path) };
        let tag = |s: &Step| self.text.glyphs[s.0 as usize].tag;
        let mut before = at;
        if tag(&path[at]) == Tag::Open {
            // The statement that holds the function goes with it.
            let mut depth = 0;
            before = path[..at].iter().rposition(|s| {
                depth += match tag(s) {
                    Tag::Close => 1,
                    Tag::Open => -1,
                    _ => 0,
                };
                depth == 0 && tag(s).statement()
            }).unwrap_or(0);
        }
        self.apart(&path[..before], out);
        self.apart(&path[at + 1..], out);
    }

    /// The longest part of a path that is whole statements on both sides.
    fn whole(&self, path: &[Step]) -> Option<Pair> {
        let tag = |s: &Step| self.text.glyphs[s.0 as usize].tag;
        let from = path.iter().position(|s| tag(s).statement())?;
        let (mut depth, mut tokens) = (0i32, 0);
        let mut last = None;
        for s in &path[from..] {
            depth += match tag(s) {
                Tag::Open => 1,
                Tag::Close => -1,
                _ => 0,
            };
            if depth < 0 {
                break;
            }
            tokens += self.text.tokens((s.0, s.0 + 1));
            // A block only one of them has belongs to the statement before it.
            let past = |i: u32| {
                let mut i = i + 1;
                while self.text.glyphs.get(i as usize).is_some_and(|g| g.tag == Tag::Open) {
                    i = self.twin[i as usize] + 1;
                }
                i
            };
            if depth == 0 {
                let (a, b) = (past(s.0), past(s.1));
                let alone = self.text.tokens((s.0 + 1, a)) + self.text.tokens((s.1 + 1, b));
                if alone * 4 <= tokens {
                    last = Some((a, b));
                }
            }
        }
        let (a, b) = last?;
        self.pair(&path[from..], (path[from].0, a), (path[from].1, b), false)
    }

    /// What two places share, if it is enough.
    fn pair(&self, path: &[Step], a: Place, b: Place, cut: bool) -> Option<Pair> {
        let (mut score, mut statements, mut both) = (0.0, 0, (0, 0));
        for s in path.iter().take_while(|s| s.0 < a.1) {
            score += s.2;
            statements += u32::from(self.text.glyphs[s.0 as usize].tag.statement());
            both.0 += self.text.tokens((s.0, s.0 + 1));
            both.1 += self.text.tokens((s.1, s.1 + 1));
        }
        let alone = (self.text.tokens(a) - both.0) + (self.text.tokens(b) - both.1);
        score -= GAP.1 * alone as f32;
        let whole = |p: Place| !cut && statements >= 3 && self.text.statements(p) >= self.text.w.unit(self.text.owner(p)).statements;
        let enough = score >= LEAST && long(statements, score as u32, 3) || score >= LEAST_WHOLE && whole(a) && whole(b);
        enough.then_some(Pair { a, b, statements, score, cut })
    }
}

/// For pairs of places, asked for millions of times: nobody chooses them to collide.
#[derive(Default)]
struct Quick(u64);

impl Hasher for Quick {
    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|b| self.write_u32((*b).into()));
    }

    fn write_u32(&mut self, x: u32) {
        self.0 = (self.0.rotate_left(26) ^ u64::from(x)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }

    fn finish(&self) -> u64 {
        self.0 ^ self.0 >> 32
    }
}

/// Places already laid side by side.
type Seen = HashSet<(u32, u32), BuildHasherDefault<Quick>>;

/// Where to look: `(i, j)`, once each, where nothing before them is equal.
pub fn seeds(text: &Text, sorted: [&region::Ordered; 2]) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (symbols, sorted) in [&text.named, &text.shape].into_iter().zip(sorted) {
        let mut earlier: HashMap<u32, [u32; EARLIER]> = HashMap::new();
        for (j, symbol) in (0u32..).zip(symbols) {
            if text.glyphs[j as usize].tag.statement() && text.tokens((j, j + 1)) >= SEED {
                let last = earlier.entry(*symbol).or_insert([u32::MAX; EARLIER]);
                out.extend(last.iter().filter(|i| **i != u32::MAX).map(|i| (*i, j)));
                last.rotate_right(1);
                last[0] = j;
            }
        }
        region::neighbours(sorted, NEIGHBOURS, |mut i, mut j, shared| {
            if text.tokens((i, i + shared)) < SEED {
                return;
            }
            while i > 0 && symbols[i as usize - 1] == symbols[j as usize - 1] {
                (i, j) = (i - 1, j - 1);
            }
            out.push((i, j));
        });
        out.sort_unstable();
        out.dedup();
    }
    // Those of the same two functions together.
    out.sort_by_cached_key(|(i, j)| (text.owner((*i, *i)), text.owner((*j, *j)), *i, *j));
    out
}

/// Pairs that no better one holds.
fn best(text: &Text, mut pairs: Vec<Pair>) -> Vec<Pair> {
    pairs.sort_unstable_by(|x, y| y.score.total_cmp(&x.score).then((x.a, x.b).cmp(&(y.a, y.b))));
    let mut told: HashMap<(u32, u32), Vec<Pair>> = HashMap::new();
    let holds = |of: Place, p: Place| {
        let shared = of.1.min(p.1).saturating_sub(of.0.max(p.0));
        shared * 2 > p.1 - p.0
    };
    pairs.retain(|p| {
        let list = told.entry((text.owner(p.a), text.owner(p.b))).or_default();
        let new = !list.iter().any(|t| t.cut <= p.cut && holds(t.a, p.a) && holds(t.b, p.b));
        if new {
            list.push(*p);
        }
        new
    });
    pairs
}

/// One number for places that are nearly the same.
fn cluster(text: &Text, pairs: &[Pair]) -> HashMap<Place, u32> {
    let mut places: Vec<Place> = pairs.iter().flat_map(|p| [p.a, p.b]).collect();
    places.sort_unstable();
    places.dedup();
    let mut out: HashMap<Place, u32> = HashMap::new();
    let mut open: Vec<(Place, u32)> = Vec::new();
    for (n, p) in places.into_iter().enumerate() {
        open.retain(|(o, _)| o.1 > p.0 && text.owner(*o) == text.owner(p));
        let same = open.iter().find(|(o, _)| {
            let shared = o.1.min(p.1) - p.0;
            shared * 10 >= 7 * (o.1.max(p.1) - o.0)
        });
        let class = same.map_or(n as u32, |s| s.1);
        if same.is_none() {
            open.push((p, class));
        }
        out.insert(p, class);
    }
    out
}

/// What places laid side by side gave, kept from one reading of a project to the next: after
/// a file changes, most of it is the same.
#[derive(Default, Serialize, Deserialize)]
pub struct Laid {
    /// A number for what each file holds, said by who asks.
    #[serde(skip)]
    pub files: Vec<u64>,
    /// A number for one function, all the places it is laid beside and what these hold; then
    /// its blocks, from one to another. In order.
    known: Vec<(u64, u32, u32)>,
    blocks: Vec<Block>,
    /// A number for each function that has a set, and what it holds; then the sets that are alike.
    pub sets: Vec<u64>,
    pub alike: Vec<(u32, u32, f32)>,
}

/// A [`Pair`] by its distance to the places it comes from, which are the `seed`th of its function.
#[derive(Clone, Copy, Serialize, Deserialize)]
struct Block {
    seed: u32,
    a: (i32, u32),
    b: (i32, u32),
    statements: u32,
    score: f32,
    cut: bool,
}

impl Block {
    fn of(p: &Pair, seed: u32, (i, j): (u32, u32)) -> Self {
        let from = |p: Place, i: u32| (p.0 as i32 - i as i32, p.1 - p.0);
        Self { seed, a: from(p.a, i), b: from(p.b, j), statements: p.statements, score: p.score, cut: p.cut }
    }

    fn pair(&self, seeds: &[(u32, u32)]) -> Pair {
        let (i, j) = seeds[self.seed as usize];
        let at = |(from, count): (i32, u32), i: u32| (i.wrapping_add_signed(from), i.wrapping_add_signed(from) + count);
        Pair { a: at(self.a, i), b: at(self.b, j), statements: self.statements, score: self.score, cut: self.cut }
    }
}

impl Laid {
    fn blocks(&self, key: u64) -> Option<&[Block]> {
        let n = self.known.binary_search_by_key(&key, |k| k.0).ok()?;
        self.blocks.get(self.known[n].1 as usize..self.known[n].2 as usize)
    }
}

/// All the pairs of blocks around `seeds`, with those of `laid` that are still true.
fn lay(text: &Text, seeds: &[(u32, u32)], threads: usize, laid: Option<&mut Laid>) -> Vec<Pair> {
    let aligner = Aligner::new(text);
    let owner = |i: u32| text.owner((i, i));
    // Those of one function together, and enough of them in a slice.
    let mut slices: Vec<&[(u32, u32)]> = Vec::new();
    let mut from = 0;
    let mut at = 0;
    for of in seeds.chunk_by(|x, y| owner(x.0) == owner(y.0)) {
        at += of.len();
        if at - from >= 1024 || at == seeds.len() {
            slices.push(&seeds[from..at]);
            from = at;
        }
    }
    let parts = laid.as_ref().map(|l| text.parts(&l.files));
    let number = |parts: &[(u64, u32)], of: &[(u32, u32)]| {
        let place = |h: u64, i: u32| {
            let (file, unit) = text.at(owner(i));
            mix(mix(h, parts[file].0), u64::from(unit) << 32 | u64::from(i - parts[file].1))
        };
        of.iter().fold(0, |h, (i, j)| place(place(h, *i), *j))
    };
    let before = laid.as_deref();
    type Found = (Vec<Pair>, Vec<(u64, u32, u32)>, Vec<Block>);
    let found = crate::parallel(threads, &slices, |part, (pairs, known, blocks): &mut Found| {
        let mut seen = Seen::default();
        for of in part.chunk_by(|x, y| owner(x.0) == owner(y.0)) {
            let key = parts.as_ref().map(|parts| number(parts, of));
            let from = blocks.len() as u32;
            if let Some(same) = key.and_then(|key| before?.blocks(key)) {
                pairs.extend(same.iter().map(|b| b.pair(of)));
                blocks.extend(same);
            } else {
                let mut other = u32::MAX;
                for (n, (i, j)) in of.iter().enumerate() {
                    if owner(*j) != other {
                        other = owner(*j);
                        seen.clear();
                    }
                    if !seen.contains(&(*i, *j)) {
                        let from = pairs.len();
                        aligner.around((*i, *j), &mut seen, pairs);
                        if key.is_some() {
                            blocks.extend(pairs[from..].iter().map(|p| Block::of(p, n as u32, (*i, *j))));
                        }
                    }
                }
            }
            known.extend(key.map(|key| (key, from, blocks.len() as u32)));
        }
    });
    let mut out = Vec::new();
    let mut now = Laid::default();
    for (pairs, known, blocks) in found {
        out.extend(pairs);
        let first = now.blocks.len() as u32;
        now.known.extend(known.into_iter().map(|(key, from, to)| (key, first + from, first + to)));
        now.blocks.extend(blocks);
    }
    if let Some(laid) = laid {
        now.known.sort_unstable();
        (laid.known, laid.blocks) = (now.known, now.blocks);
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub fn families(
    text: &Text,
    mut seeds: Vec<(u32, u32)>,
    asked: &[bool],
    options: &Options,
    stats: &mut Stats,
    known: &(dyn Fn(u32, u32) -> bool + Sync),
    laid: Option<&mut Laid>,
    out: &mut Vec<Family>,
) {
    seeds.retain(|(i, j)| [i, j].iter().any(|g| asked[text.owner((**g, **g)) as usize]));
    stats.seeds = seeds.len();
    let mut pairs = lay(text, &seeds, options.threads, laid);
    stats.aligned = pairs.len();
    pairs.retain(|p| {
        let same = p.a.1 - p.a.0 == p.b.1 - p.b.0
            && text.named[p.a.0 as usize..p.a.1 as usize] == text.named[p.b.0 as usize..p.b.1 as usize];
        // Two functions told as a pair say it all, unless it is a small part of them.
        let (a, b) = (text.owner(p.a), text.owner(p.b));
        let least = text.w.unit(a).statements.min(text.w.unit(b).statements);
        !(same && !p.cut && long(p.statements, text.tokens(p.a), options.region)) && !(a != b && p.statements * 2 >= least && known(a, b))
    });
    let pairs = best(text, pairs);
    let class = cluster(text, &pairs);
    let mut edges: BTreeMap<(u32, u32), Edge> = BTreeMap::new();
    // The best pair of two clusters comes first.
    for (n, p) in pairs.iter().enumerate() {
        let (x, y) = (class[&p.a], class[&p.b]);
        if x != y {
            edges.entry((x.min(y), x.max(y))).or_insert(Edge { pairs: 1, alike: p.score, a: n as u32, b: n as u32 });
        }
    }
    let edges: Vec<_> = edges.iter().collect();
    let mut told: Vec<(u32, Vec<(Place, f32)>)> = Vec::new();
    stars(&edges, |centre, spokes, _| {
        let mut spokes: Vec<&Pair> = spokes.iter().map(|e| &pairs[edges[*e].1.a as usize]).collect();
        spokes.sort_by(|x, y| y.score.total_cmp(&x.score).then((x.a, x.b).cmp(&(y.a, y.b))));
        let ends = |p: &Pair| if class[&p.a] == centre { (p.a, p.b) } else { (p.b, p.a) };
        let mut places = vec![(ends(spokes[0]).0, 1.0)];
        places.extend(spokes.iter().map(|p| {
            let (a, b) = ends(p);
            (b, p.score / text.tokens(a).max(text.tokens(b)).max(1) as f32)
        }));
        told.push((spokes[0].statements, places));
    });
    let slices: Vec<_> = told.chunks(64).collect();
    let families = crate::parallel(options.threads, &slices, |part, out: &mut Vec<Family>| out.extend(part.iter().map(|(statements, places)| text.family(*statements, places))));
    out.extend(families.into_iter().flatten());
}
