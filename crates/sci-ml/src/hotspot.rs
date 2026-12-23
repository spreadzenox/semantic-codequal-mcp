//! Graph hotspot head: the P2 network over the instructions of one function.
//!
//! `site.onnx` ranks the cost sites of a function one by one. This head reads the whole
//! program dependence graph instead: every instruction is a node, three rounds of typed
//! message passing (both directions) let a node see the loops, calls and allocations
//! around it, and one linear layer scores each node. The best node is the hotspot.
//!
//! The weights are the fold models of `prod_adapters._p2`; their outputs are averaged,
//! as the tune and audit scores were. `hotspot.bin` layout, little-endian:
//!
//! | bytes | content |
//! |---|---|
//! | 8 | magic `SCIHOT1\n` |
//! | 4 | number of fold models (u32) |
//! | 4 | temperature of the node softmax (f32, fitted on `calib_temp`) |
//! | 4 × [`fold_len`] per fold | FP32 tensors in [`tensors`] order, row-major `[out][in]` |

use crate::error::ModelError;
use std::collections::BTreeMap;

pub const HOTSPOT_FILE: &str = "hotspot.bin";
pub const HOTSPOT_MAGIC: &[u8; 8] = b"SCIHOT1\n";
/// Nodes kept per function, in instruction order (the training cap).
pub const MAX_NODES: usize = 128;
pub const MAX_FOLDS: usize = 8;
/// Exact opcode segments of the node features (`prod_adapters.OPCODES`).
pub const OPCODES: [&str; 12] = [
    "call",
    "iter",
    "literal",
    "bind",
    "load",
    "phi",
    "branch",
    "operator",
    "comprehension",
    "return",
    "subscript",
    "mem",
];
/// Edge groups of the perf graph (`models_v2.graph_encoder(perf=True)`).
pub const RELATIONS: [&str; 5] = ["loop", "call", "allocation", "alias", "effect"];
pub const HIDDEN: usize = 128;
pub const LAYERS: usize = 3;
/// Normalized cost context and its validity mask.
pub const CONTEXT: usize = 16;
/// Two complexity classes of seven labels, then the action logit.
pub const OUTPUTS: usize = 15;
const HEAD_IN: usize = 2 * HIDDEN + CONTEXT;
const HEADER: usize = 16;

/// `(state_dict key, length)` of one fold, in file order.
pub fn tensors() -> Vec<(String, usize)> {
    let mut out = vec![
        ("gnn.project.weight".to_owned(), HIDDEN * OPCODES.len()),
        ("gnn.project.bias".to_owned(), HIDDEN),
    ];
    for layer in 0..LAYERS {
        for relation in RELATIONS {
            out.push((
                format!("gnn.layers.{layer}.{relation}.weight"),
                HIDDEN * HIDDEN,
            ));
        }
    }
    out.extend([
        ("node.weight".to_owned(), HIDDEN),
        ("node.bias".to_owned(), 1),
        ("head.0.weight".to_owned(), HIDDEN * HEAD_IN),
        ("head.0.bias".to_owned(), HIDDEN),
        ("head.2.weight".to_owned(), OUTPUTS * HIDDEN),
        ("head.2.bias".to_owned(), OUTPUTS),
    ]);
    out
}

/// FP32 values of one fold.
pub fn fold_len() -> usize {
    tensors().iter().map(|(_, n)| n).sum()
}

#[derive(Clone)]
struct Fold {
    project_w: Vec<f32>,
    project_b: Vec<f32>,
    /// `[layer][relation]`, each `HIDDEN x HIDDEN`.
    relations: Vec<Vec<f32>>,
    node_w: Vec<f32>,
    node_b: f32,
    head1_w: Vec<f32>,
    head1_b: Vec<f32>,
    head2_w: Vec<f32>,
    head2_b: Vec<f32>,
}

/// The served fold ensemble.
#[derive(Clone)]
pub struct HotspotModel {
    folds: Vec<Fold>,
    temperature: f32,
}

impl std::fmt::Debug for HotspotModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HotspotModel")
            .field("folds", &self.folds.len())
            .finish()
    }
}

/// One function as the network reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct HotspotGraph {
    features: Vec<[f32; 12]>,
    /// `(source, destination)` per relation, duplicates kept.
    edges: [Vec<(u16, u16)>; 5],
}

/// Averaged outputs of the fold models.
#[derive(Clone, Debug, PartialEq)]
pub struct HotspotOutput {
    /// One score per kept node, in instruction order.
    pub node_scores: Vec<f32>,
    /// Calibrated softmax of the scores: the probability that each node is the hotspot.
    pub probabilities: Vec<f32>,
    /// CPU classes (7), peak classes (7), action.
    pub logits: [f32; OUTPUTS],
}

