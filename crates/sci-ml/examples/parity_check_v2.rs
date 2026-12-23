//! Standalone ABI v2 parity check through the sci-ml tract-onnx runtime.
//!
//! `parity_check_v2 <bundle-dir> [reference_vectors.json]` loads the bundle with
//! `ModelBundle::load` (SHA-256 manifest, audit gate, operator allowlist), replays
//! every reference row of the five graphs, then checks that each of the 2 x 256
//! pooled dimensions moves `flags` by exactly its `cost_flags_weight` coefficient.
//! Tolerance: `|y - ref| <= 1e-5 + 1e-4 * |ref|`. Prints one JSON object on stdout
//! and exits 0 when every check passes, 1 otherwise.
use sci_ml::ModelBundle;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const GRAPHS: [&str; 5] = ["project", "pair", "span", "site", "cost"];

fn close(actual: f32, expected: f32) -> bool {
    actual.is_finite()
        && expected.is_finite()
        && (actual - expected).abs() <= 1e-5 + 1e-4 * expected.abs()
}

fn floats(value: &Value) -> Result<Vec<f32>, String> {
    value
        .as_array()
        .ok_or("expected an array")?
        .iter()
        .map(|x| {
            x.as_f64()
                .map(|x| x as f32)
                .ok_or_else(|| "expected a number".to_owned())
        })
        .collect()
}

fn rows(value: &Value) -> Result<Vec<Vec<f32>>, String> {
    value
        .as_array()
        .ok_or("expected rows")?
        .iter()
        .map(floats)
        .collect()
}

fn graph(model: &ModelBundle, name: &str, cases: &Value) -> Result<Value, String> {
    let cases = cases
        .as_array()
        .ok_or_else(|| format!("{name}: no cases"))?;
    if cases.is_empty() {
        return Err(format!("{name}: no cases"));
    }
    let (mut peak, mut failures) = (0f32, 0usize);
    for case in cases {
        let inputs = rows(&case[0])?;
        let expected: Vec<f32> = rows(&case[1])?.into_iter().flatten().collect();
        let actual: Vec<f32> = model
            .run_v2(name, &inputs)
            .map_err(|e| format!("{name}: {e}"))?
            .into_iter()
            .flatten()
            .collect();
        if actual.len() != expected.len() {
            return Err(format!(
                "{name}: {} outputs, {} expected",
                actual.len(),
                expected.len()
            ));
        }
        for (&a, &b) in actual.iter().zip(&expected) {
            failures += usize::from(!close(a, b));
            peak = peak.max((a - b).abs());
        }
    }
    Ok(json!({"cases": cases.len(), "max_abs": peak, "failures": failures}))
}

fn sensitivity(model: &ModelBundle, weights: &[f32]) -> Result<Value, String> {
    if weights.len() != 2 * 264 {
        return Err("flags_weight must hold 528 values".into());
    }
    let flags = |pooled: Vec<f32>| -> Result<Vec<f32>, String> {
        let out = model
            .run_v2("cost", &[pooled, vec![0.; 8], vec![0.; 8]])
            .map_err(|e| format!("cost: {e}"))?;
        out.get(2).cloned().ok_or_else(|| "cost: no flags".into())
    };
    let base = flags(vec![0.; 256])?;
    let (mut peak, mut failures, mut zero) = (0f32, 0usize, 0usize);
    for i in 0..256 {
        let mut pooled = vec![0.; 256];
        pooled[i] = 1.;
        let moved = flags(pooled)?;
        for j in 0..2 {
            let delta = moved[j] - base[j];
            let expected = weights[264 * j + i];
            zero += usize::from(delta == 0.);
            failures += usize::from(!close(delta, expected));
            peak = peak.max((delta - expected).abs());
        }
    }
    Ok(json!({"checked": 512, "max_abs": peak, "failures": failures, "unchanged": zero}))
}

fn check(bundle: &Path, references: &Path) -> Result<Value, String> {
    let model = ModelBundle::load(bundle).map_err(|e| format!("load: {e}"))?;
    if model.abi() != 2 {
        return Err("bundle is not ABI v2".into());
    }
    let raw = std::fs::read(references).map_err(|e| format!("{}: {e}", references.display()))?;
    let refs: Value = serde_json::from_slice(&raw).map_err(|e| format!("references: {e}"))?;
    let mut graphs = serde_json::Map::new();
    for name in GRAPHS {
        graphs.insert(name.into(), graph(&model, name, &refs[name])?);
    }
    let sens = sensitivity(&model, &floats(&refs["flags_weight"])?)?;
    let ok = graphs.values().all(|g| g["failures"] == 0)
        && sens["failures"] == 0
        && sens["unchanged"] == 0;
    Ok(json!({
        "ok": ok,
        "abi": 2,
        "model_name": model.model_name(),
        "manifest_blake3": model.manifest_digest,
        "graphs": graphs,
        "sensitivity": sens,
    }))
}

fn main() -> ExitCode {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let report = match args.as_slice() {
        [bundle] => check(bundle, &bundle.join("reference_vectors.json")),
        [bundle, references] => check(bundle, references),
        _ => Err("usage: parity_check_v2 <bundle-dir> [reference_vectors.json]".into()),
    }
    .unwrap_or_else(|error| json!({"ok": false, "error": error}));
    println!("{report}");
    if report["ok"] == true {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
