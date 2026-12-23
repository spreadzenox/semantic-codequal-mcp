//! ABI v2 loader, fail-closed validation and flag-head regression tests.

#[path = "support/mod.rs"]
mod support;

use sci_ml::*;
use serde_json::{json, Value};
use support::v2;

fn bundle(temp: &tempfile::TempDir) -> std::path::PathBuf {
    let dir = temp.path().join("v2");
    v2::write_valid(&dir, true);
    dir
}

/// Write `files` after `edit` and return the load error.
fn load_error(edit: impl FnOnce(&mut Vec<(String, Vec<u8>)>, &mut Value)) -> ModelError {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("v2");
    let mut files = v2::files(true);
    let mut manifest = v2::manifest(&files);
    edit(&mut files, &mut manifest);
    v2::write(&dir, &files, &manifest);
    ModelBundle::load(&dir).expect_err("bundle must be refused")
}

fn set_json(files: &mut [(String, Vec<u8>)], name: &str, edit: impl FnOnce(&mut Value)) {
    let entry = files.iter_mut().find(|(path, _)| path == name).unwrap();
    let mut value: Value = serde_json::from_slice(&entry.1).unwrap();
    edit(&mut value);
    entry.1 = serde_json::to_vec(&value).unwrap();
}

fn refresh(files: &[(String, Vec<u8>)], manifest: &mut Value) {
    *manifest = v2::manifest(files);
}

fn logit(p: f32) -> f32 {
    (p / (1.0 - p)).ln()
}

#[test]
fn valid_v2_bundle_loads_all_five_graphs() {
    let temp = tempfile::tempdir().unwrap();
    let model = ModelBundle::load(&bundle(&temp)).expect("valid v2 bundle");
    assert_eq!(model.abi(), 2);
    assert!(model.certified());
    assert_eq!(model.calibration.route_name, "full-fp32");
    assert_eq!(model.features_v2().unwrap().version, "F2/2");
    assert_eq!(
        model.features.names,
        v2::features_v2()["pair"]["names"]
            .as_array()
            .unwrap()
            .iter()
            .map(|name| name.as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    );

    let projected = model.project(&[0.01; EMBEDDING_DIM]).expect("projection");
    let norm: f32 = projected.iter().map(|v| v * v).sum::<f32>().sqrt();
    assert!((norm - 1.0).abs() < 1e-5);

    let view = PairView::new([0.2; FEATURE_DIM], [1.0; FEATURE_DIM], [1.0; MODALITY_DIM]);
    assert!(model.predict_pair(&view).is_some());
    let span = model
        .predict_span_checked(&view, &[1.0; 16], &[1.0; 16])
        .expect("span prediction");
    assert!((0.0..=1.0).contains(&span.p_factorizable));

    let (hidden, hotspot) = model
        .site_v2_checked(&[0.5; SITE_DIM], &[1.0; SITE_DIM])
        .expect("site v2");
    assert!(hidden.iter().all(|value| *value >= 0.0) && hotspot.is_finite());

    let cost = model
        .predict_cost_checked(&CostInput::new(
            [0.3; POOLED_DIM],
            [1.0; 8],
            [1.0; 8],
            false,
        ))
        .expect("cost prediction");
    assert!(cost.prob_action.is_some());
    assert_ne!(
        cost.verdict,
        CostVerdict::AlreadyOptimal,
        "v2 never concludes optimality"
    );
}

#[test]
fn historical_v1_bundle_still_loads_with_abi_one() {
    let fixture =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/ml/valid");
    let model = ModelBundle::load(&fixture).expect("historical v1 bundle");
    assert_eq!(model.abi(), 1);
    assert!(model.features_v2().is_none() && model.calibration_v2().is_none());
    assert!(model
        .predict_span_checked(&PairView::zero(), &[0.0; 16], &[0.0; 16])
        .is_err());
    let cost = model.predict_cost(&CostInput::zero()).expect("v1 cost");
    assert_eq!(cost.prob_action, None);
}

#[test]
fn flags_are_linear_in_pooled_and_ignore_masked_context() {
    let temp = tempfile::tempdir().unwrap();
    let model = ModelBundle::load(&bundle(&temp)).unwrap();
    let weights = v2::flags_weights();
    let flags = |pooled: [f32; POOLED_DIM], context: [f32; 8], valid: [f32; 8]| {
        let cost = model
            .predict_cost_checked(&CostInput::new(pooled, context, valid, false))
            .unwrap();
        [logit(cost.prob_already_optimal), logit(cost.uncertainty)]
    };
    let base = flags([0.0; POOLED_DIM], [0.0; 8], [0.0; 8]);
    for index in 0..256 {
        let mut pooled = [0.0; POOLED_DIM];
        pooled[index] = 0.5;
        let moved = flags(pooled, [0.0; 8], [0.0; 8]);
        for row in 0..2 {
            let expected = weights[row * 264 + index] * 0.5;
            assert!(
                (moved[row] - base[row] - expected).abs() < 1e-4,
                "pooled[{index}] row {row}: {} vs {expected}",
                moved[row] - base[row]
            );
        }
    }
    // A masked context never changes the outputs.
    assert_eq!(flags([0.0; POOLED_DIM], [9.0; 8], [0.0; 8]), base);
}

#[test]
fn v1_style_flag_head_without_pooled_weights_is_refused() {
    let error = load_error(|files, manifest| {
        files
            .iter_mut()
            .find(|(name, _)| name == "cost.onnx")
            .unwrap()
            .1 = v2::cost_v2_model(false);
        refresh(files, manifest);
    });
    assert!(
        matches!(error, ModelError::OnnxInvalid(ref reason) if reason.contains("pooled")),
        "{error}"
    );
}

#[test]
fn negative_or_inconsistent_audits_fail_closed() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("negative");
    v2::write_valid(&dir, false);
    assert!(matches!(
        ModelBundle::load(&dir),
        Err(ModelError::AuditFailed(_))
    ));

    let gates = load_error(|files, manifest| {
        set_json(files, "calibration.json", |value| {
            value["routes"]["full-fp32"]["audit"]["cost_gates_passed"] = json!(false);
        });
        refresh(files, manifest);
    });
    assert!(matches!(gates, ModelError::AuditFailed(_)), "{gates}");

    let beta = load_error(|files, manifest| {
        set_json(files, "calibration.json", |value| {
            value["routes"]["full-fp32"]["audit"]["beta_upper"] = json!(0.01);
        });
        refresh(files, manifest);
    });
    assert!(matches!(beta, ModelError::CalibrationInvalid(_)), "{beta}");
}

