//! What is measured of a family to tell how often it is worth merging: the
//! same numbers for functions and for blocks, in every language, from the
//! records alone.
//!
//! The *seam* of a block is what a function in its place would take and give
//! back: values read that were set before it, values set in it and read after
//! it, jumps that leave it. After "What extraction cannot slim" (arXiv
//! 2611.10545, November 2026), which uses it to cut long methods.
use crate::diff::{self, Side};
use crate::record::{flow, trait_, Tag, What};
use crate::{path_traits, renamed, Index, Level, Member};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const NAMES: [&str; 74] = [
    "level", "alike", "alike_mean", "signature", "one_to_one", "swap_local", "swap_name", "swap_literal",
    "swap_type", "swap_uses", "only_least", "only_most", "changed", "aligned", "statements_least",
    "statements_most", "tokens_least", "tokens_ratio", "lines_least", "line_tokens", "control", "control_share",
    "heads", "plain", "calls", "calls_share", "literals", "literals_same", "names_shared", "names_mean",
    "names_rarest", "names_apart", "inputs", "outputs", "returns", "jumps", "parameters", "saved_tokens",
    "saved_statements", "members", "copies", "same_file", "same_holder", "other_holder", "same_folder", "path_shared",
    "same_stem", "same_name", "name_units", "name_holders", "constructor", "trivial", "assigns", "table",
    "test_both", "test_one", "module", "lambda", "generated", "unit_least", "unit_most", "file_least", "file_most",
    "apart", "nested", "unit_statements", "cut",
    // Of the whole family.
    "files", "folders", "holders", "names", "alike_least", "one_top", "project",
];
pub const FEATURES: usize = NAMES.len();

/// What a repository says of its names and files, for all its families.
pub struct Worth<'a> {
    index: &'a Index,
    /// Files that use each outside name.
    names: HashMap<u32, u32>,
    /// Functions of each name, and the classes they are in.
    units: HashMap<&'a str, (u32, HashSet<&'a str>)>,
    /// Share of the other functions of each file that another file has too: a
    /// small file with one copied function is not a copied file.
    shared: Vec<f32>,
}

/// One place, read once.
struct Read<'a> {
    side: Side<'a>,
    names: Vec<u32>,
    literals: Vec<&'a str>,
    statements: u32,
    control: u32,
    plain: u32,
    heads: usize,
    calls: u32,
    depth: i32,
    /// Blocks it leaves open, or closes without having opened them.
    cut: i32,
    seam: Seam,
}

/// What a function in the place of a block would take and give back, in the
/// order they come; names are numbers of [`crate::Record::text`].
#[derive(Default)]
pub struct Seam {
    pub inputs: Vec<u32>,
    pub outputs: Vec<u32>,
    /// Every local name it gives a value to, read after it or not.
    pub bound: Vec<u32>,
    pub returns: u32,
    pub jumps: u32,
}

/// How two places differ, in numbers: it depends on nothing but them.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Apart {
    signature: bool,
    one_to_one: bool,
    /// Names of its own, names from outside, constants, others; and uses of those from outside.
    swaps: [u32; 4],
    uses: u32,
    only: (u32, u32),
    changed: u32,
    /// Statements that are not the same, without those where only a value is, then with them.
    pub differ: (u32, u32),
}

impl Apart {
    /// Of the first place of a family and the one most like it.
    pub fn of(index: &Index, level: Level, members: &[Member]) -> Self {
        let side = |m: &Member| Side::new(&index.files[m.file as usize].record, m.unit, level.stretch().then_some(m.steps));
        let d = diff::diff(&side(&members[0]), &side(&members[1]));
        let count = |what: Option<What>| d.swaps.iter().filter(|s| s.what == what).count() as u32;
        Self {
            signature: d.signature,
            one_to_one: d.one_to_one(),
            swaps: [Some(What::Local), Some(What::Name), Some(What::Literal), None].map(count),
            uses: d.swaps.iter().filter(|s| s.what == Some(What::Name)).map(|s| s.times).sum(),
            only: (d.only_a.len() as u32, d.only_b.len() as u32),
            changed: d.changed.len() as u32,
            differ: (d.lone() as u32, d.counted() as u32),
        }
    }
}

