//! The learned parts: boosted trees on the numbers of [`crate::pair`] and of
//! [`crate::helpers`], trained by `bench/v4/train_pair.py`,
//! `train_helper.py`, `train_rewrite.py` and `train_chance.py`, the same for every language.
//!
//! File: number of features, then for each tree its number of nodes and, per
//! node, feature `u8`, threshold `f32`, left `i16`, right `i16`; then its
//! leaves, `f32`. A child below zero is leaf `-1 - child`. Little endian.
use std::sync::OnceLock;

struct Node {
    feature: usize,
    threshold: f32,
    next: [i16; 2],
}

struct Trees(Vec<(Vec<Node>, Vec<f32>)>);

/// A model built in, read at its first use.
pub struct Model {
    bytes: &'static [u8],
    trees: OnceLock<Trees>,
}

/// How often two functions with these numbers are worth merging.
pub static PAIR: Model = Model::new(include_bytes!("pair.model"));
/// How often a new function with these numbers should call the other, or share
/// one body with it: what is told. Learnt on functions real commits added, where
/// `PAIR` knows pairs drawn evenly. See `train_chance.py`. This one, `REUSE` and `KNOWN` count
/// the function asked about as not written yet, and learnt from the votes of DeepSeek V4.1 Flash
/// alone: see `unwritten.py`.
pub static CHANCE: Model = Model::new(include_bytes!("chance.model"));
/// The same question once functions written in other words were looked for: the
/// numbers of the pair, the chance of `REWRITE`, then what the search says of
/// it. Learnt on the same functions, and on rewrites counted as one question in
/// ten: about as often, an agent wrote again what the project had.
pub static REUSE: Model = Model::new(include_bytes!("reuse.model"));
/// The same question and numbers as `REUSE`, learnt on pairs of real commits alone: what the
/// reader of both functions is given, and what its answer is weighed with. See `reader.py known`.
pub static KNOWN: Model = Model::new(include_bytes!("known.model"));

/// Log odds.
fn odds(chance: f32) -> f32 {
    let chance = chance.clamp(1e-4, 1.0 - 1e-4);
    (chance / (1.0 - chance)).ln()
}

/// `REUSE`, which also learnt from rewrites, says this much more than `KNOWN`, in log odds: the
/// job is the same in other words. The reader learnt from commits, where that is rare, and would
/// silence it: `REUSE` is believed. One pair of commits in 200, seven rewrites in ten.
const REWRITTEN: f32 = 1.5;

/// Whether the numbers of a pair are those of a job written again in other words.
pub fn rewritten(numbers: &[f32], known: f32) -> bool {
    odds(REUSE.chance(numbers)) - odds(known) > REWRITTEN
}

/// What is told once both functions were read: the average of the two log odds, then set on
/// commits and rewrites, in the shares of `REUSE`, so that 60 in 100 come true when 60 is said,
/// every repository weighing the same. See `bench/v4/both/settle.py`. Set before `KNOWN` was
/// learnt again by `unwritten.py`, and not since.
pub fn announced(both: f32, known: f32) -> f32 {
    const SET: (f32, f32) = (-0.43, 0.763);
    1.0 / (1.0 + (-(SET.0 + SET.1 * (both + odds(known)) / 2.0)).exp())
}

/// How often a family of copies, functions or blocks, is worth merging: the
/// numbers of [`sci_dup::worth`], trained by `train_worth.py`.
pub static WORTH: Model = Model::new(include_bytes!("worth.model"));
/// The other half of [`settled`]: small trees on every number of a family.
static SETTLE: Model = Model::new(include_bytes!("settle.model"));
/// Numbers `WORTH` learnt, the first ones of a family.
const BEFORE: usize = 67;

/// How often a family is worth merging, of any kind: one place would do for a maintainer who knows
/// the project. `numbers`: those of [`crate::copies::Candidate`], then its score. `same_job`: found
/// by what it does, not by its text; `block`: a part of a function; `wide`: a class or a file.
///
/// The mean of a line, which starts from what `WORTH` says, and of trees: apart, neither did as well
/// on repositories held out. Learnt on 1,360 families of 99 repositories, half of them read twice, by
/// `bench/v5/train_settle.py`.
pub fn settled(numbers: &[f32], same_job: bool, block: bool, wide: bool) -> f32 {
    const LINE: [f32; 21] = [0.4403347074985504, 0.7787565588951111, -0.07316932827234268, -0.8126460909843445, 0.29665377736091614, -0.6121783256530762, 0.16451510787010193, 0.29422226548194885, -0.34031251072883606, 0.5508537888526917, 0.05340638384222984, -2.270505905151367, -3.1057770252227783, -0.5299468040466309, -0.2384573072195053, -0.9802403450012207, -0.023514581844210625, 0.06331294775009155, 0.8888288736343384, 0.12386982887983322, 0.13410843908786774];
    let of = |name: &str| numbers[sci_dup::worth::NAMES.iter().position(|n| *n == name).expect("a number of a family")];
    let more = |n: usize| numbers[sci_dup::worth::NAMES.len() + n];
    let (log, yes) = (|x: f32| x.max(0.0).ln_1p(), |b: bool| f32::from(u8::from(b)));
    let before = WORTH.chance(&numbers[..BEFORE]).clamp(0.01, 0.99);
    let before = (before / (1.0 - before)).ln();
    let (meaning, ahead, twins, score) = (more(1), more(4), more(6), more(7));
    let line = [
        1.0, before, before * yes(same_job), yes(same_job), yes(block), yes(wide), score * yes(same_job), meaning.max(0.0),
        log(of("statements_least")), log(of("saved_statements")), log(of("tokens_least")), of("test_both"), twins, of("same_file"),
        of("same_name"), log(of("members")), of("alike"), ahead.max(-1.0), of("control_share"), of("calls_share"), of("trivial"),
    ];
    let line: f32 = line.iter().zip(LINE).map(|(x, w)| x * w).sum();
    (1.0 / (1.0 + (-line).exp()) + SETTLE.chance(numbers)) / 2.0
}

