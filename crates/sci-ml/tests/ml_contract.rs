#[path = "support/mod.rs"]
mod support;

use sci_ml::*;
use std::path::Path;

fn bundle_dir(temp: &tempfile::TempDir) -> std::path::PathBuf {
    temp.path().join("bundle")
}

fn default_bundle(temp: &tempfile::TempDir) -> std::path::PathBuf {
    let dir = bundle_dir(temp);
    support::write_bundle(
        &dir,
        &[0.0; 328],
        &[1.0; 328],
        true,
        [1.0, 0.8, 0.3, 0.1],
        [0.01, 0.02, 0.03, 0.01, 0.02],
    );
    dir
}

fn rewrite_manifest_entry(dir: &Path, name: &str, bytes: Option<&[u8]>) {
    let manifest_path = dir.join("manifest.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    if let Some(bytes) = bytes {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    let actual = std::fs::read(dir.join(name)).unwrap();
    for file in manifest["files"].as_array_mut().unwrap() {
        if file["path"].as_str() == Some(name) {
            file["size_bytes"] = serde_json::json!(actual.len());
            file["sha256"] = serde_json::json!(sci_ml::config::sha256_hex(&actual));
        }
    }
    std::fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
}

fn lcg(state: &mut u64) -> f32 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    let bits = ((*state >> 40) & 0xffffff) as f32 / 16_777_216.0;
    bits * 2.0 - 1.0
}

fn sigmoid(value: f32) -> f32 {
    1.0 / (1.0 + (-value).exp())
}

fn matvec(input: &[f32], weights: &[f32], rows: usize, cols: usize, bias: &[f32]) -> Vec<f32> {
    let mut output = vec![0.0f32; cols];
    for (j, slot) in output.iter_mut().enumerate() {
        let mut sum = bias[j];
        for i in 0..rows {
            sum += input[i] * weights[i * cols + j];
        }
        *slot = sum;
    }
    output
}

fn custom_pair_model(weights: &[f32], bias: [f32; 2]) -> Vec<u8> {
    support::ModelBuilder::new()
        .input(support::ValueInfo::f32("x", &[1, 328]))
        .input(support::ValueInfo::f32("valid", &[1, 328]))
        .input(support::ValueInfo::f32("modalities", &[1, 8]))
        .output(support::ValueInfo::f32("logits", &[1, 2]))
        .init(support::Tensor::f32("W_pair", &[336, 2], weights))
        .init(support::Tensor::f32("B_pair", &[1, 2], &bias))
        .init(support::Tensor::i64("shape_pair", &[2], &[1, 2]))
        .node(support::Node::new(
            "Mul",
            "mask_x",
            &["x", "valid"],
            &["xv"],
        ))
        .node(
            support::Node::new(
                "Concat",
                "concat_modalities",
                &["xv", "modalities"],
                &["feat"],
            )
            .attr("axis", support::Attr::Int(1)),
        )
        .node(support::Node::new(
            "Gemm",
            "pair_gemm",
            &["feat", "W_pair", "B_pair"],
            &["logits_raw"],
        ))
        .node(support::Node::new(
            "Reshape",
            "pair_reshape",
            &["logits_raw", "shape_pair"],
            &["logits"],
        ))
        .build()
}

#[test]
fn loads_valid_bundle_and_runs_all_graphs() {
    let temp = tempfile::tempdir().unwrap();
    let dir = default_bundle(&temp);
    let bundle = ModelBundle::load(&dir).expect("valid bundle");
    assert!(bundle.ml_available());
    assert_eq!(bundle.model_name(), "sci-test-v1");
    assert_eq!(bundle.manifest.files.len(), 6);
    assert_eq!(bundle.manifest_digest.len(), 64);
    let projection = bundle
        .project_checked(&[0.1f32; 768])
        .expect("projection runs");
    assert!(projection.projected.is_some());
    assert!(projection.norm > 0.0);
    assert!(bundle.site(&[0.2f32; 32], &[1.0f32; 32]).is_some());
    let cost = bundle.predict_cost(&CostInput::zero()).expect("cost runs");
    assert!(cost.classes.is_some());
    assert_eq!(cost.verdict, CostVerdict::Unknown);
}

#[test]
fn absent_directory_is_gracefully_unavailable() {
    let temp = tempfile::tempdir().unwrap();
    let missing = temp.path().join("does-not-exist");
    let error = ModelBundle::load(&missing).expect_err("missing directory");
    assert!(matches!(error, ModelError::Unavailable(_)));
    assert!(!error.ml_available());
    assert_eq!(error.kind(), "model_unavailable");
    assert!(ModelBundle::load_optional(&missing).is_none());
}