impl<'a> Worth<'a> {
    pub fn new(index: &'a Index) -> Self {
        let mut names: HashMap<u32, u32> = HashMap::new();
        let mut units: HashMap<&str, (u32, HashSet<&str>)> = HashMap::new();
        for r in index.files.iter().map(|f| &f.record) {
            let own: HashSet<u32> = r.words.iter().filter(|w| w.what == What::Name).map(|w| w.named).collect();
            own.into_iter().for_each(|n| *names.entry(n).or_default() += 1);
            for u in r.units.iter().filter(|u| !u.is(trait_::MODULE | trait_::LAMBDA)) {
                let of = units.entry(r.text(u.name)).or_default();
                of.0 += 1;
                of.1.insert(r.text(u.holder));
            }
        }
        let w = index.world();
        let classes = renamed(&w);
        let mut counts = vec![(0u32, 0u32); index.files.len()];
        for (u, class) in classes.of.iter().enumerate() {
            let (file, unit) = w.at[u];
            if *class == u32::MAX || unit == 0 || w.unit(u as u32).statements < 2 {
                continue;
            }
            let elsewhere = classes.members[*class as usize].iter().any(|v| w.at[*v as usize].0 != file);
            let c = &mut counts[file as usize];
            *c = (c.0 + 1, c.1 + u32::from(elsewhere));
        }
        let shared = counts.iter().map(|(all, shared)| shared.saturating_sub(1) as f32 / (*all + 2) as f32).collect();
        Self { index, names, units, shared }
    }