/// How often a function with these numbers does the job of a draft written
/// without knowing it: those of the pair, those of the helper, then its place
/// among the candidates. See `train_rewrite.py`.
pub static REWRITE: Model = Model::new(include_bytes!("rewrite.model"));
/// Puts the functions that may help in order.
pub static HELPER_ORDER: Model = Model::new(include_bytes!("helper.order"));
/// How often a function with these numbers does a part of the work.
pub static HELPER: Model = Model::new(include_bytes!("helper.speak"));

/// Puts in order the small functions that may do some of the lines written: the numbers of [`crate::lines`]. Both
/// learnt from commits that put a call in the place of the lines: `bench/v5/helpers/`.
pub static LINES_ORDER: Model = Model::new(include_bytes!("lines.order"));
/// How often the author put a call to it there. Learnt too from functions taken by chance, where nobody did.
pub static LINES: Model = Model::new(include_bytes!("lines.speak"));

fn read(mut bytes: &[u8], features: usize) -> Option<Trees> {
    fn take<const N: usize>(bytes: &mut &[u8]) -> Option<[u8; N]> {
        let (head, rest) = bytes.split_first_chunk::<N>()?;
        *bytes = rest;
        Some(*head)
    }
    let b = &mut bytes;
    if usize::from(u16::from_le_bytes(take(b)?)) != features {
        return None;
    }
    let mut out = Vec::new();
    while !b.is_empty() {
        let nodes = usize::from(u16::from_le_bytes(take(b)?));
        let mut tree = Vec::with_capacity(nodes);
        for i in 0..nodes {
            let node = Node {
                feature: usize::from(take::<1>(b)?[0]),
                threshold: f32::from_le_bytes(take(b)?),
                next: [i16::from_le_bytes(take(b)?), i16::from_le_bytes(take(b)?)],
            };
            // Children come later: walking a tree always ends.
            let ends = node
                .next
                .iter()
                .all(|n| *n < 0 || (*n as usize > i && (*n as usize) < nodes));
            if node.feature >= features || !ends {
                return None;
            }
            tree.push(node);
        }
        let leaves = (0..=nodes)
            .map(|_| take(b).map(f32::from_le_bytes))
            .collect::<Option<Vec<_>>>()?;
        out.push((tree, leaves));
    }
    Some(Trees(out))
}

impl Model {
    pub const fn new(bytes: &'static [u8]) -> Self {
        Self {
            bytes,
            trees: OnceLock::new(),
        }
    }

    /// The sum of the trees: only its order means something.
    pub fn score(&self, features: &[f32]) -> f32 {
        let read = || read(self.bytes, features.len()).expect("the model built in is well formed");
        let mut sum = 0f32;
        for (nodes, leaves) in &self.trees.get_or_init(read).0 {
            let mut at = if nodes.is_empty() { -1 } else { 0 };
            while at >= 0 {
                let node = &nodes[at as usize];
                at = node.next[usize::from(features[node.feature] > node.threshold)];
            }
            sum += leaves.get((-1 - at) as usize).copied().unwrap_or(0.0);
        }
        sum
    }

    /// From 0 to 1, for a model that was taught yes and no.
    pub fn chance(&self, features: &[f32]) -> f32 {
        1.0 / (1.0 + (-self.score(features)).exp())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_family_is_worth_is_what_was_learnt() {
        let rows: Vec<(String, Vec<f32>, f32)> = serde_json::from_str(include_str!("settle.test.json")).unwrap();
        assert!(rows.len() >= 20);
        for (kind, numbers, learnt) in rows {
            let wide = matches!(&*kind, "class" | "module");
            let chance = settled(&numbers, wide || matches!(&*kind, "job" | "block"), kind == "block", wide);
            assert!((chance - learnt).abs() < 1e-3, "{chance} for {learnt}, {kind}");
        }
    }

    #[test]
    fn the_chance_is_the_one_that_was_learnt() {
        for (model, rows) in [(&CHANCE, include_str!("chance.test.json")), (&REUSE, include_str!("reuse.test.json")), (&KNOWN, include_str!("known.test.json"))] {
            let rows: Vec<(Vec<f32>, f32)> = serde_json::from_str(rows).unwrap();
            assert!(rows.len() >= 10);
            for (numbers, learnt) in rows {
                let chance = model.chance(&numbers);
                assert!((chance - learnt).abs() < 1e-5, "{chance} for {learnt}");
            }
        }
    }
}
