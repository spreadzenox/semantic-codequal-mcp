//! G3 in `find_existing_implementation`: a certified bundle (`project.onnx`)
//! plus an embedding store for its pinned encoder adds vector-only
//! candidates; any missing or uncertified piece leaves the deterministic
//! result unchanged.

#[path = "../../sci-ml/tests/support/mod.rs"]
mod support;

use sci_core::{Engine, Tool};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

/// The tests below drive the engine through process-wide environment
/// variables: they must not interleave.
static ENVIRONMENT: std::sync::Mutex<()> = std::sync::Mutex::new(());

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

const LIBRARY: &str = "def checksum(blob):\n    acc = 7\n    for byte in blob:\n        acc = (acc * 31 + byte) % 65521\n    return acc\n\n\ndef greet(name):\n    return \"hello \" + name.title()\n";
/// Same intent as `checksum`, no shared structure or vocabulary.
const DRAFT: &str = "def fold_hash(data):\n    import zlib\n    return zlib.adler32(bytes(data))\n";

fn function_text<'a>(source: &'a str, name: &str) -> &'a str {
    let start = source.find(&format!("def {name}(")).expect(name);
    let end = source[start..]
        .find("\n\n\n")
        .map_or(source.trim_end().len(), |offset| start + offset);
    &source[start..end]
}

fn embedding(seed: f32) -> Vec<f32> {
    (0..768).map(|i| ((i as f32 + 1.0) * seed).sin()).collect()
}

fn store(path: &Path, encoder: &str, records: &[(&str, Vec<f32>)]) {
    let mut lines = vec![
        json!({"format": sci_ml::EMBEDDINGS_FORMAT, "encoder_sha256": encoder, "dim": 768})
            .to_string(),
    ];
    for (text, vector) in records {
        lines.push(
            json!({"digest": sci_ml::EmbeddingStore::text_digest(text), "embedding": vector})
                .to_string(),
        );
    }
    std::fs::write(path, lines.join("\n") + "\n").unwrap();
}

fn lookup(engine: &Engine, snapshot: &str) -> Value {
    engine
        .execute(
            Tool::FindExistingImplementation,
            json!({"repo": ".", "snapshot_id": snapshot, "limit": 5,
                   "query": {"source": DRAFT, "language": "python"}}),
        )
        .unwrap_or_else(|error| panic!("lookup: {error}"))
        .json
}

fn names(output: &Value) -> Vec<(String, Option<String>)> {
    output["similar_candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .map(|candidate| {
            (
                candidate["name"].as_str().unwrap().to_owned(),
                candidate["evidence"].as_str().map(str::to_owned),
            )
        })
        .collect()
}

#[test]
fn g3_adds_vector_candidates_only_with_a_certified_bundle_and_store() {
    let _environment = ENVIRONMENT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    std::fs::create_dir_all(root.join("pkg")).unwrap();
    std::fs::write(root.join("pkg/lib.py"), LIBRARY).unwrap();
    git(&root, &["init", "-q"]);
    git(&root, &["config", "commit.gpgsign", "false"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "fixture"]);
    let engine = Engine::new(&root).unwrap();
    let indexed = engine
        .execute(Tool::IndexRepository, json!({"repo": ".", "head": "HEAD"}))
        .unwrap();
    let snapshot = indexed.json["snapshot_id"].as_str().unwrap().to_owned();

    let certified = dir.path().join("certified");
    support::v2::write_valid(&certified, true);
    let uncertified = dir.path().join("uncertified");
    support::v2::write_valid(&uncertified, false);
    let embeddings = dir.path().join("embeddings.jsonl");
    let shared = embedding(0.37);
    store(
        &embeddings,
        &"a".repeat(64),
        &[
            (function_text(DRAFT, "fold_hash"), shared.clone()),
            (function_text(LIBRARY, "checksum"), shared),
        ],
    );
    let foreign = dir.path().join("foreign.jsonl");
    store(
        &foreign,
        &"d".repeat(64),
        &[(function_text(DRAFT, "fold_hash"), embedding(0.37))],
    );

    // Deterministic baseline: no bundle.
    std::env::remove_var("SCI_MODEL_DIR");
    std::env::set_var("SCI_EMBEDDINGS", &embeddings);
    let baseline = lookup(&engine, &snapshot);
    assert_eq!(baseline["data"]["g3"]["available"], false, "{baseline}");
    assert!(
        names(&baseline).iter().all(|(name, _)| name != "checksum"),
        "{baseline}"
    );

    // Certified v2 bundle + store for its pinned encoder: G3 hit.
    std::env::set_var("SCI_MODEL_DIR", &certified);
    let enriched = lookup(&engine, &snapshot);
    let g3 = &enriched["data"]["g3"];
    assert_eq!(g3["available"], true, "{enriched}");
    assert_eq!(g3["abi"], "abi-v2", "{enriched}");
    assert_eq!(g3["indexed_vectors"], 1, "{enriched}");
    assert_eq!(g3["hits"], 1, "{enriched}");
    assert!(
        names(&enriched).contains(&("checksum".into(), Some("G3_VECTOR".into()))),
        "{enriched}"
    );
    // Every deterministic candidate is kept.
    for candidate in names(&baseline) {
        assert!(names(&enriched).contains(&candidate), "{enriched}");
    }
    assert_eq!(enriched["proof_level"], "P1_HEURISTIC");

    // Fail closed: a negative audit, another encoder, or no store.
    let unchanged = |output: &Value, reason: &str| {
        assert_eq!(output["data"]["g3"]["available"], false, "{output}");
        assert!(
            output["data"]["g3"]["reason"]
                .as_str()
                .is_some_and(|text| text.contains(reason)),
            "{output}"
        );
        assert_eq!(names(output), names(&baseline), "{output}");
    };
    std::env::set_var("SCI_MODEL_DIR", &uncertified);
    unchanged(&lookup(&engine, &snapshot), "");
    std::env::set_var("SCI_MODEL_DIR", &certified);
    std::env::set_var("SCI_EMBEDDINGS", &foreign);
    unchanged(&lookup(&engine, &snapshot), "another encoder");
    std::env::remove_var("SCI_EMBEDDINGS");
    unchanged(&lookup(&engine, &snapshot), "SCI_EMBEDDINGS");
    std::env::remove_var("SCI_MODEL_DIR");
}

