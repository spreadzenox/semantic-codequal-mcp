use sci_core::{Engine, Tool};
use serde_json::json;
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

#[test]
fn prove_equivalence_uses_egraph_before_z3_for_pure_exact_constants() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    std::fs::write(
        root.join("constants.py"),
        "def left():\n    return 1\n\ndef right():\n    return 1\n",
    )
    .unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "constants"]);
    let head = git(root, &["rev-parse", "HEAD"]);
    let engine = Engine::new(root).unwrap();
    let indexed = engine
        .execute(Tool::IndexRepository, json!({"repo": "app", "head": head}))
        .unwrap();
    assert_eq!(indexed.json["verdict"], "PASS", "{}", indexed.json);
    let snapshot = indexed.json["snapshot_id"].as_str().unwrap();
    let output = engine
        .execute(
            Tool::ProveEquivalence,
            json!({
                "repo": "app",
                "snapshot_id": snapshot,
                "left": {"function_id": "constants.py::left#0"},
                "right": {"function_id": "constants.py::right#0"}
            }),
        )
        .unwrap()
        .json;
    assert_eq!(output["data"]["relation"], "equal", "{output}");
    assert_eq!(output["data"]["backend"], "egraph", "{output}");
    assert_eq!(output["proof_level"], "P3_CONDITIONAL", "{output}");
    assert_eq!(output["assumptions"], json!(["pure exact int"]));
    assert_eq!(output["verdict"], "PASS", "{output}");
}