#[test]
fn audit_negative_rejects_the_bundle() {
    let temp = tempfile::tempdir().unwrap();
    let dir = bundle_dir(&temp);
    support::write_bundle(
        &dir,
        &[0.0; 328],
        &[1.0; 328],
        false,
        [1.0, 0.8, 0.3, 0.1],
        [0.0; 5],
    );
    let error = ModelBundle::load(&dir).expect_err("audit failure");
    assert!(matches!(error, ModelError::AuditFailed(_)), "{error}");
    assert_eq!(error.kind(), "audit_failed");
}

#[test]
fn tampered_sha256_is_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let dir = default_bundle(&temp);
    let mut bytes = std::fs::read(dir.join("project.onnx")).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x01;
    std::fs::write(dir.join("project.onnx"), &bytes).unwrap();
    let error = ModelBundle::load(&dir).expect_err("digest mismatch");
    assert!(
        matches!(error, ModelError::DigestMismatch { .. }),
        "{error}"
    );
}

#[test]
fn declared_size_mismatch_is_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let dir = default_bundle(&temp);
    let manifest_path = dir.join("manifest.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["files"][0]["size_bytes"] = serde_json::json!(999_999);
    std::fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let error = ModelBundle::load(&dir).expect_err("size mismatch");
    assert!(matches!(error, ModelError::SizeMismatch { .. }), "{error}");
}

#[test]
fn path_traversal_manifest_entry_is_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let dir = default_bundle(&temp);
    let manifest_path = dir.join("manifest.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["files"][0]["path"] = serde_json::json!("../escape.json");
    std::fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let error = ModelBundle::load(&dir).expect_err("path traversal");
    assert!(matches!(error, ModelError::PathTraversal(_)), "{error}");
}

#[test]
fn absolute_manifest_path_is_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let dir = default_bundle(&temp);
    let manifest_path = dir.join("manifest.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["files"][0]["path"] = serde_json::json!("/etc/passwd");
    std::fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let error = ModelBundle::load(&dir).expect_err("absolute path");
    assert!(matches!(error, ModelError::PathTraversal(_)), "{error}");
}

#[cfg(unix)]
#[test]
fn symlink_escaping_model_directory_is_rejected() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let dir = default_bundle(&temp);
    let outside = temp.path().join("outside.bin");
    std::fs::write(&outside, b"outside-data").unwrap();
    let link = dir.join("linked.bin");
    symlink(&outside, &link).unwrap();
    let manifest_path = dir.join("manifest.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    let bytes = std::fs::read(&outside).unwrap();
    manifest["files"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "path": "linked.bin",
            "size_bytes": bytes.len(),
            "sha256": sci_ml::config::sha256_hex(&bytes)
        }));
    std::fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let error = ModelBundle::load(&dir).expect_err("symlink escape");
    assert!(matches!(error, ModelError::SymlinkEscape(_)), "{error}");
}

#[test]
fn unexpected_onnx_operator_is_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let dir = default_bundle(&temp);
    let model = support::ModelBuilder::new()
        .input(support::ValueInfo::f32("x", &[1, 328]))
        .input(support::ValueInfo::f32("valid", &[1, 328]))
        .input(support::ValueInfo::f32("modalities", &[1, 8]))
        .output(support::ValueInfo::f32("logits", &[1, 2]))
        .node(support::Node::new("Softmax", "bad", &["x"], &["logits"]))
        .build();
    rewrite_manifest_entry(&dir, "pair.onnx", Some(&model));
    let error = ModelBundle::load(&dir).expect_err("operator rejection");
    assert!(
        matches!(
            error,
            ModelError::OnnxOperator(_) | ModelError::OnnxInvalid(_)
        ),
        "{error}"
    );
}

#[test]
fn wrong_onnx_opset_is_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let dir = default_bundle(&temp);
    let mut builder = support::ModelBuilder::new();
    builder.opset = 16;
    let model = builder
        .input(support::ValueInfo::f32("embedding", &[1, 768]))
        .output(support::ValueInfo::f32("projected", &[1, 128]))
        .init(support::Tensor::f32(
            "W",
            &[768, 128],
            &vec![0.0; 768 * 128],
        ))
        .init(support::Tensor::f32("B", &[1, 128], &vec![0.0; 128]))
        .node(support::Node::new(
            "Gemm",
            "gemm",
            &["embedding", "W", "B"],
            &["projected"],
        ))
        .build();
    rewrite_manifest_entry(&dir, "project.onnx", Some(&model));
    let error = ModelBundle::load(&dir).expect_err("opset rejection");
    assert!(
        matches!(
            error,
            ModelError::OnnxOpset {
                expected: 17,
                actual: 16
            }
        ),
        "{error}"
    );
}