    /// The class a place is in, or is.
    fn holder(&self, level: Level, m: &Member) -> &'a str {
        let r = &self.index.files[m.file as usize].record;
        let unit = match level {
            Level::Class => r.units.iter().find(|u| u.steps.0 == m.steps.0 && !u.is(trait_::MODULE)),
            _ => r.units.get(m.unit as usize),
        };
        unit.map_or("", |u| r.text(u.holder))
    }

    /// How rare a name is, from 0 to 1 whatever the size of the project.
    fn weight(&self, name: u32) -> f32 {
        let (all, files) = (self.index.files.len() as f32, self.names.get(&name).copied().unwrap_or(1) as f32);
        (1.0 + all / files).ln() / (1.0 + all).ln()
    }

    fn read(&self, level: Level, m: &Member) -> Read<'a> {
        let record = &self.index.files[m.file as usize].record;
        let side = Side::new(record, m.unit, level.stretch().then_some(m.steps));
        let (from, to) = side.tokens;
        let (mut names, mut literals, mut calls) = (Vec::new(), Vec::new(), 0);
        for t in from..to {
            let word = side.word(t);
            calls += u32::from(word.flow & flow::CALLS != 0);
            match word.what {
                What::Name => names.push(word.named),
                What::Literal => literals.push(side.atom(t)),
                _ => {}
            }
        }
        names.sort_unstable();
        names.dedup();
        literals.sort_unstable();
        let mut heads = HashSet::new();
        let (mut statements, mut control, mut plain) = (0, 0, 0);
        let (mut depth, mut deepest, mut lowest) = (0i32, 0, 0);
        for s in side.list() {
            match s.tag {
                Tag::Open => depth += 1,
                Tag::Close => depth -= 1,
                _ => {}
            }
            (deepest, lowest) = (deepest.max(depth), lowest.min(depth));
            if s.tag.statement() {
                heads.insert(s.sym);
                statements += 1;
                control += u32::from(s.tag == Tag::Control);
                plain += u32::from(s.tag == Tag::Plain);
            }
        }
        let seam = seam_of(record, m.unit, &side);
        Read { side, names, literals, statements, control, plain, heads: heads.len(), calls, depth: deepest - lowest, cut: depth - 2 * lowest, seam }
    }

    /// The numbers of a family, told by its first place and the one most like it, which are `d` apart.
    pub fn measure(&self, level: Level, members: &[Member], d: &Apart) -> [f32; FEATURES] {
        let mut f = [0f32; FEATURES];
        let mut at = 0;
        let mut put = |x: f32| {
            f[at] = x;
            at += 1;
        };
        let yes = |b: bool| f32::from(u8::from(b));
        let both = |x: f32, y: f32| (x.min(y), x.max(y));
        let share = |x: f32, whole: f32| if whole > 0.0 { x / whole } else { 0.0 };
        let (m, n) = (&members[0], &members[1]);
        let (a, b) = (self.read(level, m), self.read(level, n));
        let (r, s) = (a.side.record, b.side.record);
        let (u, v) = (&r.units[m.unit as usize], &s.units[n.unit as usize]);
        let others = (members.len() - 1) as f32;

        put(level as u8 as f32);
        put(n.alike);
        put(members[1..].iter().map(|m| m.alike).sum::<f32>() / others);

        // What differs.
        put(yes(d.signature && !level.stretch()));
        put(yes(d.one_to_one));
        let kinds = d.swaps.map(|n| n as f32);
        kinds.iter().for_each(|k| put(*k));
        put(d.uses as f32);
        let (small, large) = both(a.statements as f32, b.statements as f32);
        let (least, most) = both(d.only.0 as f32, d.only.1 as f32);
        put(share(least, small));
        put(share(most, large));
        put(share(d.changed as f32, small));
        let aligned = 1.0 - share(most + d.changed as f32, large).min(1.0);
        put(aligned);

        // How much code, and of what sort.
        put(small);
        put(large);
        let length = |x: &Read| (x.side.tokens.1 - x.side.tokens.0) as f32;
        let (tokens, longest) = both(length(&a), length(&b));
        put(tokens);
        put(share(tokens, longest));
        let lines = |m: &Member| (m.lines.1 - m.lines.0) as f32 + 1.0;
        let least = lines(m).min(lines(n));
        put(least);
        put(tokens / least);
        put(a.control.min(b.control) as f32);
        put(share(a.control as f32, a.statements as f32));
        put(share(a.heads as f32, a.statements as f32));
        put(share(a.plain as f32, a.statements as f32));
        put(a.calls.min(b.calls) as f32);
        put(share(a.calls as f32, a.statements as f32));
        put(share(a.literals.len() as f32, length(&a)));
        put(share(common(&a.literals, &b.literals).count() as f32, a.literals.len().max(b.literals.len()) as f32));

        // The outside names they share, the rare ones first.
        let weights: Vec<f32> = common(&a.names, &b.names).map(|n| self.weight(*n)).collect();
        let shared: f32 = weights.iter().sum();
        let whole: f32 = a.names.iter().chain(&b.names).map(|n| self.weight(*n)).sum();
        put(shared);
        put(share(shared, weights.len() as f32));
        put(weights.iter().copied().fold(0.0, f32::max));
        put(share(whole - 2.0 * shared, whole));

        // What a function in their place would take and give back.
        let most = |of: fn(&Seam) -> f32| of(&a.seam).max(of(&b.seam));
        let (inputs, outputs) = (most(|s| s.inputs.len() as f32), most(|s| s.outputs.len() as f32));
        put(inputs);
        put(outputs);
        put(most(|s| s.returns as f32));
        put(most(|s| s.jumps as f32));
        let parameters = inputs + kinds[1] + kinds[2] + kinds[3];
        put(parameters);
        let kept = aligned * tokens;
        put(others * kept - (others + 1.0) * (3.0 + parameters + outputs) - 3.0);
        put(others * aligned * small);
        put(members.len() as f32);
        put(members.iter().map(|m| m.copies).sum::<u32>() as f32);

        // Where they are.
        let (p, q) = (&self.index.files[m.file as usize].path, &self.index.files[n.file as usize].path);
        let (g, h) = (self.holder(level, m), self.holder(level, n));
        let folder = |p: &str| p.rsplit_once('/').map_or(String::new(), |(d, _)| d.to_owned());
        put(yes(m.file == n.file));
        put(yes(m.file == n.file && !g.is_empty() && g == h));
        put(yes(!g.is_empty() && !h.is_empty() && g != h));
        put(yes(folder(p) == folder(q)));
        let (x, y): (Vec<&str>, Vec<&str>) = (p.split('/').collect(), q.split('/').collect());
        let same = x.iter().zip(&y).take_while(|(x, y)| x == y).count();
        put(share(same as f32, x.len().max(y.len()) as f32));
        let stem = |p: &[&str]| p.last().map_or("", |f| f.split('.').next().unwrap_or(f)).to_lowercase();
        put(yes(m.file != n.file && stem(&x) == stem(&y)));

        // What the functions around them are.
        put(yes(r.text(u.name) == s.text(v.name) && !r.text(u.name).is_empty()));
        let known = self.units.get(r.text(u.name));
        put(known.map_or(0.0, |k| (k.0 as f32).ln()));
        put(known.map_or(0.0, |k| (k.1.len() as f32).ln()));
        for what in [trait_::CONSTRUCTOR, trait_::TRIVIAL, trait_::ASSIGNS, trait_::TABLE] {
            put(yes(u.is(what) || v.is(what)));
        }
        let traits = [(p, u), (q, v)].map(|(p, u)| path_traits(p) | u.traits);
        let tests = traits.map(|t| t & trait_::TEST != 0);
        put(yes(tests[0] && tests[1]));
        put(yes(tests[0] != tests[1]));
        for what in [trait_::MODULE, trait_::LAMBDA] {
            put(yes(u.is(what) || v.is(what)));
        }
        put(yes(traits.iter().any(|t| t & trait_::GENERATED != 0)));
        let (least, most) = both(share(length(&a), u.len() as f32), share(length(&b), v.len() as f32));
        put(least);
        put(most);
        let (least, most) = both(self.shared[m.file as usize], self.shared[n.file as usize]);
        put(least);
        put(most);
        let apart = if m.file == n.file { m.lines.0.abs_diff(n.lines.0) as f32 } else { -1.0 };
        put(apart);
        put(a.depth.min(b.depth) as f32);
        put(u.statements.min(v.statements) as f32);
        put(a.cut.max(b.cut) as f32);

        let distinct = |of: &dyn Fn(&Member) -> String| members.iter().map(of).collect::<HashSet<_>>().len() as f32;
        let file = |m: &Member| &self.index.files[m.file as usize];
        put(distinct(&|m| file(m).path.clone()));
        put(distinct(&|m| folder(&file(m).path)));
        put(distinct(&|m| self.holder(level, m).to_owned()));
        put(distinct(&|m| if level == Level::Class { self.holder(level, m) } else { self.index.name(m) }.to_owned()));
        put(members[1..].iter().map(|m| m.alike).fold(1.0, f32::min));
        put(yes(distinct(&|m| file(m).path.split('/').next().unwrap_or("").to_owned()) == 1.0));
        put((self.index.files.len() as f32).ln());
        debug_assert_eq!(at, FEATURES);
        f
    }
}

