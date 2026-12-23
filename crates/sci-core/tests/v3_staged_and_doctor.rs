//! `Engine::check_staged` (frozen index versus `HEAD`) and `Engine::doctor_info`.

use sci_core::{Engine, Tool};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::Command;

const ENFORCE: &str = "version = 1\nmode = \"enforce\"\nunknown = \"block\"\n";
const ADVISORY: &str = "version = 1\nmode = \"advisory\"\n";
const SECRET: &str = "supersecretvalue1234567890";

/// A Python function with six branches: two copies form a P4 regression.
fn function(name: &str) -> String {
    let conditions = (0..6)
        .map(|i| format!("    if True:\n        y = {i}\n"))
        .collect::<String>();
    format!("def {name}():\n    y = 0\n{conditions}    return y\n")
}

const SAFE: &str = "def other(x):\n    return x + 1\n";

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@localhost",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn write(dir: &Path, path: &str, content: &str) {
    let path = dir.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn init() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    git(temp.path(), &["init", "-q"]);
    temp
}

/// A repository whose `HEAD` holds `a.py` (one six-branch function) and the
/// given trusted policy.
fn committed(policy: Option<&str>) -> (tempfile::TempDir, Engine) {
    let temp = init();
    let dir = temp.path();
    write(dir, "a.py", &function("a"));
    if let Some(policy) = policy {
        write(dir, ".sci-gate.toml", policy);
    }
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "base"]);
    let engine = Engine::new(dir).unwrap();
    (temp, engine)
}

fn staged(engine: &Engine) -> (Value, bool) {
    let response = engine.check_staged(json!({})).unwrap();
    assert_eq!(response.json["tool"], "check_staged", "{}", response.json);
    assert_eq!(response.json["data"]["head"], "INDEX", "{}", response.json);
    (response.json, response.blocking)
}

fn index_bytes(dir: &Path) -> Vec<u8> {
    fs::read(dir.join(".git/index")).unwrap_or_default()
}

fn change<'a>(json: &'a Value, path: &str) -> &'a Value {
    json["data"]["staged_changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["path"] == path)
        .unwrap_or_else(|| panic!("no staged change for {path}: {json}"))
}

#[test]
fn empty_index_ignores_unstaged_edits_and_untracked_files() {
    let (temp, engine) = committed(Some(ENFORCE));
    let dir = temp.path();
    // Unstaged duplicate edit, untracked duplicate and untracked syntax error.
    write(dir, "a.py", &(function("a") + &function("dup")));
    write(dir, "b.py", &function("b"));
    write(dir, "bad.py", "def broken(");
    let worktree = engine
        .execute(
            Tool::CheckDiff,
            json!({"repo":"app","base":"HEAD","head":"WORKTREE"}),
        )
        .unwrap();
    assert_ne!(worktree.json["verdict"], "PASS", "{}", worktree.json);

    let status = git(dir, &["status", "--porcelain"]);
    let before = index_bytes(dir);
    let (json, blocking) = staged(&engine);
    assert!(!blocking, "{json}");
    assert_eq!(json["verdict"], "PASS", "{json}");
    assert_eq!(json["reason"]["code"], "NO_STAGED_CHANGES", "{json}");
    assert_eq!(json["data"]["complete"], true);
    assert_eq!(json["data"]["unborn_head"], false);
    assert_eq!(json["data"]["staged_changes"], json!([]));
    assert_eq!(
        json["data"]["base"].as_str().unwrap(),
        git(dir, &["rev-parse", "HEAD"]).trim()
    );
    // Read-only: neither the index nor the working tree changed.
    assert_eq!(index_bytes(dir), before);
    assert_eq!(git(dir, &["status", "--porcelain"]), status);
    // Staging only an unselected file is still a fast pass.
    write(dir, "README.md", "docs\n");
    git(dir, &["add", "README.md"]);
    let (json, blocking) = staged(&engine);
    assert!(!blocking);
    assert_eq!(json["reason"]["code"], "NO_ANALYZABLE_CHANGES", "{json}");
}