#[test]
fn invalid_calibration_parameters_are_rejected() {
    for (key, value) in [
        ("temperature", serde_json::json!(0.0)),
        ("temperature_f", serde_json::json!(-1.0)),
        ("tau", serde_json::json!(1.0)),
        ("max_f", serde_json::json!(1.5)),
        ("q_pair_r0_r3", serde_json::json!([0.1, 0.2, 0.3])),
        ("q_cost", serde_json::json!([0.1, -0.2, 0.3, 0.1, 0.1])),
        ("audit_passed", serde_json::json!(false)),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let dir = default_bundle(&temp);
        let mut calibration: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("calibration.json")).unwrap()).unwrap();
        calibration["routes"]["full-fp32"][key] = value;
        let bytes = serde_json::to_vec(&calibration).unwrap();
        rewrite_manifest_entry(&dir, "calibration.json", Some(&bytes));
        assert!(
            ModelBundle::load(&dir).is_err(),
            "calibration key {key} should be rejected"
        );
    }
}

#[test]
fn invalid_features_dimensions_and_std_are_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let dir = bundle_dir(&temp);
    support::write_bundle(&dir, &[0.0; 327], &[1.0; 328], true, [0.1; 4], [0.0; 5]);
    assert!(matches!(
        ModelBundle::load(&dir),
        Err(ModelError::FeaturesInvalid(_))
    ));
    let temp = tempfile::tempdir().unwrap();
    let dir = bundle_dir(&temp);
    let mut std = [1.0f32; 328];
    std[17] = 0.0;
    support::write_bundle(&dir, &[0.0; 328], &std, true, [0.1; 4], [0.0; 5]);
    assert!(matches!(
        ModelBundle::load(&dir),
        Err(ModelError::FeaturesInvalid(_))
    ));
}

#[test]
fn normalization_zeroes_masked_features_after_scaling() {
    let temp = tempfile::tempdir().unwrap();
    let dir = bundle_dir(&temp);
    let mut mean = [0.0f32; 328];
    let mut std = [1.0f32; 328];
    mean[0] = 2.0;
    std[0] = 4.0;
    mean[1] = 10.0;
    std[1] = 2.0;
    support::write_bundle(&dir, &mean, &std, true, [0.1; 4], [0.0; 5]);
    let bundle = ModelBundle::load(&dir).unwrap();
    let mut raw = [0.0f32; 328];
    let mut valid = [1.0f32; 328];
    raw[0] = 6.0;
    raw[1] = f32::NAN;
    valid[1] = 0.0;
    let normalized = bundle.normalize_pair_features(&raw, &valid).unwrap();
    assert!((normalized[0] - 1.0).abs() < 1e-6);
    assert_eq!(normalized[1], 0.0);
    assert!(normalized[2..].iter().all(|value| *value == 0.0));
}

#[test]
fn zero_norm_projection_is_absent() {
    let temp = tempfile::tempdir().unwrap();
    let dir = default_bundle(&temp);
    let model = support::ModelBuilder::new()
        .input(support::ValueInfo::f32("embedding", &[1, 768]))
        .output(support::ValueInfo::f32("projected", &[1, 128]))
        .init(support::Tensor::f32(
            "W",
            &[768, 128],
            &vec![0.0; 768 * 128],
        ))
        .init(support::Tensor::f32("B", &[1, 128], &vec![0.0; 128]))
        .node(support::Node::new(
            "Gemm",
            "gemm",
            &["embedding", "W", "B"],
            &["projected"],
        ))
        .build();
    rewrite_manifest_entry(&dir, "project.onnx", Some(&model));
    let bundle = ModelBundle::load(&dir).unwrap();
    assert!(bundle.project(&[0.0f32; 768]).is_none());
    let checked = bundle.project_checked(&[0.0f32; 768]).unwrap();
    assert!(checked.projected.is_none());
    assert_eq!(checked.norm, 0.0);
    assert!(checked.reason.is_some());
}