#[test]
fn hybrid_must_beat_the_deterministic_baseline_on_every_metric() {
    // A tie or a loss on one metric closes the route, on dup and on cost alike.
    for (task, metric, pair) in [
        ("dup", "strict_f1", json!([0.3, 0.3])),
        ("dup", "recall10", json!([0.5, 0.6])),
        ("cost", "action_f1", json!([0.0, 0.0])),
        ("cost", "top1", json!([0.04, 0.05])),
    ] {
        let error = load_error(|files, manifest| {
            set_json(files, "calibration.json", |value| {
                value["routes"]["full-fp32"]["audit"]["versus_baseline"][task][metric] =
                    pair.clone();
            });
            refresh(files, manifest);
        });
        assert!(
            matches!(error, ModelError::AuditFailed(_)),
            "{task}.{metric}: {error}"
        );
    }
    let range = load_error(|files, manifest| {
        set_json(files, "calibration.json", |value| {
            value["routes"]["full-fp32"]["audit"]["versus_baseline"]["dup"]["span_f1"] =
                json!([1.5, 0.5]);
        });
        refresh(files, manifest);
    });
    assert!(
        matches!(range, ModelError::CalibrationInvalid(_)),
        "{range}"
    );
}

#[test]
fn former_absolute_thresholds_are_reported_not_enforced() {
    // The preregistered ambition levels (coverage, ECE, optimal FPR, support of the
    // optimal population) no longer close a route that beats the baseline.
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("relaxed");
    let mut files = v2::files(true);
    set_json(&mut files, "calibration.json", |value| {
        let audit = &mut value["routes"]["full-fp32"]["audit"];
        audit["n_optimal"] = json!(100);
        audit["fp_optimal"] = json!(5);
        audit["beta_upper"] = json!(sci_ml::v2::clopper_pearson_upper(5, 100, 0.05));
        audit["coverage_pair"] = json!(0.90);
        audit["coverage_cost"] = json!(0.80);
        audit["ece_pair"] = json!(0.08);
        audit["new_high_confidence_errors"] = json!(3);
    });
    v2::write(&dir, &files, &v2::manifest(&files));
    ModelBundle::load(&dir).expect("a hybrid that beats the baseline is served");
}

