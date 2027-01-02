//! The statements of a repository as one text, and the runs of them found in
//! several places.
use crate::record::{mix, trait_, unclosed, Step, Tag};
use crate::{choose2, near, region, second, Classes, Family, Level, Member, Options, Rank, Stats, World};
use std::collections::{HashMap, HashSet};

/// One symbol of the text.
#[derive(Clone, Copy)]
pub struct Glyph {
    pub owner: u32,
    /// Steps it stands for.
    pub from: u32,
    pub to: u32,
    pub tag: Tag,
    /// See [`Step::lambda`].
    pub lambda: bool,
}

/// Four times the same statement or more is a table: one symbol, so that two
/// tables match whatever their length and no run of them explodes.
const RUN: usize = 4;
/// Tokens in the shortest region: four statements that say next to nothing
/// are found everywhere.
const LEAST_TOKENS: u32 = 20;
/// Tokens that make a region of two statements, and statements that make one
/// whatever they say.
const LONG_TOKENS: u32 = 30;
const LONG: u32 = 6;

/// Whether so many statements, of so many tokens, are worth a look.
pub fn long(statements: u32, tokens: u32, least: u32) -> bool {
    statements >= LONG || statements >= least && tokens >= LEAST_TOKENS || statements >= 2 && tokens >= LONG_TOKENS
}

/// Symbols from one to another, the last one left out.
pub type Place = (u32, u32);

pub struct Text<'a> {
    pub w: &'a World<'a>,
    renamed: &'a Classes,
    pub glyphs: Vec<Glyph>,
    /// Equal where the statements are, but for locals and literals.
    pub named: Vec<u32>,
    /// Equal where they are whatever the names.
    pub shape: Vec<u32>,
    /// Statements and tokens before each symbol.
    statements: Vec<u32>,
    tokens: Vec<u32>,
}

/// Dense numbers for equal keys; `None` is equal to nothing.
fn dense(keys: impl Iterator<Item = Option<(u32, u8)>>) -> Vec<u32> {
    let mut known: HashMap<(u32, u8), u32> = HashMap::new();
    let mut wall = u32::MAX;
    keys.map(|k| match k {
        Some(k) => {
            let next = known.len() as u32;
            *known.entry(k).or_insert(next)
        }
        None => {
            wall -= 1;
            wall
        }
    })
    .collect()
}

/// Whether a function is the one that stands for those equal to it.
fn is_first(renamed: &Classes, u: u32) -> bool {
    let c = renamed.of[u as usize];
    c != u32::MAX && renamed.members[c as usize][0] == u
}

/// Of each file, a number for what it holds, which `files` has, and for those of its functions
/// that stand for others.
pub fn told(w: &World, renamed: &Classes, files: &[u64]) -> Vec<u64> {
    let units = |f: usize| w.first[f]..w.first.get(f + 1).copied().unwrap_or(w.at.len() as u32);
    files.iter().enumerate().map(|(f, holds)| units(f).fold(*holds, |h, u| mix(h, is_first(renamed, u).into()))).collect()
}

impl<'a> Text<'a> {
    pub fn new(w: &'a World<'a>, renamed: &'a Classes) -> Self {
        let mut glyphs: Vec<Glyph> = Vec::new();
        let is_first = |u: u32| is_first(renamed, u);
        for (f, file) in w.files.iter().enumerate() {
            let module = w.first[f];
            if !is_first(module) {
                continue;
            }
            let r = &file.record;
            let mut open: Vec<u32> = vec![0];
            let mut next = 1;
            let wall = |s: u32| Glyph { owner: module, from: s, to: s, tag: Tag::Break, lambda: false };
            let mut s = 0u32;
            while (s as usize) < r.steps.len() {
                while open.len() > 1 && s >= r.units[open[open.len() - 1] as usize].steps.1 {
                    open.pop();
                    glyphs.push(wall(s));
                }
                while next < r.units.len() && r.units[next].steps.0 <= s {
                    // A lambda belongs to the statement that holds it.
                    if !r.units[next].is(trait_::LAMBDA) && r.units[next].steps.1 > s {
                        open.push(next as u32);
                        glyphs.push(wall(s));
                    }
                    next += 1;
                }
                let owner = module + open[open.len() - 1];
                let step = &r.steps[s as usize];
                let mut to = s + 1;
                if step.tag == Tag::Break || !is_first(owner) {
                    glyphs.push(wall(s));
                    s = to;
                    continue;
                }
                if step.tag.statement() {
                    // Its parent may go on with the same statement.
                    let end = r.units[(owner - module) as usize].steps.1;
                    while to < end && r.steps.get(to as usize).is_some_and(|n| n.sym == step.sym && n.tag == step.tag) {
                        to += 1;
                    }
                    if ((to - s) as usize) < RUN {
                        to = s + 1;
                    }
                }
                glyphs.push(Glyph { owner, from: s, to, tag: step.tag, lambda: step.lambda });
                s = to;
            }
            glyphs.push(wall(s));
        }
        let mut out = Self { w, renamed, glyphs, named: vec![], shape: vec![], statements: vec![0], tokens: vec![0] };
        let kind = |g: &Glyph| u8::from(g.to - g.from > 1) << 1 | u8::from(g.tag.statement());
        let named = |g: &Glyph| out.record(g.owner).steps[g.from as usize].sym;
        let shape = |g: &Glyph| {
            let words = out.words(g).fold(g.tag.statement() as u64, |h, w| mix(h, w.shape.into()));
            (words ^ (words >> 32)) as u32
        };
        let keys = |of: &dyn Fn(&Glyph) -> u32| {
            dense(out.glyphs.iter().map(|g| (g.tag != Tag::Break).then(|| (of(g), kind(g)))))
        };
        (out.named, out.shape) = (keys(&named), keys(&shape));
        for g in &out.glyphs {
            let statements = if g.tag.statement() { g.to - g.from } else { 0 };
            let tokens = if g.tag == Tag::Break { 0 } else { out.words(g).len() as u32 };
            out.statements.push(out.statements[out.statements.len() - 1] + statements);
            out.tokens.push(out.tokens[out.tokens.len() - 1] + tokens);
        }
        out
    }

