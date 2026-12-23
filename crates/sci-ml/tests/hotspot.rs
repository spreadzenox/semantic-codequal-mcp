//! Graph hotspot head: parity with the Python reference (`hotspot_v2.reference`).

use sci_ml::hotspot::{self, HotspotGraph, HotspotModel};
use serde_json::Value;

/// The fixture weights: see the note of `fixtures/ml/hotspot_v1/cases.json`.
struct Lcg(u64);

impl Lcg {
    fn unit(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 40) as f64 / (1u64 << 24) as f64
    }
}

fn fixture_model(rng: &mut Lcg) -> Vec<u8> {
    let mut bytes = hotspot::HOTSPOT_MAGIC.to_vec();
    bytes.extend(2u32.to_le_bytes());
    bytes.extend(1f32.to_le_bytes());
    for _ in 0..2 {
        for (key, n) in hotspot::tensors() {
            let scale = if key.contains("layers") { 0.02 } else { 0.25 };
            for _ in 0..n {
                bytes.extend((((rng.unit() * 2. - 1.) * scale) as f32).to_le_bytes());
            }
        }
    }
    bytes
}

fn floats(value: &Value) -> Vec<f32> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap() as f32)
        .collect()
}

#[test]
fn matches_the_python_reference_on_every_case() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/ml/hotspot_v1/cases.json"
    );
    let doc: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let mut rng = Lcg(7);
    let model = HotspotModel::parse(&fixture_model(&mut rng)).unwrap();
    assert_eq!(model.folds(), 2);
    for case in doc["cases"].as_array().unwrap() {
        let nodes: Vec<&str> = case["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        let edges: Vec<(usize, usize, &str)> = case["edges"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                (
                    e[0].as_u64().unwrap() as usize,
                    e[1].as_u64().unwrap() as usize,
                    e[2].as_str().unwrap(),
                )
            })
            .collect();
        let context: [f32; hotspot::CONTEXT] = floats(&case["context"]).try_into().unwrap();
        let out = model
            .run(&HotspotGraph::new(&nodes, &edges), &context)
            .unwrap();
        let close = |got: &[f32], want: &[f32]| {
            assert_eq!(got.len(), want.len());
            for (g, w) in got.iter().zip(want) {
                assert!((g - w).abs() <= 1e-4 * (1. + w.abs()), "{g} != {w}");
            }
        };
        close(&out.node_scores, &floats(&case["node_scores"]));
        close(&out.logits, &floats(&case["logits"]));
        assert!((out.probabilities.iter().sum::<f32>() - 1.).abs() < 1e-5);
        assert_eq!(
            out.ranking()[0],
            (0..out.probabilities.len())
                .max_by(|&a, &b| out.probabilities[a].total_cmp(&out.probabilities[b]))
                .unwrap()
        );
    }
}

#[test]
fn relations_follow_the_opcode_before_the_dependence_kind() {
    assert_eq!(hotspot::relation("py.load_local", "control"), 0);
    assert_eq!(hotspot::relation("py.iter.next", "data"), 0);
    assert_eq!(hotspot::relation("py.call", "memory"), 1);
    assert_eq!(hotspot::relation("py.literal.list", "data"), 2);
    // `py.literal` is a leaf opcode: its last-but-one segment is not `literal`.
    assert_eq!(hotspot::relation("py.literal", "data"), 4);
    assert_eq!(hotspot::relation("py.bind_local", "memory"), 3);
    assert_eq!(hotspot::relation("py.bind_local", "exception"), 4);
}

#[test]
fn nodes_past_the_cap_and_their_edges_are_dropped() {
    let opcodes = vec!["py.call"; hotspot::MAX_NODES + 5];
    let edges = [(0, 1, "data"), (0, hotspot::MAX_NODES, "data")];
    let graph = HotspotGraph::new(&opcodes, &edges);
    assert_eq!(graph.len(), hotspot::MAX_NODES);
    assert_eq!(
        graph,
        HotspotGraph::new(&opcodes[..hotspot::MAX_NODES], &edges[..1])
    );
}

#[test]
fn malformed_files_are_refused() {
    let mut rng = Lcg(7);
    let good = fixture_model(&mut rng);
    assert!(HotspotModel::parse(&good[..good.len() - 4]).is_err());
    let mut magic = good.clone();
    magic[0] = b'X';
    assert!(HotspotModel::parse(&magic).is_err());
    let mut nan = good;
    nan[16..20].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(HotspotModel::parse(&nan).is_err());
    let mut rng = Lcg(7);
    let mut cold = fixture_model(&mut rng);
    cold[12..16].copy_from_slice(&0f32.to_le_bytes());
    let nan = cold;
    assert!(HotspotModel::parse(&nan).is_err());
    let empty = HotspotGraph::new(&[], &[]);
    let mut rng = Lcg(7);
    let model = HotspotModel::parse(&fixture_model(&mut rng)).unwrap();
    assert!(model.run(&empty, &[0.; hotspot::CONTEXT]).is_none());
}
