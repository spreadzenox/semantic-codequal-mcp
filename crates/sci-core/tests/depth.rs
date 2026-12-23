//! The `depth` dial: which models a request uses, how it falls back, and what
//! the answer says about it.

#[path = "../../sci-ml/tests/support/mod.rs"]
mod support;

use sci_core::ml::runtime::{Runtime, DEPTH_ENV};
use sci_core::{Engine, Tool};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_AUTHOR_NAME", "SCI fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.test")
        .env("GIT_COMMITTER_NAME", "SCI fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.test")
        .env("GIT_AUTHOR_DATE", "2024-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2024-01-01T00:00:00Z")
        .output()
        .expect("git");
    assert!(output.status.success(), "git {args:?}");
}

/// Two rewritten copies: same external vocabulary, different structure.
const LIBRARY: &str = "def normalize_rows(rows, limit):
    out = []
    for row in sorted(rows, key=len):
        if isinstance(row, (list, tuple)) and len(row) > limit:
            out.append(tuple(row[:limit]))
        elif isinstance(row, str):
            out.append((row.strip(),))
    return out


def clip_records(records, cap):
    kept = []
    for record in sorted(records, key=len):
        if isinstance(record, (list, tuple)) and len(record) > cap:
            kept.append(tuple(record[:cap]))
        else:
            kept.append(tuple(record))
    kept.reverse()
    return kept
";

fn embedding(seed: f32) -> Vec<f32> {
    (0..768).map(|i| ((i as f32 + 1.0) * seed).sin()).collect()
}

fn span(name: &str) -> (usize, usize) {
    let start = LIBRARY.find(&format!("def {name}(")).expect(name);
    let end = LIBRARY[start..]
        .find("\n\n\n")
        .map_or(LIBRARY.trim_end().len(), |offset| start + offset);
    (start, end)
}

fn compare(engine: &Engine, depth: Option<u8>) -> Value {
    let (left, right) = (span("normalize_rows"), span("clip_records"));
    let mut input = json!({
        "repo": ".",
        "left": {"path": "pkg/lib.py", "start_byte": left.0, "end_byte": left.1},
        "right": {"path": "pkg/lib.py", "start_byte": right.0, "end_byte": right.1},
    });
    if let Some(depth) = depth {
        input["depth"] = json!(depth);
    }
    engine.execute(Tool::CompareChunks, input).unwrap().json["data"]["ml"].clone()
}