#[test]
fn project_parity_with_manual_matrix_is_below_tolerance() {
    let temp = tempfile::tempdir().unwrap();
    let dir = default_bundle(&temp);
    let bundle = ModelBundle::load(&dir).unwrap();
    let mut state = 0x1234_5678u64;
    let embedding: Vec<f32> = (0..768).map(|_| lcg(&mut state)).collect();
    let raw = matvec(
        &embedding,
        &support::project_weights(),
        768,
        128,
        &support::project_bias(),
    );
    let norm = raw.iter().map(|value| value * value).sum::<f32>().sqrt();
    let result = bundle.project_checked(&embedding).unwrap();
    for (actual, expected) in result.raw.iter().zip(&raw) {
        assert!((actual - expected).abs() < 1e-5);
    }
    let projected = result.projected.unwrap();
    for (actual, expected) in projected.iter().zip(&raw) {
        assert!((actual - expected / norm).abs() < 1e-5);
    }
    let norm_actual = projected
        .iter()
        .map(|value| value * value)
        .sum::<f32>()
        .sqrt();
    assert!((norm_actual - 1.0).abs() < 1e-5);
}

#[test]
fn pair_parity_with_manual_matrix_is_below_tolerance() {
    let temp = tempfile::tempdir().unwrap();
    let dir = bundle_dir(&temp);
    let mut mean = [0.0f32; 328];
    let mut std = [1.0f32; 328];
    mean[0] = 0.5;
    std[0] = 2.0;
    support::write_bundle(&dir, &mean, &std, true, [0.1; 4], [0.0; 5]);
    let bundle = ModelBundle::load(&dir).unwrap();
    let mut state = 0xabcdef01u64;
    let mut x = [0.0f32; 328];
    let mut valid = [0.0f32; 328];
    for index in 0..328 {
        x[index] = lcg(&mut state) * 2.0 + 0.5;
        valid[index] = if index % 3 == 0 { 0.0 } else { 1.0 };
    }
    let modalities = [1.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0];
    let view = PairView::new(x, valid, modalities);
    let output = bundle.predict_pair(&view).unwrap();
    let mut normalized = [0.0f32; 328];
    for index in 0..328 {
        normalized[index] = if valid[index] == 0.0 {
            0.0
        } else {
            (x[index] - mean[index]) / std[index]
        };
    }
    let mut feat = Vec::with_capacity(336);
    for index in 0..328 {
        feat.push(normalized[index] * valid[index]);
    }
    feat.extend_from_slice(&modalities);
    let logits = matvec(
        &feat,
        &support::pair_weights(),
        336,
        2,
        &support::pair_bias(),
    );
    assert!((output.logits[0] - logits[0]).abs() < 1e-5);
    assert!((output.logits[1] - logits[1]).abs() < 1e-5);
    assert!((output.p_clone - sigmoid(logits[0])).abs() < 1e-5);
    assert!((output.p_indeterminate - sigmoid(logits[1])).abs() < 1e-5);
}

#[test]
fn site_parity_with_manual_matrix_is_below_tolerance() {
    let temp = tempfile::tempdir().unwrap();
    let dir = default_bundle(&temp);
    let bundle = ModelBundle::load(&dir).unwrap();
    let mut state = 0x5555_aaaa;
    let site: [f32; 32] = std::array::from_fn(|_| lcg(&mut state) * 3.0);
    let mut valid = [1.0f32; 32];
    valid[5] = 0.0;
    let hidden = bundle.site(&site, &valid).unwrap();
    let masked: Vec<f32> = site
        .iter()
        .zip(valid)
        .map(|(value, mask)| value * mask)
        .collect();
    let raw = matvec(
        &masked,
        &support::site_weights(),
        32,
        64,
        &support::site_bias(),
    );
    for (actual, expected) in hidden.iter().zip(raw) {
        assert!((actual - expected.max(0.0)).abs() < 1e-5);
    }
}