#[test]
fn unborn_head_is_a_non_blocking_diagnostic() {
    let temp = init();
    let dir = temp.path();
    write(dir, "a.py", &(function("a") + &function("b")));
    write(dir, ".sci-gate.toml", ENFORCE);
    git(dir, &["add", "-A"]);
    let engine = Engine::new(dir).unwrap();
    let (json, blocking) = staged(&engine);
    assert!(!blocking, "{json}");
    assert_eq!(json["verdict"], "PASS", "{json}");
    assert_eq!(json["reason"]["code"], "NO_BASE_COMMIT");
    assert_eq!(json["data"]["unborn_head"], true);
    assert_eq!(json["data"]["complete"], true);
    assert_eq!(json["data"]["base"], Value::Null);
    assert_eq!(change(&json, "a.py")["status"], "A");
    // An empty unborn repository behaves the same.
    let empty = init();
    let (json, blocking) = staged(&Engine::new(empty.path()).unwrap());
    assert!(!blocking);
    assert_eq!(json["data"]["unborn_head"], true);
    assert_eq!(json["data"]["staged_changes"], json!([]));
}

#[test]
fn partial_staging_analyzes_only_the_index_blob() {
    let (temp, engine) = committed(Some(ENFORCE));
    let dir = temp.path();
    // Safe content staged, duplicate regression left unstaged.
    write(dir, "b.py", SAFE);
    git(dir, &["add", "b.py"]);
    write(dir, "b.py", &function("b"));
    let (json, blocking) = staged(&engine);
    assert!(!blocking, "{json}");
    assert_eq!(json["verdict"], "PASS", "{json}");
    assert_eq!(json["data"]["complete"], true, "{json}");
    assert!(json["data"]["report_id"].is_string(), "{json}");
    assert_eq!(change(&json, "b.py")["status"], "A");

    // Regression staged, safe fix left unstaged: the index blob decides.
    write(dir, "b.py", &function("b"));
    git(dir, &["add", "b.py"]);
    write(dir, "b.py", SAFE);
    let before = index_bytes(dir);
    let (json, blocking) = staged(&engine);
    assert!(blocking, "{json}");
    assert_eq!(json["verdict"], "FAIL", "{json}");
    assert_eq!(json["proof_level"], "P4_DEMONSTRATED", "{json}");
    assert_eq!(json["data"]["gates"][0]["right"]["path"], "b.py", "{json}");
    assert_eq!(index_bytes(dir), before);
    assert_eq!(fs::read_to_string(dir.join("b.py")).unwrap(), SAFE);
    // The same staged change in a modified tracked file (partial `M`).
    git(dir, &["reset", "-q", "b.py"]);
    write(dir, "a.py", &(function("a") + &function("b")));
    git(dir, &["add", "a.py"]);
    write(dir, "a.py", &function("a"));
    let (json, blocking) = staged(&engine);
    assert!(blocking, "{json}");
    assert_eq!(change(&json, "a.py")["status"], "M");
}

#[test]
fn deletions_renames_and_unicode_paths_with_spaces() {
    let (temp, engine) = committed(Some(ENFORCE));
    let dir = temp.path();
    write(dir, "c.py", SAFE);
    git(dir, &["add", "c.py"]);
    git(dir, &["commit", "-q", "-m", "c"]);

    git(dir, &["rm", "-q", "c.py"]);
    let (json, blocking) = staged(&engine);
    assert!(!blocking, "{json}");
    assert_eq!(json["verdict"], "PASS", "{json}");
    assert_eq!(change(&json, "c.py")["status"], "D");
    git(dir, &["reset", "-q", "--hard"]);

    fs::create_dir(dir.join("dir with spaces")).unwrap();
    git(dir, &["mv", "a.py", "dir with spaces/café.py"]);
    let (json, blocking) = staged(&engine);
    assert!(!blocking, "{json}");
    assert_eq!(json["verdict"], "PASS", "{json}");
    let renamed = change(&json, "dir with spaces/café.py");
    assert_eq!(renamed["status"], "R", "{json}");
    assert_eq!(renamed["old_path"], "a.py");

    // A staged duplicate under a Unicode path with spaces is still gated.
    write(dir, "dir with spaces/naïve b.py", &function("b"));
    git(dir, &["add", "dir with spaces/naïve b.py"]);
    let (json, blocking) = staged(&engine);
    assert!(blocking, "{json}");
    assert_eq!(json["verdict"], "FAIL", "{json}");
    assert_eq!(change(&json, "dir with spaces/naïve b.py")["status"], "A");
}