#[test]
fn full_route_requires_matching_vectors_for_both_heads_and_costs() {
    let _environment = ENVIRONMENT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("lib.py"), LIBRARY).unwrap();
    git(&root, &["init", "-q"]);
    git(&root, &["add", "."]);
    let engine = Engine::new(&root).unwrap();
    let model = dir.path().join("v2");
    support::v2::write_valid(&model, true);
    let path = dir.path().join("vectors.jsonl");
    let left = function_text(LIBRARY, "checksum");
    let right = function_text(LIBRARY, "greet");
    let chunk = |text: &str| {
        let start = LIBRARY.find(text).unwrap();
        json!({"path":"lib.py","start_byte":start,"end_byte":start+text.len()})
    };
    let run = || {
        [
            (
                Tool::CompareChunks,
                json!({"repo":".","left":chunk(left),"right":chunk(right)}),
            ),
            (
                Tool::EstimateResourceCost,
                json!({"repo":".","target":chunk(left)}),
            ),
            (Tool::ScanRepo, json!({"repo":"."})),
        ]
        .map(|(tool, input)| engine.execute(tool, input).unwrap().json["data"]["ml"].clone())
    };
    let unavailable = |reason: &str| {
        for ml in run() {
            assert_eq!(ml["ml_available"], false, "{ml}");
            assert_eq!(ml["abstained"], true, "{ml}");
            assert!(ml["reason"].as_str().unwrap().contains(reason), "{ml}");
            assert!(
                ml["cost"].is_null() && ml["cost_models"].is_null() && ml["span_rank"].is_null()
            );
        }
    };
    std::env::set_var("SCI_MODEL_DIR", &model);
    std::env::remove_var("SCI_EMBEDDINGS");
    unavailable("SCI_EMBEDDINGS");
    std::env::set_var("SCI_EMBEDDINGS", &path);
    unavailable("SCI_EMBEDDINGS");
    store(&path, &"b".repeat(64), &[(left, embedding(0.7))]);
    unavailable("another encoder");
    store(&path, &"a".repeat(64), &[(right, embedding(0.3))]);
    unavailable("stored embedding");
    store(
        &path,
        &"a".repeat(64),
        &[(left, embedding(0.7)), (right, embedding(0.3))],
    );
    let [pair, cost, scan] = run();
    for ml in [&pair, &cost, &scan] {
        assert_eq!(ml["ml_available"], true, "{ml}");
    }
    for key in [
        "span_rank",
        "p_local",
        "p_factorizable",
        "span_p_indeterminate",
        "p_clone",
        "p_indeterminate",
        "confidence",
    ] {
        assert!(pair[key].is_number(), "{pair}");
    }
    assert_eq!(pair["abstained"], true);
    assert!(pair["is_duplicate"].is_null() && pair["similarity_pct"].is_null());
    assert!(cost["cost"].is_object());
    assert_eq!(scan["cost_models"].as_array().unwrap().len(), 2);
    support::v2::write_valid(&model, false);
    unavailable("audit_passed");
    std::env::remove_var("SCI_MODEL_DIR");
    std::env::remove_var("SCI_EMBEDDINGS");
}

#[test]
fn store_uses_pinned_window_offsets_and_prefers_exact_text() {
    let text = "aβ".repeat(80);
    let mut offsets: Vec<_> = text.char_indices().map(|(i, _)| i).collect();
    offsets.push(text.len());
    let digest = sci_ml::EmbeddingStore::text_digest;
    let header = json!({"format":sci_ml::EMBEDDINGS_FORMAT,"encoder_sha256":"a".repeat(64),"dim":768,"token_boundaries":{(digest(&text)):offsets}});
    let record = |s: &str| json!({"digest":digest(s),"embedding":embedding(0.3)});
    let records = format!(
        "{header}\n{}\n{}",
        record(&text[..offsets[128]]),
        record(&text[offsets[96]..])
    );
    assert_eq!(
        sci_ml::EmbeddingStore::parse(&records)
            .unwrap()
            .windows(&text)
            .len(),
        2
    );
    let exact = format!("{records}\n{}", record(&text));
    assert_eq!(
        sci_ml::EmbeddingStore::parse(&exact)
            .unwrap()
            .windows(&text)
            .len(),
        1
    );
}