#[test]
fn cost_parity_and_calibrated_postprocessing() {
    let temp = tempfile::tempdir().unwrap();
    let dir = default_bundle(&temp);
    let bundle = ModelBundle::load(&dir).unwrap();
    let mut state = 0x0bad_f00du64;
    let pooled: [f32; 256] = std::array::from_fn(|_| lcg(&mut state) * 0.5);
    let context: [f32; 8] = std::array::from_fn(|_| lcg(&mut state));
    let valid = [1.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0];
    let input = CostInput::new(pooled, context, valid, false);
    let prediction = bundle.predict_cost(&input).unwrap();
    let classes = prediction.classes.unwrap();
    for axis in classes {
        let sum: f32 = axis.iter().sum();
        assert!((sum - 1.0).abs() < 1e-5);
    }
    let hidden: Vec<f32> = matvec(&pooled, &support::cost_w1(), 256, 32, &support::cost_b1())
        .into_iter()
        .map(|value| value.max(0.0))
        .collect();
    let part_a = matvec(&hidden, &support::cost_w2(), 32, 14, &support::cost_b2());
    let scaled_context: Vec<f32> = context
        .iter()
        .zip(valid)
        .map(|(value, mask)| value * mask)
        .collect();
    let part_b = matvec(
        &scaled_context,
        &support::cost_wctx(),
        8,
        14,
        &support::cost_bctx(),
    );
    let raw_classes: Vec<f32> = part_a.iter().zip(&part_b).map(|(a, b)| a + b).collect();
    for axis in 0..2 {
        let values = &raw_classes[axis * 7..(axis + 1) * 7];
        let max = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let exps: Vec<f32> = values.iter().map(|value| (value - max).exp()).collect();
        let sum: f32 = exps.iter().sum();
        for index in 0..7 {
            assert!((classes[axis][index] - exps[index] / sum).abs() < 1e-5);
        }
    }
    let quantiles = prediction.quantiles.unwrap();
    let raw_quantiles = matvec(&pooled, &support::cost_wq(), 256, 15, &support::cost_bq());
    for slot in 0..5 {
        let median = raw_quantiles[slot * 3];
        let widening = [0.01, 0.02, 0.03, 0.01, 0.02][slot];
        let lower_spread = (raw_quantiles[slot * 3 + 1].exp()).ln_1p() + widening;
        let upper_spread = (raw_quantiles[slot * 3 + 2].exp()).ln_1p() + widening;
        assert!((quantiles[slot].median - median).abs() < 1e-5);
        assert!((quantiles[slot].lower - (median - lower_spread)).abs() < 1e-4);
        assert!((quantiles[slot].upper - (median + upper_spread)).abs() < 1e-4);
        assert!(quantiles[slot].lower <= quantiles[slot].median);
        assert!(quantiles[slot].upper >= quantiles[slot].median);
    }
    let flags = matvec(
        &scaled_context,
        &support::cost_wf(),
        8,
        2,
        &support::cost_bf(),
    );
    assert!((prediction.prob_already_optimal - sigmoid(flags[0])).abs() < 1e-5);
    assert!((prediction.uncertainty - sigmoid(flags[1])).abs() < 1e-5);
    assert!(!prediction.opaque_dominant);
}

#[test]
fn opaque_dominant_forces_unknown_and_none() {
    let temp = tempfile::tempdir().unwrap();
    let dir = default_bundle(&temp);
    let bundle = ModelBundle::load(&dir).unwrap();
    let input = CostInput {
        opaque_dominant: true,
        ..CostInput::zero()
    };
    let prediction = bundle.predict_cost(&input).unwrap();
    assert_eq!(prediction.verdict, CostVerdict::Unknown);
    assert!(prediction.classes.is_none());
    assert!(prediction.cpu_class.is_none());
    assert!(prediction.peak_class.is_none());
    assert!(prediction.quantiles.is_none());
    assert_eq!(prediction.prob_already_optimal, 0.0);
    assert_eq!(prediction.uncertainty, 1.0);
    assert!(!prediction.eligible_alert);
    assert!(prediction.recommendation.is_none());
    assert!(prediction.opaque_dominant);
    assert!(prediction.reason.unwrap().contains("opaque_dominant"));
}

#[test]
fn tiled_maxsim_matches_full_matrix_reference() {
    let mut state = 0x1122_3344u64;
    let mut left = vec![[0.0f32; 128]; 67];
    for row in &mut left {
        for value in row.iter_mut() {
            *value = lcg(&mut state);
        }
        let norm = row.iter().map(|value| value * value).sum::<f32>().sqrt();
        for value in row.iter_mut() {
            *value /= norm;
        }
    }
    let mut right = vec![[0.0f32; 128]; 41];
    for row in &mut right {
        for value in row.iter_mut() {
            *value = lcg(&mut state);
        }
        let norm = row.iter().map(|value| value * value).sum::<f32>().sqrt();
        for value in row.iter_mut() {
            *value /= norm;
        }
    }
    let tiled = tiled_maxsim(&left, &right);
    let reference = reference_maxsim(&left, &right);
    for index in 0..8 {
        assert!(
            (tiled[index] - reference[index]).abs() < 1e-5,
            "stat {index}: {} vs {}",
            tiled[index],
            reference[index]
        );
    }
    assert!(tiled[0] >= 0.0 && tiled[0] <= 1.0);
    assert!(tiled[2] <= tiled[5] && tiled[5] <= tiled[6] && tiled[6] <= tiled[3]);
    assert!((0.0..=1.0).contains(&tiled[7]));
    assert_eq!(tiled_maxsim(&[], &right), [0.0; 8]);
}

