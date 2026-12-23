use sci_core::{Engine, Tool};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/g4")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path:?}: {error}"))
}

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
        .expect("git must be available for integration tests");
    assert!(
        output.status.success(),
        "git {:?}: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

struct Repository {
    _dir: tempfile::TempDir,
    engine: Engine,
    head: String,
    snapshot: String,
}

impl Repository {
    fn new(name: &str, files: &[(&str, String)]) -> Self {
        let dir = tempfile::tempdir().expect("temporary directory");
        let root = dir.path();
        git(root, &["init", "-q"]);
        git(root, &["config", "commit.gpgsign", "false"]);
        for (path, text) in files {
            std::fs::write(root.join(path), text).expect("write fixture");
        }
        git(root, &["add", "."]);
        git(root, &["commit", "-qm", name]);
        let head = git(root, &["rev-parse", "HEAD"]);
        let engine = Engine::new(root).expect("engine root");
        let indexed = engine
            .execute(Tool::IndexRepository, json!({"repo": "app", "head": head}))
            .expect("index repository");
        assert_eq!(indexed.json["verdict"], "PASS", "{}", indexed.json);
        let snapshot = indexed.json["snapshot_id"]
            .as_str()
            .expect("snapshot id")
            .to_string();
        Self {
            _dir: dir,
            engine,
            head,
            snapshot,
        }
    }

    fn call(&self, tool: Tool, mut input: Value) -> Value {
        input["repo"] = json!("app");
        input["snapshot_id"] = json!(self.snapshot);
        let response = self
            .engine
            .execute(tool, input)
            .unwrap_or_else(|error| panic!("{tool:?}: {error}"));
        response.json
    }

    fn function(&self, file: &str, name: &str) -> Value {
        json!({"function_id": format!("{file}::{name}#0")})
    }

    fn chunk(&self, file: &str, name: &str) -> Value {
        let source = std::fs::read_to_string(self._dir.path().join(file)).expect("fixture source");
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
}

#[test]
fn prove_equivalence_boundary_difference_has_reduced_counterexample() {
    let repo = Repository::new("boundary", &[("bound_diff.py", fixture("bound_diff.py"))]);
    let output = repo.call(
        Tool::ProveEquivalence,
        json!({
            "left": repo.function("bound_diff.py", "less"),
            "right": repo.function("bound_diff.py", "leq"),
        }),
    );
    assert_eq!(output["proof_level"], "P3_CONDITIONAL", "{output}");
    assert_eq!(output["data"]["relation"], "different");
    assert_eq!(output["data"]["backend"], "z3");
    assert!(output["data"]["proof_artifact"].is_string());
    assert_eq!(output["data"]["missing_coverage"], Value::Null);
    assert!(output["data"]["certificate"].is_null());
    assert_eq!(output["assumptions"], json!(["param x: int"]));
    let counterexample = &output["counterexamples"][0];
    assert_eq!(counterexample["inputs"]["x"], 3);
    assert_eq!(counterexample["left"], false);
    assert_eq!(counterexample["right"], true);
    assert_eq!(counterexample["reduced"], true);
    assert_eq!(counterexample["minimal_proved"], true);
    assert!(counterexample["artifact_id"].is_string());
}

#[test]
fn prove_equivalence_algebraic_identity_is_conditional() {
    let repo = Repository::new("algebra", &[("algebra.py", fixture("algebra.py"))]);
    let output = repo.call(
        Tool::ProveEquivalence,
        json!({
            "left": repo.function("algebra.py", "expanded"),
            "right": repo.function("algebra.py", "distributed"),
        }),
    );
    assert_eq!(output["proof_level"], "P3_CONDITIONAL", "{output}");
    assert_eq!(output["verdict"], "PASS");
    assert_eq!(output["data"]["relation"], "equal");
    assert_eq!(output["data"]["backend"], "z3");
    assert_eq!(
        output["assumptions"],
        json!(["param a: int", "param b: int"])
    );
    assert!(output["data"]["certificate"]["profile"].is_string());
    assert_eq!(output["data"]["proof_profile"], sci_verify::SOLVER_PROFILE);
    assert!(output["counterexamples"].as_array().unwrap().is_empty());
}

#[test]
fn prove_equivalence_annotated_functions_are_demonstrated() {
    let repo = Repository::new("annotated", &[("annotated.py", fixture("annotated.py"))]);
    let output = repo.call(
        Tool::ProveEquivalence,
        json!({
            "left": repo.function("annotated.py", "add_left"),
            "right": repo.function("annotated.py", "add_right"),
        }),
    );
    assert_eq!(output["proof_level"], "P4_DEMONSTRATED", "{output}");
    assert_eq!(output["data"]["relation"], "equal");
    assert_eq!(output["data"]["backend"], "z3");
    assert_eq!(output["assumptions"], json!([]));
}

#[test]
fn prove_equivalence_unknown_domain_and_opaque_calls_abstain() {
    let repo = Repository::new(
        "unknown",
        &[
            ("algebra.py", fixture("algebra.py")),
            ("opaque_call.py", fixture("opaque_call.py")),
        ],
    );
    let partial = repo.call(
        Tool::ProveEquivalence,
        json!({
            "left": repo.function("algebra.py", "expanded"),
            "right": repo.function("algebra.py", "expanded"),
            "domain": ["external(x)"],
        }),
    );
    assert_eq!(partial["verdict"], "UNKNOWN", "{partial}");
    assert_eq!(partial["proof_level"], "P0_UNKNOWN");
    assert_eq!(partial["data"]["relation"], "unknown");
    assert!(partial["data"]["backend"].is_null());
    assert_eq!(partial["assumptions"], json!(["external(x)"]));
    assert!(!partial["data"]["missing_coverage"]
        .as_array()
        .unwrap()
        .is_empty());

    let opaque = repo.call(
        Tool::ProveEquivalence,
        json!({
            "left": repo.function("opaque_call.py", "opaque"),
            "right": repo.function("opaque_call.py", "transparent"),
        }),
    );
    assert_eq!(opaque["verdict"], "UNKNOWN", "{opaque}");
    assert_eq!(opaque["proof_level"], "P0_UNKNOWN");
    assert!(opaque["data"]["backend"].is_null());
    assert!(!opaque["data"]["missing_coverage"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn prove_equivalence_domain_predicate_is_listed_in_assumptions() {
    let repo = Repository::new("domain", &[("divmod.py", fixture("divmod.py"))]);
    let output = repo.call(
        Tool::ProveEquivalence,
        json!({
            "left": repo.function("divmod.py", "quotient"),
            "right": repo.function("divmod.py", "quotient_via_mod"),
            "domain": ["x: int", "y: int", "y != 0"],
        }),
    );
    assert_eq!(output["proof_level"], "P3_CONDITIONAL", "{output}");
    assert_eq!(output["data"]["relation"], "equal");
    assert_eq!(output["data"]["backend"], "z3");
    let assumptions = output["assumptions"].as_array().unwrap();
    assert!(assumptions.contains(&json!("param x: int")));
    assert!(assumptions.contains(&json!("param y: int")));
    assert!(assumptions.contains(&json!("y != 0")));
}

#[test]
fn compare_functions_reports_difference_and_counterexample() {
    let repo = Repository::new(
        "compare-functions",
        &[("bound_diff.py", fixture("bound_diff.py"))],
    );
    let output = repo.call(
        Tool::CompareFunctions,
        json!({
            "left": repo.function("bound_diff.py", "less"),
            "right": repo.function("bound_diff.py", "leq"),
        }),
    );
    assert_eq!(output["data"]["relation"], "different", "{output}");
    assert_eq!(output["proof_level"], "P3_CONDITIONAL");
    assert_eq!(output["data"]["backend"], "z3");
    let witness = &output["counterexamples"][0];
    assert_eq!(witness["inputs"]["x"], 3);
    assert_eq!(witness["reduced"], true);
    assert!(witness["artifact_id"].is_string());
}

#[test]
fn compare_chunks_proves_boundary_difference_end_to_end() {
    let repo = Repository::new(
        "compare-chunks-diff",
        &[("bound_diff.py", fixture("bound_diff.py"))],
    );
    let output = repo.call(
        Tool::CompareChunks,
        json!({
            "left": repo.chunk("bound_diff.py", "less"),
            "right": repo.chunk("bound_diff.py", "leq"),
        }),
    );
    assert_eq!(
        output["data"]["semantic_status"], "PROVEN_DIFFERENT",
        "{output}"
    );
    assert_eq!(output["is_duplicate"], false);
    assert_eq!(output["data"]["backend"], "z3");
    assert_eq!(output["verdict"], "WARN");
    let witness = &output["counterexamples"][0];
    assert_eq!(witness["inputs"]["x"], 3);
    assert_eq!(witness["left"], false);
    assert_eq!(witness["right"], true);
    assert_eq!(witness["reduced"], true);
    assert!(witness["artifact_id"].is_string());
    assert!(
        output["factorizability_score"].is_null() || output["factorizability_score"].is_number()
    );
}

#[test]
fn compare_chunks_proves_demorgan_equivalence_end_to_end() {
    let repo = Repository::new(
        "compare-chunks-equal",
        &[("demorgan.py", fixture("demorgan.py"))],
    );
    let output = repo.call(
        Tool::CompareChunks,
        json!({
            "left": repo.chunk("demorgan.py", "lhs"),
            "right": repo.chunk("demorgan.py", "rhs"),
        }),
    );
    assert_eq!(
        output["data"]["semantic_status"], "PROVEN_EQUIVALENT",
        "{output}"
    );
    assert_eq!(output["is_duplicate"], true);
    assert_eq!(output["proof_level"], "P3_CONDITIONAL");
    assert_eq!(output["data"]["backend"], "z3");
    assert!(output["counterexamples"].as_array().unwrap().is_empty());
    for key in [
        "schema_version",
        "tool",
        "snapshot_id",
        "verdict",
        "proof_level",
        "reason",
        "locations",
        "assumptions",
        "similar_candidates",
        "counterexamples",
        "execution_time_ms",
        "cache_state",
        "recommendation",
        "analyzer_versions",
        "data",
        "similarity_pct",
        "is_duplicate",
        "factorizability_score",
    ] {
        assert!(output.get(key).is_some(), "missing envelope field {key}");
    }
}

#[test]
fn compare_functions_and_chunks_reject_loops_and_effects() {
    let repo = Repository::new(
        "unknown-pairs",
        &[
            ("loop.py", fixture("loop.py")),
            ("effect.py", fixture("effect.py")),
            ("dynamic_call.py", fixture("dynamic_call.py")),
        ],
    );
    let loops = repo.call(
        Tool::CompareFunctions,
        json!({
            "left": repo.function("loop.py", "looping"),
            "right": repo.function("loop.py", "zero"),
        }),
    );
    assert_eq!(loops["data"]["relation"], "unknown", "{loops}");
    assert_eq!(loops["proof_level"], "P0_UNKNOWN");
    assert!(loops["data"]["backend"].is_null());
    assert!(!loops["data"]["missing_coverage"]
        .as_array()
        .unwrap()
        .is_empty());

    let effects = repo.call(
        Tool::CompareChunks,
        json!({
            "left": repo.chunk("effect.py", "effect"),
            "right": repo.chunk("effect.py", "transparent"),
        }),
    );
    assert_eq!(
        effects["data"]["semantic_status"], "INSUFFICIENT_INFO",
        "{effects}"
    );
    assert_eq!(effects["verdict"], "UNKNOWN");
    assert!(
        effects["proof_level"] == "P0_UNKNOWN" || effects["proof_level"] == "P1_HEURISTIC",
        "{effects}"
    );
    assert!(effects["data"]["backend"].is_null());

    let dynamic = repo.call(
        Tool::ProveEquivalence,
        json!({
            "left": repo.function("dynamic_call.py", "dynamic"),
            "right": repo.function("dynamic_call.py", "transparent"),
        }),
    );
    assert_eq!(dynamic["verdict"], "UNKNOWN", "{dynamic}");
    assert_eq!(dynamic["proof_level"], "P0_UNKNOWN");
    assert!(dynamic["data"]["backend"].is_null());
    let _ = &repo.head;
}