#[test]
fn closed_schemas_reject_unknown_duplicate_and_missing_fields() {
    let unknown = load_error(|files, manifest| {
        set_json(files, "calibration.json", |value| value["extra"] = json!(1));
        refresh(files, manifest);
    });
    assert!(
        matches!(unknown, ModelError::CalibrationInvalid(_)),
        "{unknown}"
    );

    let missing = load_error(|files, manifest| {
        set_json(files, "calibration.json", |value| {
            value.as_object_mut().unwrap().remove("tokenizer_sha256");
        });
        refresh(files, manifest);
    });
    assert!(
        matches!(missing, ModelError::CalibrationInvalid(_)),
        "{missing}"
    );

    let duplicate = load_error(|files, manifest| {
        let entry = files
            .iter_mut()
            .find(|(n, _)| n == "features.json")
            .unwrap();
        let text = String::from_utf8(entry.1.clone()).unwrap();
        entry.1 = text
            .replacen("{\"abi\":2,", "{\"abi\":2,\"abi\":2,", 1)
            .into_bytes();
        let digest = sci_ml::config::sha256_hex(&entry.1);
        set_json(files, "calibration.json", |value| {
            value["features_sha256"] = json!(digest)
        });
        refresh(files, manifest);
    });
    assert!(
        matches!(duplicate, ModelError::FeaturesInvalid(_)),
        "{duplicate}"
    );

    let names = load_error(|files, manifest| {
        set_json(files, "features.json", |value| {
            value["pair"]["names"][0] = json!("renamed")
        });
        let digest = sci_ml::config::sha256_hex(&files[0].1);
        set_json(files, "calibration.json", |value| {
            value["features_sha256"] = json!(digest)
        });
        refresh(files, manifest);
    });
    assert!(matches!(names, ModelError::FeaturesInvalid(_)), "{names}");

    let digest = load_error(|files, manifest| {
        set_json(files, "calibration.json", |value| {
            value["features_sha256"] = json!("e".repeat(64));
        });
        refresh(files, manifest);
    });
    assert!(
        matches!(digest, ModelError::CalibrationInvalid(_)),
        "{digest}"
    );
}

#[test]
fn v2_manifest_never_falls_back_to_the_v1_parser() {
    let six = load_error(|files, manifest| {
        files.retain(|(name, _)| name != "span.onnx");
        refresh(files, manifest);
    });
    assert!(matches!(six, ModelError::ManifestInvalid(_)), "{six}");

    let version = load_error(|_, manifest| manifest["ir_version"] = json!("1"));
    assert!(
        matches!(version, ModelError::ManifestInvalid(_)),
        "{version}"
    );

    let unknown = load_error(|_, manifest| manifest["metrics"] = json!({}));
    assert!(
        matches!(unknown, ModelError::ManifestInvalid(_)),
        "{unknown}"
    );

    // A v1 calibration inside a v2 envelope is refused, not reinterpreted.
    let mixed = load_error(|files, manifest| {
        files
            .iter_mut()
            .find(|(n, _)| n == "calibration.json")
            .unwrap()
            .1 = support::calibration_json(true, [1.0, 0.8, 0.3, 0.1], [0.0; 5]).into_bytes();
        refresh(files, manifest);
    });
    assert!(
        matches!(mixed, ModelError::CalibrationInvalid(_)),
        "{mixed}"
    );

    let structural = load_error(|files, manifest| {
        set_json(files, "calibration.json", |value| {
            value["encoder_sha256"] = Value::Null
        });
        refresh(files, manifest);
    });
    assert!(
        matches!(structural, ModelError::CalibrationInvalid(_)),
        "{structural}"
    );
}