#[test]
fn tiled_maxsim_exact_identity_case() {
    let mut basis_a = [0.0f32; 128];
    basis_a[0] = 1.0;
    let mut basis_b = [0.0f32; 128];
    basis_b[1] = 1.0;
    let left = [basis_a, basis_b];
    let stats = tiled_maxsim(&left, &left);
    for value in stats {
        assert!((value - 1.0).abs() < 1e-6, "{stats:?}");
    }
    let mut basis_c = [0.0f32; 128];
    basis_c[2] = 1.0;
    let orthogonal = tiled_maxsim(&left, &[basis_c, basis_c]);
    for (index, value) in orthogonal.iter().enumerate() {
        if index == 7 {
            assert!((value - 0.0).abs() < 1e-6);
        } else {
            assert!(*value < 0.0001, "{orthogonal:?}");
        }
    }
}

#[test]
fn confidences_are_monotonic_r0_to_r3_on_many_random_inputs() {
    let temp = tempfile::tempdir().unwrap();
    let dir = default_bundle(&temp);
    let bundle = ModelBundle::load(&dir).unwrap();
    let mut state = 0xdead_beefu64;
    for _ in 0..128 {
        let views: [PairView; 4] = std::array::from_fn(|_| {
            let mut x = [0.0f32; 328];
            let mut valid = [1.0f32; 328];
            for index in 0..328 {
                x[index] = lcg(&mut state);
                if index % 11 == 0 {
                    valid[index] = 0.0;
                }
            }
            let modalities: [f32; 8] =
                std::array::from_fn(|_| if lcg(&mut state) > 0.0 { 1.0 } else { 0.0 });
            PairView::new(x, valid, modalities)
        });
        let prediction = bundle.predict_pair_views(&views).unwrap();
        assert_eq!(prediction.confidences.len(), 4);
        assert_eq!(prediction.confidences[0], 0.0);
        for index in 1..4 {
            assert!(
                prediction.confidences[index] + 1e-7 >= prediction.confidences[index - 1],
                "confidence decreased at R{index}: {:?}",
                prediction.confidences
            );
        }
        assert!(prediction
            .views
            .iter()
            .all(|view| view.confidence.is_finite()));
    }
}

#[test]
fn conformal_rule_decides_and_abstains_on_ambiguous_sets() {
    let temp = tempfile::tempdir().unwrap();
    let dir = default_bundle(&temp);
    let mut weights = vec![0.0f32; 336 * 2];
    // Drive all logits from feature 0 with a modest slope.
    weights[0] = 4.0;
    weights[1] = 0.0;
    rewrite_manifest_entry(
        &dir,
        "pair.onnx",
        Some(&custom_pair_model(&weights, [0.0, -4.0])),
    );
    let bundle = ModelBundle::load(&dir).unwrap();
    let make_view = |feature0: f32| {
        let mut x = [0.0f32; 328];
        let mut valid = [1.0f32; 328];
        x[0] = feature0;
        valid[0] = 1.0;
        PairView::new(x, valid, [1.0; 8])
    };
    let positive = bundle.predict_pair_views(&[make_view(1.0); 4]).unwrap();
    assert!(!positive.abstained, "{:?}", positive.reason);
    assert_eq!(positive.is_duplicate, Some(true));
    assert!(positive.similarity_pct.is_some());

    let negative = bundle.predict_pair_views(&[make_view(-1.0); 4]).unwrap();
    assert!(!negative.abstained, "{:?}", negative.reason);
    assert_eq!(negative.is_duplicate, Some(false));

    let mut weights = vec![0.0f32; 336 * 2];
    weights[0] = 0.0;
    rewrite_manifest_entry(
        &dir,
        "pair.onnx",
        Some(&custom_pair_model(&weights, [0.0, -8.0])),
    );
    let bundle = ModelBundle::load(&dir).unwrap();
    let neutral = bundle.predict_pair_views(&[PairView::zero(); 4]).unwrap();
    assert!(neutral.abstained);
    assert!(neutral.is_duplicate.is_none());
    assert!(neutral.similarity_pct.is_none());
}