    fn record(&self, owner: u32) -> &'a crate::Record {
        &self.w.files[self.w.at[owner as usize].0 as usize].record
    }

    /// The tokens of a symbol; of one statement for a table.
    pub fn words(&self, g: &Glyph) -> impl ExactSizeIterator<Item = &'a crate::record::Word> + Clone {
        let r = self.record(g.owner);
        let start = |s: u32| r.steps.get(s as usize).map_or(r.tokens.len(), |s| s.token as usize);
        let end = self.w.unit(g.owner).tokens.1 as usize;
        let (from, to) = (start(g.from).min(end), start(g.from + 1).min(end));
        r.tokens[from..to].iter().map(|t| &r.words[*t as usize])
    }

    /// Of each file, a number for its part of the text, where `files` has one for what it
    /// holds; and the first symbol of that part.
    pub fn parts(&self, files: &[u64]) -> Vec<(u64, u32)> {
        let mut out: Vec<(u64, u32)> = told(self.w, self.renamed, files).into_iter().map(|h| (h, 0)).collect();
        for (i, g) in self.glyphs.iter().enumerate().rev() {
            out[self.w.at[g.owner as usize].0 as usize].1 = i as u32;
        }
        out
    }

    /// The file of a function, and which one of it.
    pub fn at(&self, owner: u32) -> (usize, u32) {
        let (file, unit) = self.w.at[owner as usize];
        (file as usize, unit)
    }

    pub fn owner(&self, p: Place) -> u32 {
        self.glyphs[p.0 as usize].owner
    }

    pub fn statements(&self, p: Place) -> u32 {
        self.statements[p.1 as usize] - self.statements[p.0 as usize]
    }

    pub fn tokens(&self, p: Place) -> u32 {
        self.tokens[p.1 as usize] - self.tokens[p.0 as usize]
    }

    fn steps(&self, p: Place) -> (u32, u32) {
        (self.glyphs[p.0 as usize].from, self.glyphs[p.1 as usize - 1].to)
    }

    fn rank(&self, p: Place) -> Rank {
        let owner = self.owner(p);
        let (from, to) = self.steps(p);
        let steps: Vec<&Step> = self.record(owner).steps[from as usize..to as usize].iter().filter(|s| s.tag.statement()).collect();
        let plain = steps.iter().filter(|s| s.tag == Tag::Plain).count();
        let heads: HashSet<u32> = steps.iter().map(|s| s.sym).collect();
        match self.w.rank(owner) {
            Rank::Foreign => Rank::Foreign,
            _ if plain == steps.len() || heads.len() * 3 <= steps.len() => Rank::Boilerplate,
            r => r,
        }
    }

    fn member(&self, p: Place, alike: f32) -> Member {
        let owner = self.owner(p);
        let steps = self.steps(p);
        let inside = &self.record(owner).steps[steps.0 as usize..steps.1 as usize];
        // A statement whose block is cut ends beyond the region.
        let open = unclosed(inside);
        let last = inside.iter().enumerate().filter(|(i, _)| !open.contains(i)).map(|(_, s)| s.end_line).max().unwrap_or(0);
        let lines = (inside[0].line, last.max(inside[0].line));
        let copies = self.renamed.members[self.renamed.of[owner as usize] as usize].len();
        Member { steps, lines, ..self.w.member(owner, copies, alike) }
    }

    /// The first place, then those it is compared with and how alike they are.
    pub fn family(&self, statements: u32, places: &[(Place, f32)]) -> Family {
        Family {
            level: Level::Region,
            rank: second(places.iter().map(|p| self.rank(p.0))),
            statements,
            members: places.iter().map(|(p, alike)| self.member(*p, *alike)).collect(),
            pairs: choose2(places.len() as u64),
            score: 0.0,
        }
    }
}