impl HotspotOutput {
    /// Nodes by decreasing score; ties keep instruction order.
    pub fn ranking(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.node_scores.len()).collect();
        order.sort_by(|&a, &b| self.node_scores[b].total_cmp(&self.node_scores[a]));
        order
    }
}

/// Exact opcode tokens: `py.load_global` holds `py`, `load` and `global`.
fn opcode_features(opcode: &str) -> [f32; 12] {
    let mut out = [0.; 12];
    for token in opcode.split(['.', '_']) {
        if let Some(index) = OPCODES.iter().position(|known| *known == token) {
            out[index] = 1.;
        }
    }
    out
}

/// Edge group of a dependence into an instruction of opcode `opcode`
/// (`rust_bridge.relation`): the opcode segment wins over the dependence kind.
pub fn relation(opcode: &str, dependence: &str) -> usize {
    let parts: Vec<&str> = opcode.split('.').collect();
    let has = |names: &[&str]| parts.iter().any(|part| names.contains(part));
    if dependence == "control" || has(&["iter", "aiter", "async_iter"]) {
        0
    } else if has(&["call", "call_opaque"]) {
        1
    } else if has(&["comprehension", "generator_expression"])
        || (parts.len() >= 2 && parts[parts.len() - 2] == "literal")
    {
        2
    } else if dependence == "memory" {
        3
    } else {
        4
    }
}

impl HotspotGraph {
    /// `opcodes` in instruction order; `edges` as `(from, to, dependence)` over those
    /// indices. Nodes past [`MAX_NODES`] and the edges touching them are dropped.
    pub fn new(opcodes: &[&str], edges: &[(usize, usize, &str)]) -> Self {
        let n = opcodes.len().min(MAX_NODES);
        let mut groups: [Vec<(u16, u16)>; 5] = Default::default();
        for &(from, to, dependence) in edges {
            if from < n && to < n {
                groups[relation(opcodes[to], dependence)].push((from as u16, to as u16));
            }
        }
        Self {
            features: opcodes[..n].iter().map(|op| opcode_features(op)).collect(),
            edges: groups,
        }
    }

    pub fn len(&self) -> usize {
        self.features.len()
    }