#[test]
fn gitlinks_are_skipped_without_reading_submodules() {
    let (temp, engine) = committed(Some(ENFORCE));
    let dir = temp.path();
    let head = git(dir, &["rev-parse", "HEAD"]);
    let head = head.trim();
    git(
        dir,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{head},sub"),
        ],
    );
    let (json, blocking) = staged(&engine);
    assert!(!blocking, "{json}");
    assert_eq!(json["reason"]["code"], "NO_ANALYZABLE_CHANGES", "{json}");
    assert_eq!(change(&json, "sub")["gitlink"], true);
    assert_eq!(json["data"]["skipped_gitlinks"], json!(["sub"]));

    // A gitlink whose name the policy selects, committed in HEAD and staged
    // next to a real change, is never lowered on either side.
    git(
        dir,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{head},vendored.py"),
        ],
    );
    git(dir, &["commit", "-q", "-m", "gitlinks"]);
    write(dir, "b.py", SAFE);
    git(dir, &["add", "b.py"]);
    let (json, blocking) = staged(&engine);
    assert!(!blocking, "{json}");
    assert_eq!(json["verdict"], "PASS", "{json}");
    assert_eq!(json["data"]["complete"], true, "{json}");
    // The same base with a regression still blocks.
    write(dir, "b.py", &function("b"));
    git(dir, &["add", "b.py"]);
    let (json, blocking) = staged(&engine);
    assert!(blocking, "{json}");
}

#[test]
fn trusted_head_policy_cannot_be_weakened() {
    let (temp, engine) = committed(Some(ENFORCE));
    let dir = temp.path();
    write(dir, "b.py", &function("b"));
    git(dir, &["add", "b.py"]);
    // Working-tree policy edit only.
    write(dir, ".sci-gate.toml", ADVISORY);
    let (json, blocking) = staged(&engine);
    assert!(blocking, "{json}");
    assert_eq!(json["data"]["policy_changed"], false, "{json}");
    // Staged advisory override: reported, never applied.
    git(dir, &["add", ".sci-gate.toml"]);
    let (json, blocking) = staged(&engine);
    assert!(blocking, "{json}");
    assert_eq!(json["verdict"], "FAIL", "{json}");
    assert_eq!(json["data"]["policy_changed"], true, "{json}");
    assert_ne!(
        json["data"]["policy_digest"],
        json["data"]["head_policy_digest"]
    );
    // An advisory HEAD policy never blocks, whatever is staged.
    let (temp, engine) = committed(Some(ADVISORY));
    write(temp.path(), "b.py", &function("b"));
    write(temp.path(), ".sci-gate.toml", ENFORCE);
    git(temp.path(), &["add", "-A"]);
    let (json, blocking) = staged(&engine);
    assert!(!blocking, "{json}");
    assert_eq!(json["verdict"], "FAIL", "{json}");
}

#[test]
fn incomplete_staged_analysis_never_blocks() {
    let (temp, engine) = committed(Some(ENFORCE));
    let dir = temp.path();
    write(dir, "b.py", &function("b"));
    write(dir, "bad.py", "def broken(");
    git(dir, &["add", "-A"]);
    let (json, blocking) = staged(&engine);
    assert_eq!(json["verdict"], "UNKNOWN", "{json}");
    assert_eq!(json["data"]["complete"], false, "{json}");
    assert!(!blocking);
}

