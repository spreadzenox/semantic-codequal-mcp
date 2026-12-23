//! Regressions for the duplicate-report noise measured on real OSS
//! repositories (`docs/research/oss-hardening-report.md`), for draft lookup
//! recall, and for `scope.paths` globs with `"repo": "."`.

use sci_core::{Engine, Tool};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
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
    assert!(
        output.status.success(),
        "git {:?}: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

struct Repo {
    _dir: tempfile::TempDir,
    engine: Engine,
    snapshot: String,
}

const TEST_FILE: &str = "def test_one():\n    total = 0\n    for i in range(10):\n        total += i * 2 + 1\n    return total\n\n\ndef test_two():\n    total = 0\n    for i in range(10):\n        total += i * 2 + 1\n    return total\n";

/// `src/pkg/` holds the `fixtures/oss_noise` sources; `tests/` holds one
/// obvious repeat that only an unscoped search may report.
fn repo() -> Repo {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/oss_noise");
    std::fs::create_dir_all(root.join("src/pkg")).unwrap();
    std::fs::create_dir_all(root.join("tests")).unwrap();
    for name in ["encoding.py", "exc.py", "agent_b64.py", "report.py"] {
        std::fs::copy(fixtures.join(name), root.join("src/pkg").join(name)).unwrap();
    }
    std::fs::write(root.join("tests/test_totals.py"), TEST_FILE).unwrap();
    git(root, &["init", "-q"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "fixture"]);
    let engine = Engine::new(root).unwrap();
    let indexed = engine
        .execute(Tool::IndexRepository, json!({"repo": ".", "head": "HEAD"}))
        .unwrap();
    assert_eq!(indexed.json["verdict"], "PASS", "{}", indexed.json);
    let snapshot = indexed.json["snapshot_id"].as_str().unwrap().to_owned();
    Repo {
        _dir: dir,
        engine,
        snapshot,
    }
}

fn call(repo: &Repo, tool: Tool, mut input: Value) -> Value {
    input["repo"] = json!(".");
    input["snapshot_id"] = json!(repo.snapshot);
    repo.engine
        .execute(tool, input)
        .unwrap_or_else(|error| panic!("{tool:?}: {error}"))
        .json
}

/// Each reported duplicate as its pair of (file name, source text).
fn pairs(repo: &Repo, findings: &Value) -> Vec<[(String, String); 2]> {
    findings
        .as_array()
        .expect("findings")
        .iter()
        .filter(|finding| finding["rule_id"] == "duplicate_regression")
        .map(|finding| {
            let locations = finding["locations"].as_array().expect("locations");
            assert_eq!(locations.len(), 2, "{finding}");
            let side = |location: &Value| {
                let path = location["path"].as_str().unwrap();
                let source = std::fs::read(repo._dir.path().join(path)).unwrap();
                let start = location["start_byte"].as_u64().unwrap() as usize;
                let end = location["end_byte"].as_u64().unwrap() as usize;
                (
                    path.to_owned(),
                    String::from_utf8(source[start..end].to_vec()).unwrap(),
                )
            };
            [side(&locations[0]), side(&locations[1])]
        })
        .collect()
}

fn files(pairs: &[[(String, String); 2]]) -> BTreeSet<(String, String)> {
    pairs
        .iter()
        .map(|[left, right]| (left.0.clone(), right.0.clone()))
        .collect()
}

fn assert_signal_without_noise(pairs: &[[(String, String); 2]]) {
    let files = files(pairs);
    // The agent's renamed copy of `base64_encode` is detected across files.
    assert!(
        pairs.iter().any(|[left, right]| {
            left.0 == "src/pkg/agent_b64.py"
                && right.0 == "src/pkg/encoding.py"
                && left.1.contains("urlsafe_b64encode")
                && right.1.contains("urlsafe_b64encode")
        }),
        "{pairs:#?}"
    );
    // The two non-trivial loops of `summarize` are a factorable repeat.
    assert!(
        pairs.iter().any(|[left, right]| {
            left.0 == "src/pkg/report.py"
                && right.0 == "src/pkg/report.py"
                && left.1.contains("for order in orders")
                && right.1.contains("for refund in refunds")
        }),
        "{pairs:#?}"
    );
    // `base64_encode` vs `int_to_bytes`: same skeleton, different library
    // symbols and constants.
    assert!(
        !files.contains(&("src/pkg/encoding.py".into(), "src/pkg/encoding.py".into())),
        "{pairs:#?}"
    );
    // `super().__init__(...)` + `self.x = x` constructors are boilerplate.
    assert!(
        !pairs
            .iter()
            .flatten()
            .any(|(path, _)| path == "src/pkg/exc.py"),
        "{pairs:#?}"
    );
}

#[test]
fn find_duplicates_and_scan_repo_report_copies_but_not_oss_noise() {
    let repo = repo();
    let duplicates = call(&repo, Tool::FindDuplicates, json!({"limit": 100}));
    assert_eq!(duplicates["verdict"], "PASS", "{duplicates}");
    // The second run reuses the persisted per-file local repeats.
    let again = call(&repo, Tool::FindDuplicates, json!({"limit": 100}));
    assert_eq!(again["data"], duplicates["data"]);
    let found = pairs(&repo, &duplicates["data"]["findings"]);
    assert_signal_without_noise(&found);
    assert!(
        files(&found).contains(&("tests/test_totals.py".into(), "tests/test_totals.py".into())),
        "{found:#?}"
    );

    let scan = call(&repo, Tool::ScanRepo, json!({}));
    let found = pairs(&repo, &scan["data"]["historical_debt"]);
    assert_signal_without_noise(&found);
}

#[test]
fn worktree_discovery_sees_edited_methods_and_excludes_short_wrappers() {
    let repo = repo();
    let method = "def measure(self, width):\n        rows = self.rows[:width]\n        return sum(len(row) for row in rows)";
    let path = "src/pkg/report.py";
    std::fs::write(
        repo._dir.path().join(path),
        format!("class Table:\n    {method}\n\ndef first(x):\n    return str(x)\n\ndef second(x):\n    return str(x)\n"),
    ).unwrap();
    let lookup = repo
        .engine
        .execute(
            Tool::FindExistingImplementation,
            json!({"repo":".","query":{"source":method,"language":"python"}}),
        )
        .unwrap()
        .json;
    assert_eq!(
        lookup["similar_candidates"][0]["name"], "Table.measure",
        "{lookup}"
    );
    let result = repo
        .engine
        .execute(Tool::FindDuplicates, json!({"repo":".","limit":100}))
        .unwrap()
        .json;
    let found = pairs(&repo, &result["data"]["findings"]);
    assert!(!found.is_empty());
    assert!(
        found.iter().flatten().all(|(_, text)| text.len() >= 64),
        "{found:?}"
    );
}

#[test]
fn compare_chunks_keeps_reporting_small_fragments() {
    let repo = repo();
    let source = std::fs::read_to_string(repo._dir.path().join("src/pkg/encoding.py")).unwrap();
    let span = |needle: &str| {
        let start = source.find(needle).expect(needle);
        let end = start
            + source[start..]
                .find("\n\n\n")
                .unwrap_or(source.len() - start);
        json!({"path": "src/pkg/encoding.py", "start_byte": start, "end_byte": end})
    };
    // The size threshold only filters repository-wide reports: an explicit
    // comparison of two micro functions still returns its evidence.
    let compared = call(
        &repo,
        Tool::CompareChunks,
        json!({"left": span("def base64_encode"), "right": span("def int_to_bytes")}),
    );
    assert_ne!(compared["verdict"], "ERROR", "{compared}");
    assert!(compared["data"].is_object(), "{compared}");
}

#[test]
fn draft_lookup_finds_the_helper_it_reimplements() {
    let repo = repo();
    let draft = "import base64\n\n\ndef make_token(raw):\n    if isinstance(raw, str):\n        raw = raw.encode(\"utf-8\")\n    return base64.urlsafe_b64encode(raw).rstrip(b\"=\")\n";
    let found = call(
        &repo,
        Tool::FindExistingImplementation,
        json!({"query": {"source": draft, "language": "python"}}),
    );
    let candidates = found["similar_candidates"].as_array().expect("candidates");
    // The draft inlines both helpers it reimplements; v0.1.0 returned none.
    let names: BTreeSet<_> = candidates
        .iter()
        .map(|candidate| candidate["name"].as_str().unwrap())
        .collect();
    assert!(names.contains("base64_encode"), "{found}");
    assert!(names.contains("want_bytes"), "{found}");
    assert!(
        candidates
            .iter()
            .all(|candidate| candidate["name"] != "int_to_bytes"),
        "{found}"
    );
    assert_eq!(found["data"]["g3"]["available"], false, "{found}");
}

#[test]
fn scope_globs_select_files_and_reject_traversal() {
    let repo = repo();
    let coverage = |paths: Value| {
        call(
            &repo,
            Tool::GetAnalysisCoverage,
            json!({"scope": {"paths": paths}}),
        )
    };
    let all = coverage(json!(["src/**/*.py"]));
    assert_eq!(all["data"]["eligible_files"], 4, "{all}");
    let mixed = coverage(json!(["src/pkg/report.py", "tests/test_*.py"]));
    assert_eq!(mixed["data"]["eligible_files"], 2, "{mixed}");
    // `*` stays inside one directory level.
    let shallow = coverage(json!(["src/*.py"]));
    assert_eq!(shallow["data"]["eligible_files"], 0, "{shallow}");

    let scoped = call(
        &repo,
        Tool::FindDuplicates,
        json!({"limit": 100, "scope": {"paths": ["src/**/*.py"]}}),
    );
    let found = pairs(&repo, &scoped["data"]["findings"]);
    assert_signal_without_noise(&found);
    assert!(
        found
            .iter()
            .flatten()
            .all(|(path, _)| path.starts_with("src/")),
        "{found:#?}"
    );

    for paths in [
        json!(["../**/*.py"]),
        json!(["src/[.py"]),
        json!(["/etc/*.py"]),
    ] {
        let Err(error) = repo.engine.execute(
            Tool::GetAnalysisCoverage,
            json!({"repo": ".", "snapshot_id": repo.snapshot, "scope": {"paths": paths}}),
        ) else {
            panic!("{paths} must be rejected");
        };
        assert!(error.to_string().contains("invalid"), "{error}");
    }
}

#[test]
fn repository_wide_tools_use_the_index_budget_and_gates_stay_fast() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/oss_noise");
    for name in ["encoding.py", "agent_b64.py", "report.py"] {
        std::fs::copy(fixtures.join(name), root.join(name)).unwrap();
    }
    // A 1 ms interactive budget: only repository-wide tools may finish.
    std::fs::write(
        root.join(".sci-gate.toml"),
        "version = 1\nfast_timeout_ms = 1\nindex_timeout_ms = 60000\n",
    )
    .unwrap();
    git(root, &["init", "-q"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "fixture"]);
    let engine = Engine::new(root).unwrap();
    let run = |tool, input: Value| engine.execute(tool, input).unwrap().json;
    let indexed = run(Tool::IndexRepository, json!({"repo": ".", "head": "HEAD"}));
    assert_eq!(indexed["verdict"], "PASS", "{indexed}");
    let duplicates = run(Tool::FindDuplicates, json!({"repo": ".", "limit": 100}));
    assert_eq!(duplicates["verdict"], "PASS", "{duplicates}");
    let scan = run(Tool::ScanRepo, json!({"repo": "."}));
    assert_ne!(scan["reason"]["code"], "TIMEOUT", "{scan}");
    std::fs::write(root.join("report.py"), "def changed():\n    return 1\n").unwrap();
    let gate = run(
        Tool::CheckDiff,
        json!({"repo": ".", "base": "HEAD", "head": "WORKTREE"}),
    );
    assert_eq!(gate["reason"]["code"], "TIMEOUT", "{gate}");

    std::fs::write(
        root.join(".sci-gate.toml"),
        "version = 1\nindex_timeout_ms = 600001\n",
    )
    .unwrap();
    let Err(error) = engine.execute(
        Tool::IndexRepository,
        json!({"repo": ".", "head": "WORKTREE"}),
    ) else {
        panic!("an index budget above the ceiling must be rejected");
    };
    assert!(error.to_string().contains("invalid policy"), "{error}");
}

