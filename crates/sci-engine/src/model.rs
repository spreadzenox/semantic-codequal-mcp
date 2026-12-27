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
/// `PAIR` knows pairs drawn evenly. See `train_chance.py`.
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
/// every repository weighing the same. See `bench/v4/both/settle.py`.
pub fn announced(both: f32, known: f32) -> f32 {
    const SET: (f32, f32) = (-0.43, 0.763);
    1.0 / (1.0 + (-(SET.0 + SET.1 * (both + odds(known)) / 2.0)).exp())
}

/// How often a family of copies, functions or blocks, is worth merging: the
/// numbers of [`sci_dup::worth`], trained by `train_worth.py`.
pub static WORTH: Model = Model::new(include_bytes!("worth.model"));
/// How often a function with these numbers does the job of a draft written
/// without knowing it: those of the pair, those of the helper, then its place
/// among the candidates. See `train_rewrite.py`.
pub static REWRITE: Model = Model::new(include_bytes!("rewrite.model"));
/// Puts the functions that may help in order.
pub static HELPER_ORDER: Model = Model::new(include_bytes!("helper.order"));
/// How often a function with these numbers does a part of the work.
pub static HELPER: Model = Model::new(include_bytes!("helper.speak"));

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