#[test]
fn unmerged_index_is_unknown_and_non_blocking() {
    let (temp, engine) = committed(Some(ENFORCE));
    let dir = temp.path();
    git(dir, &["checkout", "-q", "-b", "side"]);
    write(dir, "a.py", SAFE);
    git(dir, &["commit", "-q", "-am", "side"]);
    git(dir, &["checkout", "-q", "main"]);
    write(dir, "a.py", "def a():\n    return 2\n");
    git(dir, &["commit", "-q", "-am", "main"]);
    let merge = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=F", "-c", "user.email=f@localhost"])
        .args(["merge", "-q", "side"])
        .output()
        .unwrap();
    assert!(!merge.status.success(), "expected a conflict");
    let (json, blocking) = staged(&engine);
    assert!(!blocking, "{json}");
    assert_eq!(json["verdict"], "UNKNOWN", "{json}");
    assert_eq!(json["reason"]["code"], "UNMERGED_INDEX", "{json}");
    assert_eq!(json["data"]["complete"], false);
    assert_eq!(change(&json, "a.py")["status"], "U");
}

#[test]
fn invalid_input_is_an_invocation_error() {
    let (temp, engine) = committed(None);
    for input in [
        json!(null),
        json!([]),
        json!("HEAD"),
        json!({"base":"HEAD"}),
        json!({"timeout_ms":0}),
        json!({"timeout_ms":-1}),
        json!({"timeout_ms":1.5}),
        json!({"timeout_ms":null}),
        json!({"repo":""}),
        json!({"repo":7}),
        json!({"repo":"/"}),
    ] {
        let error = engine.check_staged(input.clone()).err();
        assert!(
            error.as_ref().is_some_and(|error| error.is_invocation()),
            "{input}: {error:?}"
        );
    }
    let root = temp.path().to_str().unwrap();
    for input in [
        json!({"repo":"app","timeout_ms":5000}),
        json!({"repo":"."}),
        json!({"repo":root}),
    ] {
        let response = engine.check_staged(input).unwrap();
        assert_eq!(response.json["reason"]["code"], "NO_STAGED_CHANGES");
    }
}

#[test]
fn check_staged_in_a_linked_worktree() {
    let (temp, _) = committed(Some(ENFORCE));
    let parent = tempfile::tempdir().unwrap();
    let linked = parent.path().join("linked tree");
    git(
        temp.path(),
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            linked.to_str().unwrap(),
        ],
    );
    write(&linked, "b.py", &function("b"));
    git(&linked, &["add", "b.py"]);
    let engine = Engine::new(&linked).unwrap();
    let (json, blocking) = staged(&engine);
    assert!(blocking, "{json}");
    let doctor = engine.doctor_info();
    assert!(doctor.git_available);
    assert!(doctor.cache_path.contains("worktrees"), "{doctor:?}");
    assert!(doctor.cache_writable);
    assert!(doctor.deterministic_ready);
    assert_eq!(
        doctor.git_head.as_deref(),
        Some(git(&linked, &["rev-parse", "HEAD"]).trim())
    );
}