#[test]
fn clopper_pearson_upper_bound_matches_its_definition() {
    use sci_ml::v2::clopper_pearson_upper;
    assert_eq!(clopper_pearson_upper(3, 3, 0.05), 1.0);
    assert_eq!(clopper_pearson_upper(0, 0, 0.05), 1.0);
    let zero = clopper_pearson_upper(0, 59, 0.05);
    assert!((zero - (1.0 - 0.05f64.powf(1.0 / 59.0))).abs() < 1e-12);
    for (k, n) in [(1u64, 40u64), (2, 100), (7, 300)] {
        let upper = clopper_pearson_upper(k, n, 0.05);
        let cdf: f64 = (0..=k)
            .map(|i| {
                let ln_choose: f64 = (1..=i).map(|j| ((n - j + 1) as f64 / j as f64).ln()).sum();
                (ln_choose + i as f64 * upper.ln() + (n - i) as f64 * (1.0 - upper).ln()).exp()
            })
            .sum();
        assert!((cdf - 0.05).abs() < 1e-9, "k={k} n={n} cdf={cdf}");
    }
}

#[test]
fn embedding_store_is_keyed_by_source_digest_and_validated() {
    let vector = vec![0.25f32; EMBEDDING_DIM];
    let digest = EmbeddingStore::text_digest("def f():\n    return 1\n");
    let text = format!(
        "{}\n{}\n",
        json!({"format": EMBEDDINGS_FORMAT, "encoder_sha256": "a".repeat(64), "dim": 768}),
        json!({"digest": digest, "embedding": vector}),
    );
    let store = EmbeddingStore::parse(&text).unwrap();
    assert_eq!(store.len(), 1);
    assert_eq!(
        store.get("def f():\n    return 1\n"),
        Some(vector.as_slice())
    );
    assert!(store.get("def g():\n    return 1\n").is_none());

    let short = text.replace(&format!("{vector:?}").replace(' ', ""), "[1.0]");
    assert!(EmbeddingStore::parse(&short).is_err());
    let duplicate = format!("{text}{}\n", json!({"digest": digest, "embedding": vector}));
    assert!(EmbeddingStore::parse(&duplicate).is_err());
    let wrong = text.replace(EMBEDDINGS_FORMAT, "other/1");
    assert!(EmbeddingStore::parse(&wrong).is_err());
}

#[test]
fn numpy_reference_all_raw_graph_outputs() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/ml/v2_valid");
    let model = ModelBundle::load(&root).unwrap();
    let mut data: Value =
        serde_json::from_slice(&std::fs::read(root.join("reference_vectors.json")).unwrap())
            .unwrap();
    for graph in ["project", "pair", "span", "site", "cost"] {
        let cases: Vec<[Vec<Vec<f32>>; 2]> = serde_json::from_value(data[graph].take()).unwrap();
        assert!(cases.len() >= 200);
        let mut max = 0_f32;
        for [inputs, expected] in cases {
            let actual = model.run_v2(graph, &inputs).unwrap();
            assert_eq!(actual.len(), expected.len());
            for (ys, refs) in actual.iter().zip(expected) {
                assert_eq!(ys.len(), refs.len());
                for (y, r) in ys.iter().zip(refs) {
                    let error = (y - r).abs();
                    max = max.max(error);
                    assert!(error <= 1e-5 + 1e-4 * r.abs(), "{graph}: {y} vs {r}");
                }
            }
        }
        eprintln!("{graph} max abs {max:e}");
    }
}

#[test]
fn rejects_wrong_ir_and_inadequate_support() {
    let err = load_error(|files, m| {
        files[2].1[1] = 9;
        refresh(files, m)
    });
    assert!(matches!(err, ModelError::OnnxInvalid(_)));
    let err = load_error(|files, m| {
        set_json(files, "calibration.json", |c| {
            c["routes"]["full-fp32"]["pair"]["n_r0_r3"][1] = json!(18)
        });
        refresh(files, m)
    });
    assert!(matches!(err, ModelError::AuditFailed(_)));
}