#[test]
fn check_diff_gates_an_agent_copy_and_a_quadratic_concat() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/oss_noise");
    for name in ["encoding.py", "exc.py"] {
        std::fs::copy(fixtures.join(name), root.join(name)).unwrap();
    }
    git(root, &["init", "-q"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "fixture"]);
    let engine = Engine::new(root).unwrap();
    let run = |tool, input: Value| engine.execute(tool, input).unwrap().json;
    let indexed = run(Tool::IndexRepository, json!({"repo": ".", "head": "HEAD"}));
    assert_eq!(indexed["verdict"], "PASS", "{indexed}");

    std::fs::copy(fixtures.join("agent_b64.py"), root.join("agent_b64.py")).unwrap();
    let mut encoding = std::fs::read_to_string(root.join("encoding.py")).unwrap();
    encoding.push_str("\n\ndef join_fragments(items):\n    out = \"\"\n    for item in items:\n        out += item\n    return out\n");
    std::fs::write(root.join("encoding.py"), encoding).unwrap();
    let updated = run(
        Tool::UpdateIndex,
        json!({"repo": ".", "base": "HEAD", "head": "WORKTREE"}),
    );
    assert_eq!(updated["verdict"], "PASS", "{updated}");
    let gate = run(
        Tool::CheckDiff,
        json!({"repo": ".", "base": "HEAD", "head": "WORKTREE"}),
    );
    let gates = gate["data"]["gates"].as_array().expect("gates");
    let paths = |rule: &str| -> BTreeSet<String> {
        gates
            .iter()
            .filter(|finding| finding["rule_id"] == rule)
            .flat_map(|finding| finding["locations"].as_array().unwrap())
            .map(|location| location["path"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        paths("duplicate_regression"),
        BTreeSet::from(["agent_b64.py".to_owned(), "encoding.py".to_owned()]),
        "{gate}"
    );
    assert!(
        gates
            .iter()
            .any(|finding| finding["rule_id"] == "resource_regression"
                && finding["reason"] == "cost.string-concat-in-loop"),
        "{gate}"
    );
    // Boilerplate and micro-fragment noise never reaches the gate.
    assert!(!paths("duplicate_regression").contains("exc.py"), "{gate}");
}