/// Two things done at once.
fn beside<A: Send, B>(a: impl FnOnce() -> A + Send, b: impl FnOnce() -> B) -> (A, B) {
    std::thread::scope(|scope| {
        let a = scope.spawn(a);
        let b = b();
        (a.join().unwrap_or_else(|e| std::panic::resume_unwind(e)), b)
    })
}

/// Regions with the same text, then those that differ by a few names or
/// statements. `asked`: the functions one of which a pair of the latter needs. `known` says that two functions are already told as a pair.
#[allow(clippy::too_many_arguments)]
pub fn regions(
    w: &World,
    renamed: &Classes,
    asked: &[bool],
    options: &Options,
    stats: &mut Stats,
    known: &(dyn Fn(u32, u32) -> bool + Sync),
    laid: Option<&mut near::Laid>,
    out: &mut Vec<Family>,
) {
    let text = Text::new(w, renamed);
    stats.steps = text.glyphs.len();
    let (named, shape) = beside(|| region::ordered(&text.named), || region::ordered(&text.shape));
    let mut count = Stats::default();
    let mut exact_ones = Vec::new();
    let ((), seeds) = beside(|| exact(&text, &named, options, &mut count, known, &mut exact_ones), || near::seeds(&text, [&named, &shape]));
    (stats.repeats, stats.covered) = (count.repeats, stats.covered + count.covered);
    out.extend(exact_ones);
    near::families(&text, seeds, asked, options, stats, known, laid, out);
}

fn exact(text: &Text, sorted: &region::Ordered, options: &Options, stats: &mut Stats, known: &(dyn Fn(u32, u32) -> bool + Sync), out: &mut Vec<Family>) {
    struct Found {
        statements: u32,
        places: Vec<Place>,
    }
    let long = |p: Place| long(text.statements(p), text.tokens(p), options.region);
    let rolling = Rolling::new(&text.named);
    let mut found: Vec<Found> = Vec::new();
    let mut repeats = 0u64;
    // The same stretch comes from every repeat around it, and the one with the
    // most places has them all. In a state machine of 2,000 alike cases, each
    // of 1,000 repeats holds up to 2,000 stretches: keep one of each.
    let mut widest: HashMap<(u64, u32), (usize, usize, u32)> = HashMap::new();
    let mut places_of: Vec<Vec<u32>> = Vec::new();
    // From one glyph on, which may stand for a long table: only then does each
    // stretch come at least once with all its places.
    region::repeats(&text.named, sorted, 1, |r| {
        let first = r.at[0];
        if !r.at.iter().any(|a| long((*a, a + r.len as u32))) {
            return;
        }
        repeats += 1;
        // Does any copy go on with a block the others do not have?
        let cut = r.at.iter().any(|a| text.glyphs.get(*a as usize + r.len).is_some_and(|g| g.tag == Tag::Open));
        let shared = &text.glyphs[first as usize..first as usize + r.len];
        for (from, to) in siblings(shared, cut) {
            let (a, length) = (first + from as u32, (to - from) as u32);
            let best = widest.entry((rolling.of(a, a + length), length)).or_default();
            if r.at.len() > best.0 {
                *best = (r.at.len(), places_of.len(), from as u32);
            }
        }
        places_of.push(r.at);
    });
    for ((_, length), (_, repeat, from)) in widest {
        let mut places: Vec<(u32, u32)> = Vec::new();
        for a in &places_of[repeat] {
            let place = (a + from, a + from + length);
            // Runs of like statements make one glyph: equal text, other counts.
            if long(place) && places.last().is_none_or(|(_, end)| *end <= place.0) {
                places.push(place);
            }
        }
        let statements = places.iter().map(|(a, b)| text.statements((*a, *b))).min().unwrap_or(0);
        if places.len() > 1 {
            found.push(Found { statements, places });
        }
    }
    drop(places_of);
    stats.repeats = repeats;
    found.sort_by(|a, b| b.statements.cmp(&a.statements).then(b.places.len().cmp(&a.places.len())).then_with(|| a.places.cmp(&b.places)));
    // Regions already told, by function: `(from, to, place in `kept`)`.
    let mut told: HashMap<u32, Vec<(u32, u32, usize)>> = HashMap::new();
    // Its places, the longest first; a shorter part found elsewhere joins them.
    let mut kept: Vec<Vec<((u32, u32), u32)>> = Vec::new();
    let mut lengths: Vec<u32> = Vec::new();
    for f in &found {
        let holders = |p: &(u32, u32)| -> Vec<usize> {
            told.get(&text.owner(*p))
                .map(|l| l.iter().filter(|(a, b, _)| *a <= p.0 && p.1 <= *b).map(|t| t.2).collect())
                .unwrap_or_default()
        };
        let mut each: Vec<Vec<usize>> = f.places.iter().map(holders).collect();
        // Two places of one family may overlap: one vote, or a place told
        // twice would pay for one that is not.
        for e in &mut each {
            e.sort_unstable();
            e.dedup();
        }
        let mut votes: HashMap<usize, usize> = HashMap::new();
        each.iter().flatten().for_each(|k| *votes.entry(*k).or_default() += 1);
        let best = votes.iter().map(|(k, n)| (*n, std::cmp::Reverse(*k))).max();
        let new = |k: usize| f.places.iter().zip(&each).filter(move |(_, e)| !e.contains(&k)).map(|(p, _)| *p);
        let into = match best {
            Some((n, _)) if n == f.places.len() => continue,
            // Mostly the same places, cut a little shorter by the others.
            Some((n, k)) if n * 2 >= f.places.len() && f.statements * 2 >= lengths[k.0] => k.0,
            _ => {
                kept.push(Vec::new());
                lengths.push(f.statements);
                kept.len() - 1
            }
        };
        let add: Vec<(u32, u32)> = new(into).collect();
        for p in add {
            told.entry(text.owner(p)).or_default().push((p.0, p.1, into));
            kept[into].push((p, f.statements));
        }
    }
    for (places, length) in kept.iter().zip(&lengths) {
        let places: Vec<(Place, f32)> = places.iter().map(|(p, n)| (*p, *n as f32 / *length as f32)).collect();
        let zero = text.owner(places[0].0);
        if places[1..].iter().all(|p| text.owner(p.0) != zero && known(zero, text.owner(p.0))) {
            stats.covered += 1;
            continue;
        }
        out.push(text.family(*length, &places));
    }
}

