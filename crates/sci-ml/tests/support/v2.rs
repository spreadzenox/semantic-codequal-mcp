//! Synthetic ABI v2 bundles (docs/research/sota-v2-perf-cost-and-abi-v2.md §4).

use serde_json::{json, Value};
use std::path::Path;

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/ml/v2_valid")
            .join(name),
    )
    .unwrap()
}

pub fn flags_weights() -> Vec<f32> {
    let rows: Value = serde_json::from_slice(&fixture("reference_vectors.json")).unwrap();
    serde_json::from_value(rows["flags_weight"].clone()).unwrap()
}

pub fn cost_v2_model(from_pooled: bool) -> Vec<u8> {
    let mut bytes = fixture("cost.onnx");
    if !from_pooled {
        let weights: Vec<_> = flags_weights()
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        let start = bytes
            .windows(weights.len())
            .position(|w| w == weights)
            .unwrap();
        bytes[start..start + 256 * 4].fill(0);
    }
    bytes
}

fn block(names: Vec<String>) -> Value {
    let n = names.len();
    json!({"names": names, "mean": vec![0.0; n], "std": vec![1.0; n]})
}

pub fn features_v2() -> Value {
    use sci_ml::v2::*;
    json!({
        "abi": 2,
        "version": "F2/2",
        "train_sha256": "1".repeat(64),
        "extractor_sha256": "2".repeat(64),
        "dimensions": DIMENSIONS.iter().map(|(k, v)| (k.to_string(), json!(v))).collect::<serde_json::Map<_, _>>(),
        "pair": block(pair_names()),
        "span": block(span_names()),
        "site": block(site_names()),
        "context": block(context_names()),
        "modalities": MODALITIES,
        "class_order": CLASS_ORDER,
        "target_order": TARGET_ORDER,
        "flag_order": FLAG_ORDER,
    })
}

fn binary() -> Value {
    json!({"temperature": 1.0, "temperature_f": 1.0, "tau": 0.9, "max_f": 0.2,
           "q_r0_r3": [1.0, 0.8, 0.3, 0.1], "n_r0_r3": [400, 400, 400, 400]})
}

pub fn calibration_v2(features_sha256: &str, audit_passed: bool) -> Value {
    let beta = sci_ml::v2::clopper_pearson_upper(0, 250, 0.05);
    // [served hybrid, deterministic baseline] per gate metric.
    let versus = json!({
        "dup": {"strict_f1": [0.9, 0.3], "type34_f1": [0.9, 0.4],
                "span_f1": [0.9, 0.5], "recall10": [1.0, 0.6]},
        "cost": {"action_f1": [0.9, 0.0], "cpu_macro_f1": [1.0, 0.2],
                 "peak_macro_f1": [1.0, 0.2], "top1": [0.8, 0.05]}
    });
    json!({
        "abi": 2,
        "opset": 17,
        "normalizer_version": "N1/1",
        "blast_version": 2,
        "cost_catalog": "sci-cost-catalog/2.0.0",
        "encoder_sha256": "a".repeat(64),
        "tokenizer_sha256": "c".repeat(64),
        "features_sha256": features_sha256,
        "split_sha256": "b".repeat(64),
        "alpha_pair": 0.05,
        "alpha_cost": 0.10,
        "routes": {"full-fp32": {
            "pair": binary(),
            "span": binary(),
            "factor_temperature": 1.0,
            "factor_tau": 0.5,
            "class_temperature": [1.0, 1.0],
            "flag_temperature": [1.0, 1.0],
            "action_temperature": 1.0,
            "action_tau": 0.9,
            "max_optimal": 0.05,
            "max_uncertain": 0.10,
            "q_cost": [0.02, 0.02, 0.02, 0.02, 0.02],
            "n_cost": [120, 120, 120, 120, 120],
            "audit": {
                "report_sha256": "d".repeat(64),
                "n_optimal": 250,
                "fp_optimal": 0,
                "beta_upper": beta,
                "n_calib_cost_components": 120,
                "coverage_pair": 0.96,
                "coverage_span": 0.95,
                "coverage_cost": 0.91,
                "ece_pair": 0.02,
                "new_high_confidence_errors": 0,
                "dup_gates_passed": true,
                "cost_gates_passed": true,
                "preregistered_gates_passed": false,
                "versus_baseline": versus
            },
            "audit_passed": audit_passed
        }}
    })
}

/// Files of a valid v2 bundle; callers may replace entries before writing.
pub fn files(audit_passed: bool) -> Vec<(String, Vec<u8>)> {
    let features = serde_json::to_vec(&features_v2()).unwrap();
    let digest = sci_ml::config::sha256_hex(&features);
    vec![
        ("features.json".into(), features),
        (
            "calibration.json".into(),
            serde_json::to_vec(&calibration_v2(&digest, audit_passed)).unwrap(),
        ),
        ("project.onnx".into(), fixture("project.onnx")),
        ("pair.onnx".into(), fixture("pair.onnx")),
        ("span.onnx".into(), fixture("span.onnx")),
        ("site.onnx".into(), fixture("site.onnx")),
        ("cost.onnx".into(), cost_v2_model(true)),
    ]
}

pub fn manifest(files: &[(String, Vec<u8>)]) -> Value {
    json!({
        "abi": 2,
        "model_name": "sci-test-v2",
        "artifact_type": "onnx",
        "ir_version": "2",
        "git_commit": "test-commit",
        "created_at_utc": "2026-12-17T00:00:00Z",
        "files": files.iter().map(|(name, bytes)| json!({
            "path": name,
            "size_bytes": bytes.len(),
            "sha256": sci_ml::config::sha256_hex(bytes),
        })).collect::<Vec<_>>(),
    })
}

pub fn write(dir: &Path, files: &[(String, Vec<u8>)], manifest: &Value) {
    std::fs::create_dir_all(dir).unwrap();
    for (name, bytes) in files {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    std::fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec(manifest).unwrap(),
    )
    .unwrap();
}

pub fn write_valid(dir: &Path, audit_passed: bool) {
    let files = files(audit_passed);
    write(dir, &files, &manifest(&files));
}

/// The same bundle on the `structural-fp32` route: no pinned encoder.
#[allow(dead_code)]
pub fn write_structural(dir: &Path, audit_passed: bool) {
    let mut files = files(audit_passed);
    let slot = files
        .iter_mut()
        .find(|(name, _)| name == "calibration.json")
        .expect("calibration");
    let mut calibration: Value = serde_json::from_slice(&slot.1).unwrap();
    calibration["encoder_sha256"] = Value::Null;
    calibration["tokenizer_sha256"] = Value::Null;
    let route = calibration["routes"]["full-fp32"].take();
    calibration["routes"] = json!({"structural-fp32": route});
    slot.1 = serde_json::to_vec(&calibration).unwrap();
    write(dir, &files, &manifest(&files));
}