/// One test: the cases share process-wide environment variables.
#[test]
fn depth_selects_the_models_and_reports_what_ran() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    std::fs::create_dir_all(root.join("pkg")).unwrap();
    std::fs::write(root.join("pkg/lib.py"), LIBRARY).unwrap();
    git(&root, &["init", "-q"]);
    git(&root, &["config", "commit.gpgsign", "false"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "fixture"]);
    let engine = Engine::new(&root).unwrap();

    let models = dir.path().join("models");
    support::v2::write_structural(&models.join("structural"), true);
    support::v2::write_valid(&models.join("full"), true);
    let store = dir.path().join("embeddings.jsonl");
    let mut lines = vec![json!({"format": sci_ml::EMBEDDINGS_FORMAT,
        "encoder_sha256": "a".repeat(64), "dim": 768})
    .to_string()];
    for (name, seed) in [("normalize_rows", 0.37), ("clip_records", 0.41)] {
        let (start, end) = span(name);
        lines.push(
            json!({"digest": sci_ml::EmbeddingStore::text_digest(&LIBRARY[start..end]),
                "embedding": embedding(seed)})
            .to_string(),
        );
    }
    std::fs::write(&store, lines.join("\n") + "\n").unwrap();
    std::env::remove_var("SCI_EMBEDDINGS");
    std::env::remove_var(DEPTH_ENV);

    // Resolution without an engine: layout, default, fallback and policy cap.
    let resolve = |depth, cap| Runtime::resolve_in(Some(&models), depth, cap, None);
    let default = resolve(None, 2);
    assert_eq!((default.requested, default.depth), (1, 1));
    assert_eq!(default.status.route.as_deref(), Some("structural-fp32"));
    let fallback = resolve(Some(2), 2);
    assert_eq!((fallback.requested, fallback.depth), (2, 1));
    assert!(
        fallback.note.as_deref().unwrap().contains("depth 2"),
        "{:?}",
        fallback.note
    );
    let off = resolve(Some(0), 2);
    assert!(off.bundle.is_none() && off.depth == 0 && off.note.is_none());
    let capped = resolve(Some(2), 0);
    assert!(capped.bundle.is_none() && capped.requested == 0);
    assert!(capped
        .status
        .reason
        .as_deref()
        .unwrap()
        .contains("max_depth"));
    let missing = Runtime::resolve_in(Some(&dir.path().join("absent")), Some(1), 2, None);
    assert!(missing.bundle.is_none() && missing.depth == 0 && missing.note.is_some());
    let unset = Runtime::resolve_in(None, None, 2, None);
    assert_eq!((unset.requested, unset.depth), (0, 0));

    // One bundle at the root keeps the historical behaviour.
    let single = Runtime::resolve_in(Some(&models.join("structural")), None, 2, None);
    assert_eq!((single.requested, single.depth), (1, 1));
    let single_full = Runtime::resolve_in(Some(&models.join("full")), None, 2, None);
    assert_eq!((single_full.requested, single_full.depth), (2, 2));
    assert!(single_full.vectors.is_none() && single_full.bundle.is_some());
    assert!(single_full
        .note
        .as_deref()
        .unwrap()
        .contains("SCI_EMBEDDINGS"));

    // Through the engine: every answer says what was asked and what ran.
    std::env::set_var("SCI_MODEL_DIR", &models);
    let one = compare(&engine, None);
    assert_eq!(
        one["depth"],
        json!({"requested": 1, "effective": 1}),
        "{one}"
    );
    assert_eq!(one["route"], "structural-fp32", "{one}");
    assert!(one["p_duplicate"].is_number(), "{one}");

    let zero = compare(&engine, Some(0));
    assert_eq!(
        zero["depth"],
        json!({"requested": 0, "effective": 0}),
        "{zero}"
    );
    assert_eq!(zero["available"], false, "{zero}");
    assert_eq!(zero["abstained"], true, "{zero}");

    let two = compare(&engine, Some(2));
    assert_eq!(two["depth"]["requested"], 2, "{two}");
    assert_eq!(two["depth"]["effective"], 1, "{two}");
    assert!(
        two["depth"]["note"]
            .as_str()
            .unwrap()
            .contains("SCI_EMBEDDINGS"),
        "{two}"
    );
    assert_eq!(two["route"], "structural-fp32", "{two}");

    std::env::set_var("SCI_EMBEDDINGS", &store);
    let deep = compare(&engine, Some(2));
    assert_eq!(
        deep["depth"],
        json!({"requested": 2, "effective": 2, "vectors": "store"}),
        "{deep}"
    );
    assert_eq!(deep["route"], "full-fp32", "{deep}");
    assert!(deep["p_duplicate"].is_number(), "{deep}");

    // SCI_DEPTH is the default; the argument wins; the policy caps both.
    std::env::set_var(DEPTH_ENV, "2");
    assert_eq!(compare(&engine, None)["depth"]["effective"], 2);
    assert_eq!(compare(&engine, Some(1))["depth"]["effective"], 1);
    std::fs::write(root.join(".sci-gate.toml"), "version = 1\nmax_depth = 1\n").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "policy"]);
    let capped = compare(&engine, Some(2));
    assert_eq!(capped["depth"]["requested"], 1, "{capped}");
    assert_eq!(capped["depth"]["effective"], 1, "{capped}");
    std::env::remove_var(DEPTH_ENV);

    // Discovery answers with a list and its accounting, never with a verdict.
    let found = engine
        .execute(Tool::FindDuplicates, json!({"repo": ".", "depth": 1}))
        .unwrap()
        .json;
    let ml = &found["data"]["ml"];
    assert!(ml["probable_duplicates"].is_array(), "{found}");
    let summary = &ml["probable_duplicates_summary"];
    assert_eq!(summary["functions"], 2, "{found}");
    assert_eq!(summary["candidate_pairs"], 1, "{found}");
    assert_eq!(summary["scored_pairs"], 1, "{found}");
    assert_eq!(summary["complete"], true, "{found}");
    for pair in ml["probable_duplicates"].as_array().unwrap() {
        assert_eq!(pair["proof_level"], "P1_HEURISTIC");
        assert!(pair["p_duplicate"].as_f64().unwrap() >= 0.5 || pair["is_duplicate"] == true);
    }
    let plain = engine
        .execute(Tool::FindDuplicates, json!({"repo": ".", "depth": 0}))
        .unwrap()
        .json;
    assert!(
        plain["data"]["ml"]["probable_duplicates"].is_null(),
        "{plain}"
    );
    assert_eq!(plain["data"]["findings"], found["data"]["findings"]);

    // An unknown depth is an invocation error, not a silent default.
    assert!(engine
        .execute(Tool::FindDuplicates, json!({"repo": ".", "depth": 3}))
        .is_err());
    assert!(engine
        .execute(
            Tool::ProveEquivalence,
            json!({"repo": ".", "depth": 1,
            "left": {"function_id": "x"}, "right": {"function_id": "y"}})
        )
        .is_err());
    std::env::remove_var("SCI_EMBEDDINGS");
    std::env::remove_var("SCI_MODEL_DIR");
}