#[test]
fn sign_contradiction_critical_unknowns_and_max_f_abstain() {
    let temp = tempfile::tempdir().unwrap();
    let dir = default_bundle(&temp);
    let mut weights = vec![0.0f32; 336 * 2];
    weights[0] = 4.0;
    weights[1] = 0.0;
    rewrite_manifest_entry(
        &dir,
        "pair.onnx",
        Some(&custom_pair_model(&weights, [0.0, -4.0])),
    );
    let bundle = ModelBundle::load(&dir).unwrap();
    let view = |feature0: f32| {
        let mut x = [0.0f32; 328];
        let mut valid = [1.0f32; 328];
        x[0] = feature0;
        valid[0] = 1.0;
        PairView::new(x, valid, [1.0; 8])
    };
    let prediction = bundle
        .predict_pair_views(&[view(2.0), view(2.0), view(2.0), view(-2.0)])
        .unwrap();
    assert!(prediction.contradiction);
    assert!(prediction.abstained);
    assert!(prediction.reason.unwrap().contains("contradictory"));

    // With a clear positive logit, >40% critical unknowns still abstain.
    let good = bundle
        .predict_pair_views_with_unknowns(&[view(2.0); 4], 0.41)
        .unwrap();
    assert!(good.abstained);
    assert!(good.reason.unwrap().contains("40%"));
    let ok = bundle
        .predict_pair_views_with_unknowns(&[view(2.0); 4], 0.0)
        .unwrap();
    assert!(!ok.abstained, "{:?}", ok.reason);

    // Indeterminate head above max_f forces abstention.
    let mut weights = vec![0.0f32; 336 * 2];
    weights[0] = 0.0;
    weights[1] = 0.0;
    rewrite_manifest_entry(
        &dir,
        "pair.onnx",
        Some(&custom_pair_model(&weights, [4.0, 4.0])),
    );
    let bundle = ModelBundle::load(&dir).unwrap();
    let uncertain = bundle.predict_pair_views(&[view(1.0); 4]).unwrap();
    assert!(uncertain.abstained, "{:?}", uncertain);
    assert!(uncertain.reason.unwrap().contains("max_f"));
}

#[test]
fn vector_index_int8_recall_is_at_least_99_percent() {
    let mut index = LocalVectorIndex::new();
    let mut state = 0x9988_7766u64;
    for id in 0..1500usize {
        let mut vector = [0.0f32; 128];
        for value in &mut vector {
            *value = lcg(&mut state);
        }
        index
            .insert(
                vector,
                VectorMetadata::new("snap", format!("digest-{id}"), id as u64, id as u64 + 10, 1),
            )
            .unwrap();
    }
    let mut total_recall = 0.0f32;
    let queries = 40;
    for _ in 0..queries {
        let mut query = [0.0f32; 128];
        for value in &mut query {
            *value = lcg(&mut state);
        }
        let norm = query.iter().map(|value| value * value).sum::<f32>().sqrt();
        for value in &mut query {
            *value /= norm;
        }
        let exact = index.search_exact(&query, 10);
        let approximate = index.search(&query, 10);
        let overlap = approximate
            .iter()
            .filter(|hit| exact.iter().any(|candidate| candidate.index == hit.index))
            .count();
        total_recall += overlap as f32 / 10.0;
    }
    let recall = total_recall / queries as f32;
    assert!(recall >= 0.99, "recall@10={recall}");
}