/// What two sorted lists share.
fn common<'a, T: Ord>(a: &'a [T], b: &'a [T]) -> impl Iterator<Item = &'a T> {
    let mut j = 0;
    a.iter().filter(move |x| {
        while b.get(j).is_some_and(|y| y < x) {
            j += 1;
        }
        let same = b.get(j) == Some(x);
        j += usize::from(same);
        same
    })
}

/// The seam of these steps of a function.
pub fn seam(record: &crate::Record, unit: u32, steps: (u32, u32)) -> Seam {
    seam_of(record, unit, &Side::new(record, unit, Some(steps)))
}

fn seam_of(record: &crate::Record, unit: u32, side: &Side) -> Seam {
    let u = &record.units[unit as usize];
    let mut out = Seam::default();
    if side.tokens == u.tokens || u.is(trait_::MODULE) {
        return out;
    }
    let atoms = record.atoms_of(u.tokens, u.atom);
    let all = |from: u32, to: u32| {
        (from..to).map(|t| (record.words[record.tokens[t as usize] as usize], atoms[(t - u.tokens.0) as usize]))
    };
    let local = |from, to| all(from, to).filter(|(w, _)| w.what == What::Local);
    let before: HashSet<u32> = local(u.tokens.0, side.tokens.0).filter(|(w, _)| w.flow & flow::BINDS != 0).map(|w| w.1).collect();
    let mut loops = false;
    for (w, text) in all(side.tokens.0, side.tokens.1) {
        loops |= w.flow & flow::LOOP != 0;
        out.returns += u32::from(w.flow & flow::RETURNS != 0);
        out.jumps += u32::from(w.flow & flow::JUMPS != 0 && !loops);
        if w.what != What::Local {
            continue;
        }
        if w.flow & flow::READS != 0 && !out.bound.contains(&text) && before.contains(&text) && !out.inputs.contains(&text) {
            out.inputs.push(text);
        }
        if w.flow & flow::BINDS != 0 && !out.bound.contains(&text) {
            out.bound.push(text);
        }
    }
    for (w, text) in local(side.tokens.1, u.tokens.1) {
        if w.flow & flow::READS != 0 && out.bound.contains(&text) && !out.outputs.contains(&text) {
            out.outputs.push(text);
        }
    }
    out
}