fn hex64(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn doctor_reports_a_valid_repository() {
    let (temp, engine) = committed(Some(ENFORCE));
    let dir = temp.path();
    let git_dir = dir.canonicalize().unwrap().join(".git");
    let before = listing(&git_dir);
    let info = engine.doctor_info();
    assert_eq!(listing(&git_dir), before, "the probe left a file behind");
    assert!(info.git_available);
    assert_eq!(
        info.git_head.as_deref(),
        Some(git(dir, &["rev-parse", "HEAD"]).trim())
    );
    assert_eq!(
        info.repo_root,
        dir.canonicalize().unwrap().to_str().unwrap()
    );
    assert_eq!(
        info.cache_path,
        git_dir.join("sci-v1").display().to_string()
    );
    assert!(info.cache_writable);
    assert!(hex64(&info.catalog_v3_digest), "{}", info.catalog_v3_digest);
    assert!(hex64(&info.laws_digest), "{}", info.laws_digest);
    assert!(info.grammars.iter().any(|g| g == "python"));
    assert!(info.deterministic_ready);
    assert!(info.base_policy_loaded);
    assert!(info.local_policy_loaded);
    assert_eq!(info.ml_compiled, sci_core::ML_FEATURE_ENABLED);

    // With an existing cache directory, the probe runs inside it.
    engine.check_staged(json!({})).unwrap();
    engine
        .execute(
            Tool::CheckDiff,
            json!({"repo":"app","base":"HEAD","head":"WORKTREE"}),
        )
        .unwrap();
    let cache = git_dir.join("sci-v1");
    assert!(cache.is_dir());
    let before = listing(&cache);
    assert!(engine.doctor_info().cache_writable);
    assert_eq!(listing(&cache), before);

    // Local policy is distinct from the trusted base policy.
    write(dir, ".sci-gate.toml", "version = 99\n");
    let info = engine.doctor_info();
    assert!(info.base_policy_loaded);
    assert!(!info.local_policy_loaded);
    fs::remove_file(dir.join(".sci-gate.toml")).unwrap();
    let info = engine.doctor_info();
    assert!(info.base_policy_loaded);
    assert!(!info.local_policy_loaded);

    // Without a committed policy, only the local file counts.
    let (temp, engine) = committed(None);
    write(temp.path(), ".sci-gate.toml", ADVISORY);
    let info = engine.doctor_info();
    assert!(!info.base_policy_loaded);
    assert!(info.local_policy_loaded);
}

#[test]
fn doctor_unborn_and_non_git_directories() {
    let temp = init();
    write(temp.path(), ".sci-gate.toml", ADVISORY);
    let info = Engine::new(temp.path()).unwrap().doctor_info();
    assert!(info.git_available);
    assert_eq!(info.git_head, None);
    assert!(info.cache_writable);
    assert!(info.deterministic_ready);
    assert!(info.base_policy_loaded && info.local_policy_loaded);

    let plain = tempfile::tempdir().unwrap();
    let info = Engine::new(plain.path()).unwrap().doctor_info();
    assert!(!info.git_available);
    assert_eq!(info.git_head, None);
    assert!(!info.cache_writable);
    assert!(!info.deterministic_ready);
    assert!(!info.base_policy_loaded);
    assert!(
        listing(plain.path()).is_empty(),
        "doctor wrote into a plain dir"
    );

    // A subdirectory of a repository is not a repository root.
    let (temp, _) = committed(None);
    fs::create_dir(temp.path().join("sub")).unwrap();
    let info = Engine::new(temp.path().join("sub")).unwrap().doctor_info();
    assert!(!info.git_available);
    assert!(!info.deterministic_ready);
}

#[test]
fn doctor_z3_version_is_one_clean_line() {
    let (_temp, engine) = committed(None);
    let info = engine.doctor_info();
    // `None` when Z3 is not installed or `--version` failed within its budget.
    if let Some(version) = &info.z3_version {
        assert!(info.z3_available);
        assert!(version.starts_with("Z3 version"), "{version}");
        assert!(!version.chars().any(char::is_control), "{version:?}");
        assert_eq!(version.trim(), version);
    }
}

/// Re-run this test binary with a secret in the environment of the child
/// only, so no test mutates the shared process environment.
#[test]
fn doctor_json_never_contains_environment_secrets() {
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "doctor_secret_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("SCI_DOCTOR_SECRET_CHILD", "1")
        .env("SCI_MCP_TOKEN", SECRET)
        .env("SCI_MODEL_DIR", format!("/nonexistent/{SECRET}"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    assert!(stdout.contains("DOCTOR_JSON "), "{stdout}");
    assert!(stdout.contains("1 passed"), "{stdout}");
    let line = stdout
        .lines()
        .find_map(|line| line.split_once("DOCTOR_JSON ").map(|(_, json)| json))
        .unwrap();
    assert!(!line.contains(SECRET), "{line}");
    let value: Value = serde_json::from_str(line).unwrap();
    assert_eq!(value["deterministic_ready"], true);
}

#[test]
fn doctor_secret_child() {
    if std::env::var_os("SCI_DOCTOR_SECRET_CHILD").is_none() {
        return;
    }
    let (_temp, engine) = committed(Some(ENFORCE));
    let text = serde_json::to_string(&engine.doctor_info()).unwrap();
    assert!(!text.contains(SECRET), "{text}");
    println!("DOCTOR_JSON {text}");
}