#[test]
fn r0_is_never_evaluated_or_counted() {
    let temp = tempfile::tempdir().unwrap();
    let model = ModelBundle::load(&bundle(&temp)).unwrap();
    let mut views = [PairView::zero(); 4];
    let expected = model.predict_pair_views(&views).unwrap();
    views[0].x.fill(f32::NAN);
    views[0].valid.fill(1.);
    assert_eq!(model.predict_pair_views(&views).unwrap(), expected);
    assert_eq!(expected.views[0].p_clone, 0.5);
    assert_eq!(expected.views[0].p_indeterminate, 1.);
    assert!(expected.confidences.windows(2).all(|p| p[0] <= p[1]));
    assert!(
        model
            .predict_pair_views_with_unknowns(&views, 0.11)
            .unwrap()
            .abstained
    );
}

#[test]
fn aggregate_contradictions_and_withdrawals_are_conservative() {
    let t = tempfile::tempdir().unwrap();
    let m = ModelBundle::load(&bundle(&t)).unwrap();
    let policy = &m.calibration_v2().unwrap().route().span;
    let vote = |rows: &[[f32; 2]], prev| policy.aggregate(rows, prev, true, 1., false);
    let pos = [9., -9.];
    let neg = [-9., -9.];
    let unknown = vote(&[], None);
    assert_eq!(unknown.labels, 3);
    assert_eq!(vote(&[pos, neg], None).decision, None);
    assert_eq!(vote(&[pos, pos, pos], None).decision, Some(true));
    assert_eq!(vote(&[neg, neg], None).decision, Some(false));
    assert_eq!(vote(&[pos], Some(unknown)).decision, None);
}

#[test]
fn resolution_views_mask_the_removable_fact_groups() {
    let (pair, span, modalities) = sci_ml::v2::view_drop(3);
    assert!(pair.is_empty() && span.is_empty() && modalities.is_empty());
    let names = sci_ml::v2::pair_names();
    let (pair, span, modalities) = sci_ml::v2::view_drop(2);
    assert_eq!(pair.len(), 11);
    assert!(pair.iter().all(|&i| names[i].contains("types")));
    assert!(span.is_empty());
    assert_eq!(modalities, [6]);
    let (pair, span, modalities) = sci_ml::v2::view_drop(1);
    assert_eq!(pair.len(), 30);
    assert_eq!(span, [8, 9]);
    assert_eq!(modalities, [6, 7]);
}

#[test]
fn served_cascade_is_the_vote_over_three_masked_views() {
    let temp = tempfile::tempdir().unwrap();
    let model = ModelBundle::load(&bundle(&temp)).unwrap();
    let full = PairView::new([0.2; FEATURE_DIM], [1.0; FEATURE_DIM], [1.0; MODALITY_DIM]);
    let (span, span_valid) = ([0.3; sci_ml::v2::SPAN_DIM], [1.0; sci_ml::v2::SPAN_DIM]);
    let served = model.decide_views(&full, &span, &span_valid).unwrap();
    let route = model.calibration_v2().unwrap().route();
    let mut logits = Vec::new();
    for level in 1..=3 {
        let (drop_pair, _, drop_modalities) = sci_ml::v2::view_drop(level);
        let mut view = full;
        for i in drop_pair {
            view.x[i] = 0.;
            view.valid[i] = 0.;
        }
        for i in drop_modalities {
            view.modalities[i] = 0.;
        }
        logits.push(model.predict_pair(&view).unwrap().logits);
    }
    let vote = route.pair.aggregate(&logits, None, true, 1., false);
    assert_eq!(served.pair.p, vote.probability as f32);
    assert_eq!(served.pair.decision, vote.decision);
    assert_eq!(served.pair.reason.is_some(), vote.decision.is_none());
    assert_eq!(served.span.reason.is_some(), served.span.decision.is_none());
    assert_eq!(served.pair_view.logits, logits[2]);
    assert!(!served.factorizable || served.span.decision == Some(true));
}