    pub fn is_empty(&self) -> bool {
        self.features.is_empty()
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut lanes = [0f32; 8];
    let (chunks_a, chunks_b) = (a.chunks_exact(8), b.chunks_exact(8));
    let tail: f32 = chunks_a
        .remainder()
        .iter()
        .zip(chunks_b.remainder())
        .map(|(x, y)| x * y)
        .sum();
    for (x, y) in chunks_a.zip(chunks_b) {
        for k in 0..8 {
            lanes[k] += x[k] * y[k];
        }
    }
    lanes.iter().sum::<f32>() + tail
}

/// `weight` is `[rows][x.len()]`, row-major.
fn matvec(weight: &[f32], x: &[f32], out: &mut [f32]) {
    for (row, y) in weight.chunks_exact(x.len()).zip(out.iter_mut()) {
        *y = dot(row, x);
    }
}

impl Fold {
    fn run(&self, graph: &HotspotGraph, context: &[f32; CONTEXT]) -> (Vec<f32>, [f32; OUTPUTS]) {
        let n = graph.len();
        let mut x = vec![0f32; n * HIDDEN];
        for (node, features) in graph.features.iter().enumerate() {
            let row = &mut x[node * HIDDEN..(node + 1) * HIDDEN];
            matvec(&self.project_w, features, row);
            for (value, bias) in row.iter_mut().zip(&self.project_b) {
                *value += bias;
            }
        }
        let mut agg = vec![0f32; n * HIDDEN];
        let mut message = [0f32; HIDDEN];
        for layer in 0..LAYERS {
            for reverse in [false, true] {
                agg.fill(0.);
                for (r, edges) in graph.edges.iter().enumerate() {
                    if edges.is_empty() {
                        continue;
                    }
                    let weight = &self.relations[layer * RELATIONS.len() + r];
                    let mut by_source: BTreeMap<u16, Vec<u16>> = BTreeMap::new();
                    for &(from, to) in edges {
                        let (source, target) = if reverse { (to, from) } else { (from, to) };
                        by_source.entry(source).or_default().push(target);
                    }
                    for (source, targets) in by_source {
                        let s = usize::from(source) * HIDDEN;
                        matvec(weight, &x[s..s + HIDDEN], &mut message);
                        for target in targets {
                            let t = usize::from(target) * HIDDEN;
                            for (sum, value) in agg[t..t + HIDDEN].iter_mut().zip(&message) {
                                *sum += value;
                            }
                        }
                    }
                }
                for (value, sum) in x.iter_mut().zip(&agg) {
                    *value = (*value + sum).max(0.);
                }
            }
        }
        let mut scores = Vec::with_capacity(n);
        let mut pooled = [0f32; HEAD_IN];
        pooled[HIDDEN..2 * HIDDEN].fill(f32::NEG_INFINITY);
        for node in 0..n {
            let h = &x[node * HIDDEN..(node + 1) * HIDDEN];
            scores.push(dot(&self.node_w, h) + self.node_b);
            for k in 0..HIDDEN {
                pooled[k] += h[k];
                pooled[HIDDEN + k] = pooled[HIDDEN + k].max(h[k]);
            }
        }
        for value in &mut pooled[..HIDDEN] {
            *value /= n as f32;
        }
        pooled[2 * HIDDEN..].copy_from_slice(context);
        let mut hidden = [0f32; HIDDEN];
        matvec(&self.head1_w, &pooled, &mut hidden);
        for (value, bias) in hidden.iter_mut().zip(&self.head1_b) {
            *value = (*value + bias).max(0.);
        }
        let mut logits = [0f32; OUTPUTS];
        matvec(&self.head2_w, &hidden, &mut logits);
        for (value, bias) in logits.iter_mut().zip(&self.head2_b) {
            *value += bias;
        }
        (scores, logits)
    }
}

impl HotspotModel {
    pub fn parse(bytes: &[u8]) -> Result<Self, ModelError> {
        let invalid = |reason: &str| ModelError::OnnxInvalid(format!("{HOTSPOT_FILE}: {reason}"));
        if bytes.len() < HEADER || &bytes[..8] != HOTSPOT_MAGIC {
            return Err(invalid("bad magic"));
        }
        let folds = u32::from_le_bytes(bytes[8..12].try_into().expect("four bytes")) as usize;
        let temperature = f32::from_le_bytes(bytes[12..16].try_into().expect("four bytes"));
        let len = fold_len();
        if !(1..=MAX_FOLDS).contains(&folds) || bytes.len() != HEADER + folds * len * 4 {
            return Err(invalid("fold count does not match the file size"));
        }
        if !(temperature.is_finite() && (0.01..=100.).contains(&temperature)) {
            return Err(invalid("temperature outside [0.01, 100]"));
        }
        let values: Vec<f32> = bytes[HEADER..]
            .chunks_exact(4)
            .map(|raw| f32::from_le_bytes(raw.try_into().expect("four bytes")))
            .collect();
        if values.iter().any(|value| !value.is_finite()) {
            return Err(invalid("non-finite weight"));
        }
        let mut out = Vec::with_capacity(folds);
        for fold in values.chunks_exact(len) {
            let mut offset = 0;
            let mut take = |n: usize| {
                offset += n;
                fold[offset - n..offset].to_vec()
            };
            let project_w = take(HIDDEN * OPCODES.len());
            let project_b = take(HIDDEN);
            let relations = (0..LAYERS * RELATIONS.len())
                .map(|_| take(HIDDEN * HIDDEN))
                .collect();
            let node_w = take(HIDDEN);
            let node_b = take(1)[0];
            out.push(Fold {
                project_w,
                project_b,
                relations,
                node_w,
                node_b,
                head1_w: take(HIDDEN * HEAD_IN),
                head1_b: take(HIDDEN),
                head2_w: take(OUTPUTS * HIDDEN),
                head2_b: take(OUTPUTS),
            });
        }
        Ok(Self {
            folds: out,
            temperature,
        })
    }

    pub fn temperature(&self) -> f32 {
        self.temperature
    }

    pub fn folds(&self) -> usize {
        self.folds.len()
    }

    /// Mean of the fold outputs. `None` for a function without instructions.
    pub fn run(&self, graph: &HotspotGraph, context: &[f32; CONTEXT]) -> Option<HotspotOutput> {
        if graph.is_empty() {
            return None;
        }
        let mut node_scores = vec![0f32; graph.len()];
        let mut logits = [0f32; OUTPUTS];
        for fold in &self.folds {
            let (scores, z) = fold.run(graph, context);
            for (sum, value) in node_scores.iter_mut().zip(scores) {
                *sum += value;
            }
            for (sum, value) in logits.iter_mut().zip(z) {
                *sum += value;
            }
        }
        let k = self.folds.len() as f32;
        node_scores.iter_mut().for_each(|value| *value /= k);
        logits.iter_mut().for_each(|value| *value /= k);
        let peak = node_scores
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max);
        let mut probabilities: Vec<f32> = node_scores
            .iter()
            .map(|score| ((score - peak) / self.temperature).exp())
            .collect();
        let total: f32 = probabilities.iter().sum();
        probabilities.iter_mut().for_each(|value| *value /= total);
        Some(HotspotOutput {
            node_scores,
            probabilities,
            logits,
        })
    }
}
