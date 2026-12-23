//! What a repository meets after its first index: commits, a policy file
//! written since, a re-index. None of them may send a call back to reading
//! every file, and all of them must answer what a fresh index answers.

use sci_core::{Engine, Tool};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_AUTHOR_NAME", "SCI")
        .env("GIT_AUTHOR_EMAIL", "sci@example.test")
        .env("GIT_COMMITTER_NAME", "SCI")
        .env("GIT_COMMITTER_EMAIL", "sci@example.test")
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {:?}: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

const TOTALS: &str = "def total_price(items, rate):
    total = 0
    for item in items:
        if item.active:
            total += item.price * item.quantity
    return total * (1 + rate)
";

const MEDIAN: &str = "def median(values):
    ordered = sorted(values)
    middle = len(ordered) // 2
    if len(ordered) % 2:
        return ordered[middle]
    return (ordered[middle - 1] + ordered[middle]) / 2
";

fn repository() -> (tempfile::TempDir, Engine) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("totals.py"), TOTALS).unwrap();
    git(dir.path(), &["init", "-q"]);
    git(dir.path(), &["config", "commit.gpgsign", "false"]);
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-qm", "base"]);
    let engine = Engine::new(dir.path()).unwrap();
    (dir, engine)
}

fn call(engine: &Engine, tool: Tool, input: Value) -> Value {
    engine.execute(tool, input).unwrap().json
}

/// The functions a search lists, each with its score.
fn found(answer: &Value) -> Vec<String> {
    answer["similar_candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|candidate| format!("{} {}", candidate["id"], candidate["score"]))
        .collect()
}

fn search(engine: &Engine, source: &str) -> Value {
    call(
        engine,
        Tool::FindExistingImplementation,
        json!({"repo": ".", "query": {"source": source, "language": "python"}}),
    )
}

#[test]
fn calls_after_a_commit_answer_from_the_last_index() {
    let (dir, engine) = repository();
    let first = engine.index(Some(0), None).unwrap().json;
    assert_eq!(first["verdict"], "PASS", "{first}");
    assert_eq!(first["cache_state"], "MISS", "{first}");
    assert_eq!(first["data"]["indexed_functions"], 1, "{first}");

    // A commit the index has not seen, then an edit on top of it.
    std::fs::write(dir.path().join("stats.py"), MEDIAN).unwrap();
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-qm", "median"]);

    let old = search(&engine, TOTALS);
    assert_eq!(old["verdict"], "PASS", "{old}");
    assert!(found(&old).iter().any(|c| c.contains("totals.py")), "{old}");
    let new = search(&engine, MEDIAN);
    assert!(found(&new).iter().any(|c| c.contains("stats.py")), "{new}");

    let check = call(
        &engine,
        Tool::CheckDiff,
        json!({"repo": ".", "base": "HEAD~1", "head": "HEAD"}),
    );
    assert_ne!(check["verdict"], "UNKNOWN", "{check}");
    let check = call(
        &engine,
        Tool::CheckDiff,
        json!({"repo": ".", "base": "HEAD", "head": "WORKTREE"}),
    );
    assert_eq!(check["verdict"], "PASS", "{check}");

    // Indexing the new commit reads only the file the last index lacks.
    let second = call(
        &engine,
        Tool::IndexRepository,
        json!({"repo": ".", "head": "HEAD"}),
    );
    assert_eq!(second["verdict"], "PASS", "{second}");
    assert_eq!(second["cache_state"], "PARTIAL", "{second}");
    assert_eq!(second["data"]["indexed_functions"], 2, "{second}");
    assert_eq!(second["data"]["indexed_files"], 2, "{second}");
}

#[test]
fn a_policy_written_after_the_index_still_answers_from_it() {
    let (dir, engine) = repository();
    let first = engine.index(Some(0), None).unwrap().json;
    assert_eq!(first["verdict"], "PASS", "{first}");

    // Another selection of files than the one the index was built under.
    std::fs::write(
        dir.path().join(".sci-gate.toml"),
        "version = 1\ninclude = [\"**/*.py\"]\nexclude = [\"**/build/**\"]\n",
    )
    .unwrap();
    // Until the file is committed a check says so, and says nothing else.
    let check = call(
        &engine,
        Tool::CheckDiff,
        json!({"repo": ".", "base": "HEAD", "head": "WORKTREE"}),
    );
    assert_eq!(check["verdict"], "WARN", "{check}");
    assert_eq!(check["data"]["policy_changed"], true, "{check}");
    let message = check["reason"]["message"].as_str().unwrap();
    assert!(message.contains(".sci-gate.toml"), "{check}");
    let advice = check["recommendation"].as_str().unwrap();
    assert!(advice.starts_with("Commit .sci-gate.toml"), "{check}");
    std::fs::write(dir.path().join("stats.py"), MEDIAN).unwrap();

    let old = search(&engine, TOTALS);
    assert_eq!(old["verdict"], "PASS", "{old}");
    assert!(found(&old).iter().any(|c| c.contains("totals.py")), "{old}");
    let new = search(&engine, MEDIAN);
    assert!(found(&new).iter().any(|c| c.contains("stats.py")), "{new}");

    // What a fresh index of the same tree answers.
    let fresh = engine.index(Some(0), None).unwrap().json;
    assert_eq!(fresh["verdict"], "PASS", "{fresh}");
    assert_eq!(fresh["data"]["indexed_functions"], 2, "{fresh}");
    let indexed = search(&engine, TOTALS);
    assert_eq!(indexed["cache_state"], "HIT", "{indexed}");
    assert_eq!(found(&indexed), found(&old));
}
