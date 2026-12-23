use sci_core::{Engine, Tool};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

fn git(root: &Path, args: &[&str]) -> String {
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
    assert!(
        output.status.success(),
        "git {:?}: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

struct Repo {
    _dir: tempfile::TempDir,
    engine: Engine,
    snapshot: String,
}

fn repo() -> Repo {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    std::fs::write(
        root.join("sample.py"),
        "def build(n, chunk):\n    s = \"\"\n    for i in range(n):\n        s += chunk\n    return s\n\n\ndef build_same(n, chunk):\n    s = \"\"\n    for i in range(n):\n        s += chunk\n    return s\n",
    )
    .unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "sample"]);
    let head = git(root, &["rev-parse", "HEAD"]);
    let engine = Engine::new(root).unwrap();
    let indexed = engine
        .execute(Tool::IndexRepository, json!({"repo": "app", "head": head}))
        .unwrap();
    assert_eq!(indexed.json["verdict"], "PASS", "{}", indexed.json);
    let snapshot = indexed.json["snapshot_id"].as_str().unwrap().to_owned();
    Repo {
        _dir: dir,
        engine,
        snapshot,
    }
}

fn chunk(repo: &Repo, file: &str, name: &str) -> Value {
    let source = std::fs::read_to_string(repo._dir.path().join(file)).expect("fixture source");
    let mut frontend = sci_frontend_py::PythonFrontend::new();
    let parsed = frontend.parse(file, source);
    let root = parsed.tree().root_node();
    let mut cursor = root.walk();
    let function = root
        .named_children(&mut cursor)
        .find(|child| {
            child.kind() == "function_definition"
                && child
                    .child_by_field_name("name")
                    .is_some_and(|node| &parsed.source()[node.byte_range()] == name)
        })
        .unwrap_or_else(|| panic!("function {name} in {file}"));
    json!({
        "path": file,
        "start_byte": function.start_byte(),
        "end_byte": function.end_byte(),
    })
}

fn call(repo: &Repo, tool: Tool, input: Value) -> Value {
    let mut input = input;
    input["repo"] = json!("app");
    input["snapshot_id"] = json!(repo.snapshot);
    repo.engine
        .execute(tool, input)
        .unwrap_or_else(|error| panic!("{tool:?}: {error}"))
        .json
}

#[test]
fn ml_adapter_is_graceful_absent_and_enriched_when_bundle_is_valid() {
    let repo = repo();
    let left = json!({"function_id": "sample.py::build#0"});
    let left_chunk = chunk(&repo, "sample.py", "build");
    let right_chunk = chunk(&repo, "sample.py", "build_same");

    std::env::remove_var("SCI_MODEL_DIR");
    let chunks = call(
        &repo,
        Tool::CompareChunks,
        json!({"left": left_chunk, "right": right_chunk}),
    );
    assert_eq!(chunks["data"]["ml_available"], false, "{chunks}");
    assert_eq!(chunks["data"]["ml"]["available"], false);
    assert!(chunks["data"]["semantic_status"].is_string());
    let cost = call(&repo, Tool::EstimateResourceCost, json!({"target": left}));
    assert_eq!(cost["data"]["ml_available"], false, "{cost}");
    assert!(cost["data"]["cpu"].is_object());
    let scan = call(&repo, Tool::ScanRepo, json!({}));
    assert_eq!(scan["data"]["ml_available"], false, "{scan}");
    assert!(scan["optimization_hotspots"].is_array());

    let fixture =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/ml/valid");
    std::env::set_var("SCI_MODEL_DIR", &fixture);
    let chunks = call(
        &repo,
        Tool::CompareChunks,
        json!({"left": left_chunk, "right": right_chunk}),
    );
    assert_eq!(chunks["data"]["ml_available"], true, "{chunks}");
    assert_eq!(chunks["data"]["ml"]["model_name"], "sci-test-v1");
    assert!(chunks["data"]["ml"]["prediction"].is_object());
    let cost = call(&repo, Tool::EstimateResourceCost, json!({"target": left}));
    assert_eq!(cost["data"]["ml_available"], true, "{cost}");
    assert_eq!(cost["data"]["ml"]["cost"]["verdict"], "UNKNOWN");
    assert!(cost["data"]["ml"]["opaque_dominant"].is_boolean());
    let scan = call(&repo, Tool::ScanRepo, json!({}));
    assert_eq!(scan["data"]["ml_available"], true, "{scan}");
    assert_eq!(scan["data"]["ml"]["model_name"], "sci-test-v1");
    assert!(scan["data"]["ml"]["cost_models"].is_array());
    std::env::remove_var("SCI_MODEL_DIR");
}