#[test]
fn vector_index_serialization_is_digest_verified() {
    let temp = tempfile::tempdir().unwrap();
    let mut index = LocalVectorIndex::new();
    for id in 0..12usize {
        let mut vector = [0.0f32; 128];
        vector[id % 128] = 1.0;
        vector[(id * 7 + 3) % 128] = 0.25;
        index
            .insert(
                vector,
                VectorMetadata::new(
                    "snap-1",
                    format!("digest-{id}"),
                    id as u64,
                    id as u64 + 1,
                    2,
                )
                .with_tombstone(id == 5),
            )
            .unwrap();
    }
    let bytes = index.to_bytes();
    assert_eq!(index.blake3_digest().len(), 64);
    assert_eq!(index.sha256_digest().len(), 64);
    let restored = LocalVectorIndex::from_bytes(&bytes).unwrap();
    assert_eq!(restored.len(), 12);
    assert!(restored.metadata(5).unwrap().tombstone);
    let path = temp.path().join("vectors.bin");
    index.save(&path).unwrap();
    assert_eq!(LocalVectorIndex::load(&path).unwrap(), index);
    let query = index.vector(0).copied().unwrap();
    assert!(index
        .search(&query, 12)
        .iter()
        .all(|hit| !hit.metadata.tombstone));
    let mut tampered = bytes.clone();
    tampered[20] ^= 0xff;
    assert!(matches!(
        LocalVectorIndex::from_bytes(&tampered),
        Err(ModelError::IndexCorrupt(_))
    ));
    let mut tampered_digest = bytes.clone();
    let last = tampered_digest.len() - 1;
    tampered_digest[last] ^= 0x55;
    assert!(matches!(
        LocalVectorIndex::from_bytes(&tampered_digest),
        Err(ModelError::IndexCorrupt(_))
    ));
    assert_eq!(index.compact_tombstones(), 1);
    assert_eq!(index.len(), 11);
}

#[test]
fn vector_index_rejects_invalid_vectors_and_queries() {
    let mut index = LocalVectorIndex::new();
    let meta = VectorMetadata::new("s", "d", 0, 1, 0);
    assert!(matches!(
        index.insert([0.0; 128], meta.clone()),
        Err(ModelError::InvalidInput(_))
    ));
    let mut vector = [0.0f32; 128];
    vector[0] = f32::NAN;
    assert!(matches!(
        index.insert(vector, meta.clone()),
        Err(ModelError::InvalidInput(_))
    ));
    assert!(index.is_empty());
    let mut valid = [0.0f32; 128];
    valid[0] = 1.0;
    index.insert(valid, meta).unwrap();
    let mut bad_query = [0.0f32; 128];
    bad_query[0] = f32::INFINITY;
    assert!(index.search(&bad_query, 5).is_empty());
    assert_eq!(LocalVectorIndex::MAX_VECTORS, 100_000);
    assert_eq!(LocalVectorIndex::DIM, 128);
}

#[test]
fn local_index_search_respects_k_and_ordering() {
    let mut index = LocalVectorIndex::new();
    let mut vector = [0.0f32; 128];
    vector[0] = 1.0;
    index
        .insert(vector, VectorMetadata::new("s", "a", 0, 1, 1))
        .unwrap();
    let mut vector2 = [0.0f32; 128];
    vector2[1] = 1.0;
    index
        .insert(vector2, VectorMetadata::new("s", "b", 0, 1, 1))
        .unwrap();
    let query = index.vector(0).copied().unwrap();
    let hits = index.search(&query, 2);
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].index, 0);
    assert!(hits[0].score >= hits[1].score);
    assert!(index.search(&query, 0).is_empty());
    assert_eq!(hits[0].metadata.digest, "a");
}

#[test]
fn static_fixture_bundle_loads_from_fixtures_ml() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/ml/valid");
    if path.exists() {
        let bundle = ModelBundle::load(&path).expect("static fixture bundle");
        assert_eq!(bundle.model_name(), "sci-test-v1");
        let projection = bundle.project_checked(&[0.5f32; 768]).unwrap();
        assert!(projection.projected.is_some());
        let cost = bundle.predict_cost(&CostInput::zero()).unwrap();
        assert!(cost.classes.is_some());
    } else {
        panic!("fixtures/ml/valid is missing");
    }
}

#[test]
fn r0_bias_sign_does_not_contradict_positive_r1_to_r3() {
    let temp = tempfile::tempdir().unwrap();
    let dir = default_bundle(&temp);
    let mut weights = vec![0.0f32; 336 * 2];
    weights[0] = 4.0;
    rewrite_manifest_entry(
        &dir,
        "pair.onnx",
        Some(&custom_pair_model(&weights, [0.0, -4.0])),
    );
    let bundle = ModelBundle::load(&dir).unwrap();
    let view = |feature0: f32| {
        let mut x = [0.0f32; 328];
        let mut valid = [1.0f32; 328];
        x[0] = feature0;
        valid[0] = 1.0;
        PairView::new(x, valid, [1.0; 8])
    };
    let prediction = bundle
        .predict_pair_views(&[view(-2.0), view(2.0), view(2.0), view(2.0)])
        .unwrap();
    assert!(!prediction.contradiction);
    assert_eq!(prediction.sign, Some(1));
    assert_eq!(prediction.confidences[0], 0.0);
    assert!(!prediction.abstained, "{:?}", prediction.reason);
}