/// Hash of any part of a text in constant time (polynomial, modulo 2^61 - 1).
struct Rolling {
    prefix: Vec<u64>,
    power: Vec<u64>,
}

impl Rolling {
    const PRIME: u128 = (1 << 61) - 1;
    const BASE: u128 = 0x1b87_3593_cc9e_2d51;

    fn new(text: &[u32]) -> Self {
        let (mut prefix, mut power) = (vec![0u64], vec![1u64]);
        for (i, s) in text.iter().enumerate() {
            prefix.push(((u128::from(prefix[i]) * Self::BASE + u128::from(*s) + 1) % Self::PRIME) as u64);
            power.push((u128::from(power[i]) * Self::BASE % Self::PRIME) as u64);
        }
        Self { prefix, power }
    }
    fn of(&self, a: u32, b: u32) -> u64 {
        let head = u128::from(self.prefix[a as usize]) * u128::from(self.power[(b - a) as usize]) % Self::PRIME;
        ((u128::from(self.prefix[b as usize]) + Self::PRIME - head) % Self::PRIME) as u64
    }
}

/// The stretches of a run that are whole statements side by side: what could
/// be cut out and put in a function.
pub fn siblings(run: &[Glyph], cut: bool) -> Vec<(usize, usize)> {
    struct Row {
        from: Option<usize>,
        last: usize,
    }
    let mut out = Vec::new();
    let mut rows = vec![Row { from: None, last: 0 }];
    for (i, g) in run.iter().enumerate() {
        let top = rows.len() - 1;
        match g.tag {
            Tag::Open => rows.push(Row { from: None, last: i }),
            Tag::Close => {
                let row = rows.pop().expect("never empty");
                match rows.last() {
                    // The statement that owns the block is in the run.
                    Some(above) if above.from.is_some() => {}
                    // It is not: the block stands alone.
                    Some(_) => out.extend(row.from.map(|f| (f, i))),
                    None => {
                        out.extend(row.from.map(|f| (f, i)));
                        rows.push(Row { from: None, last: 0 });
                    }
                }
            }
            Tag::Break => {}
            _ => {
                rows[top].from.get_or_insert(i);
                rows[top].last = i;
            }
        }
    }
    let deepest = rows.len() - 1;
    for (depth, row) in rows.iter().enumerate() {
        let Some(from) = row.from else { continue };
        // The last statement of an outer row is still open.
        let to = if depth < deepest || cut { row.last } else { run.len() };
        if to > from {
            out.push((from, to));
        }
    }
    out
}
