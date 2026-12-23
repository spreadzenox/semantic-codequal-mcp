use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CLIENTS: [(&str, &str); 4] = [
    ("claude", ".mcp.json"),
    ("cursor", ".cursor/mcp.json"),
    ("codex", ".codex/config.toml"),
    ("opencode", "opencode.json"),
];

const EXPECTED_POLICY: &str = "\
# .sci-gate.toml
version = 1
mode = \"advisory\"
unknown = \"warn\"
include = [\"**/*.py\", \"**/*.ts\", \"**/*.tsx\", \"**/*.js\", \"**/*.jsx\", \"**/*.mjs\", \"**/*.cjs\", \"**/*.mts\", \"**/*.cts\", \"**/*.go\", \"**/*.rs\"]
exclude = [\"**/vendor/**\", \"**/.venv/**\", \"**/node_modules/**\", \"**/dist/**\", \"**/migrations/**\"]

[rules.duplicate_regression]
enabled = true
min_proof_level = \"P4_DEMONSTRATED\"
changed_only = true

[rules.resource_regression]
enabled = true
min_proof_level = \"P4_DEMONSTRATED\"
changed_only = true
";

const HOOK_MARKER: &str = "# SCI_HOOK_MARKER: sci-managed-hook v1";

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        let base = std::env::temp_dir();
        loop {
            let counter = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            let path = base.join(format!(
                "sci-cli-v3-test-{}-{}-{}",
                std::process::id(),
                nanos,
                counter
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self { path },
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("cannot create test directory: {error}"),
            }
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct Fixture {
    _tmp: TempDir,
    repo: PathBuf,
    home: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let tmp = TempDir::new();
        let repo = tmp.path().join("repo");
        let home = tmp.path().join("home");
        fs::create_dir(&repo).unwrap();
        fs::create_dir(&home).unwrap();
        Self {
            _tmp: tmp,
            repo,
            home,
        }
    }
}

fn base_command(cwd: &Path, home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_sci"));
    command
        .current_dir(cwd)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env_remove("SCI_REPO_ROOT")
        .env_remove("SCI_MCP_TOKEN");
    command
}

fn run(args: &[&str], cwd: &Path, home: &Path) -> Output {
    base_command(cwd, home)
        .args(args)
        .output()
        .expect("run sci")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "expected success, got {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        stdout(output),
        stderr(output)
    );
}

fn assert_exit_2(output: &Output) {
    assert_eq!(
        output.status.code(),
        Some(2),
        "expected exit 2\nstdout:\n{}\nstderr:\n{}",
        stdout(output),
        stderr(output)
    );
    assert!(!stderr(output).is_empty(), "expected a stderr diagnostic");
}

fn git_ok(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(args)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn init_git_repo(repo: &Path) {
    git_ok(repo, &["init", "-q"]);
    git_ok(repo, &["config", "commit.gpgsign", "false"]);
}

fn commit_empty(repo: &Path) {
    git_ok(
        repo,
        &[
            "-c",
            "user.name=SCI Test",
            "-c",
            "user.email=sci@example.test",
            "commit",
            "--allow-empty",
            "-qm",
            "init",
        ],
    );
}

fn assert_no_temp_artifacts(root: &Path) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().to_string_lossy().into_owned();
            assert!(
                !name.contains(".sci-tmp-"),
                "leftover temporary file {}",
                entry.path().display()
            );
            if entry.file_type().unwrap().is_dir() {
                stack.push(entry.path());
            }
        }
    }
}

fn json_file(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).expect("valid JSON")
}

fn toml_file(path: &Path) -> toml::Value {
    let text = fs::read_to_string(path).unwrap();
    toml::from_str(&text).expect("valid TOML")
}

#[test]
fn init_all_clients_create_expected_configs_and_are_idempotent() {
    for (client, config_relative) in CLIENTS {
        let fixture = Fixture::new();
        let output = run(&["init", "--client", client], &fixture.repo, &fixture.home);
        assert_success(&output);
        assert!(
            fs::read_dir(&fixture.home).unwrap().next().is_none(),
            "global home directory was modified for {client}"
        );

        let policy_path = fixture.repo.join(".sci-gate.toml");
        let policy_bytes = fs::read(&policy_path).unwrap();
        assert_eq!(
            String::from_utf8(policy_bytes.clone()).unwrap(),
            EXPECTED_POLICY
        );
        let policy: toml::Value = toml::from_str(EXPECTED_POLICY).unwrap();
        assert_eq!(policy["version"].as_integer(), Some(1));
        assert_eq!(policy["mode"].as_str(), Some("advisory"));
        assert_eq!(policy["unknown"].as_str(), Some("warn"));
        for pattern in ["**/*.py", "**/*.go", "**/*.rs"] {
            assert!(
                policy["include"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|entry| entry.as_str() == Some(pattern)),
                "include missing {pattern}"
            );
        }
        assert!(policy["exclude"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry.as_str() == Some("**/migrations/**")));
        for rule in ["duplicate_regression", "resource_regression"] {
            assert_eq!(policy["rules"][rule]["enabled"].as_bool(), Some(true));
            assert_eq!(
                policy["rules"][rule]["min_proof_level"].as_str(),
                Some("P4_DEMONSTRATED")
            );
            assert_eq!(policy["rules"][rule]["changed_only"].as_bool(), Some(true));
        }
        // Exactly the extensions a frontend reads: a selected file no
        // frontend reads would make every check incomplete.
        assert_eq!(policy["include"].as_array().unwrap().len(), 11);
        assert_eq!(policy["exclude"].as_array().unwrap().len(), 5);

        let config_path = fixture.repo.join(config_relative);
        assert!(config_path.is_file(), "{client}: missing {config_relative}");
        match client {
            "claude" | "cursor" => {
                let value = json_file(&config_path);
                assert_eq!(
                    value,
                    json!({"mcpServers": {"sci": {"command": "sci", "args": ["mcp", "serve"]}}})
                );
            }
            "codex" => {
                let text = fs::read_to_string(&config_path).unwrap();
                assert!(text.contains("[mcp_servers.sci]"), "{text}");
                let value = toml_file(&config_path);
                assert_eq!(value["mcp_servers"]["sci"]["command"].as_str(), Some("sci"));
                let args: Vec<&str> = value["mcp_servers"]["sci"]["args"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|entry| entry.as_str().unwrap())
                    .collect();
                assert_eq!(args, vec!["mcp", "serve"]);
            }
            "opencode" => {
                let value = json_file(&config_path);
                assert_eq!(
                    value,
                    json!({
                        "mcp": {
                            "sci": {
                                "type": "local",
                                "command": ["sci", "mcp", "serve"],
                                "enabled": true
                            }
                        }
                    })
                );
            }
            _ => unreachable!(),
        }
        assert_no_temp_artifacts(&fixture.repo);

        let policy_modified = fs::metadata(&policy_path).unwrap().modified().unwrap();
        let config_modified = fs::metadata(&config_path).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let second = run(&["init", "--client", client], &fixture.repo, &fixture.home);
        assert_success(&second);
        assert!(
            stdout(&second).contains("no changes"),
            "second init output: {}",
            stdout(&second)
        );
        assert_eq!(
            fs::metadata(&policy_path).unwrap().modified().unwrap(),
            policy_modified
        );
        assert_eq!(
            fs::metadata(&config_path).unwrap().modified().unwrap(),
            config_modified
        );
        assert_eq!(fs::read(&policy_path).unwrap(), policy_bytes);
        assert_no_temp_artifacts(&fixture.repo);
    }
}

#[test]
fn init_dry_run_writes_nothing_and_prints_plan() {
    let fixture = Fixture::new();
    let output = run(
        &["init", "--client", "codex", "--dry-run"],
        &fixture.repo,
        &fixture.home,
    );
    assert_success(&output);
    let text = stdout(&output);
    assert!(text.contains("+++ b/.codex/config.toml"), "{text}");
    assert!(text.contains("+++ b/.sci-gate.toml"), "{text}");
    assert!(text.contains("+[mcp_servers.sci]"), "{text}");
    assert!(text.contains("+version = 1"), "{text}");
    assert!(fs::read_dir(&fixture.repo).unwrap().next().is_none());
    assert_no_temp_artifacts(&fixture.repo);

    let hook_fixture = Fixture::new();
    init_git_repo(&hook_fixture.repo);
    let hook_path = hook_fixture.repo.join(".git/hooks/pre-commit");
    let output = run(
        &["init", "--client", "claude", "--hook", "--dry-run"],
        &hook_fixture.repo,
        &hook_fixture.home,
    );
    assert_success(&output);
    let text = stdout(&output);
    assert!(text.contains("+++ b/.mcp.json"), "{text}");
    assert!(text.contains("+++ b/.git/hooks/pre-commit"), "{text}");
    assert!(text.contains("+exec sci check-staged"), "{text}");
    assert!(!hook_path.exists());
    assert!(!hook_fixture.repo.join(".mcp.json").exists());
    assert!(!hook_fixture.repo.join(".sci-gate.toml").exists());
    assert_no_temp_artifacts(&hook_fixture.repo);
}

#[test]
fn init_structured_merge_preserves_unrelated_config() {
    let fixture = Fixture::new();

    let existing = json!({
        "theme": "dark",
        "mcpServers": {
            "other": {"command": "other", "args": ["x"]}
        }
    });
    fs::write(
        fixture.repo.join(".mcp.json"),
        serde_json::to_string_pretty(&existing).unwrap() + "\n",
    )
    .unwrap();
    fs::create_dir(fixture.repo.join(".cursor")).unwrap();
    fs::write(
        fixture.repo.join(".cursor/mcp.json"),
        serde_json::to_string_pretty(&json!({
            "extra": 7,
            "mcpServers": {"cursor-other": {"url": "https://example.test"}}
        }))
        .unwrap()
            + "\n",
    )
    .unwrap();
    fs::create_dir(fixture.repo.join(".codex")).unwrap();
    fs::write(
        fixture.repo.join(".codex/config.toml"),
        "model = \"gpt-5\"\n\n[mcp_servers.other]\ncommand = \"other\"\nargs = [\"y\"]\n",
    )
    .unwrap();
    fs::write(
        fixture.repo.join("opencode.json"),
        serde_json::to_string_pretty(&json!({
            "theme": "dark",
            "mcp": {"remote": {"type": "remote", "url": "https://example.test"}}
        }))
        .unwrap()
            + "\n",
    )
    .unwrap();

    for (client, _) in CLIENTS {
        let output = run(&["init", "--client", client], &fixture.repo, &fixture.home);
        assert_success(&output);
    }

    let claude = json_file(&fixture.repo.join(".mcp.json"));
    assert_eq!(claude["theme"], "dark");
    assert_eq!(
        claude["mcpServers"]["other"],
        json!({"command": "other", "args": ["x"]})
    );
    assert_eq!(
        claude["mcpServers"]["sci"],
        json!({"command": "sci", "args": ["mcp", "serve"]})
    );

    let cursor = json_file(&fixture.repo.join(".cursor/mcp.json"));
    assert_eq!(cursor["extra"], 7);
    assert_eq!(
        cursor["mcpServers"]["cursor-other"],
        json!({"url": "https://example.test"})
    );
    assert_eq!(
        cursor["mcpServers"]["sci"],
        json!({"command": "sci", "args": ["mcp", "serve"]})
    );

    let codex = toml_file(&fixture.repo.join(".codex/config.toml"));
    assert_eq!(codex["model"].as_str(), Some("gpt-5"));
    assert_eq!(
        codex["mcp_servers"]["other"]["command"].as_str(),
        Some("other")
    );
    assert_eq!(codex["mcp_servers"]["sci"]["command"].as_str(), Some("sci"));

    let opencode = json_file(&fixture.repo.join("opencode.json"));
    assert_eq!(opencode["theme"], "dark");
    assert_eq!(
        opencode["mcp"]["remote"],
        json!({"type": "remote", "url": "https://example.test"})
    );
    assert_eq!(
        opencode["mcp"]["sci"],
        json!({"type": "local", "command": ["sci", "mcp", "serve"], "enabled": true})
    );
}

#[test]
fn init_refuses_to_overwrite_conflicting_sci_server() {
    // Claude JSON conflict.
    let fixture = Fixture::new();
    let path = fixture.repo.join(".mcp.json");
    let original =
        b"{\"mcpServers\":{\"sci\":{\"command\":\"other\",\"args\":[\"serve\"]}},\"keep\":true}\n";
    fs::write(&path, original).unwrap();
    let output = run(
        &["init", "--client", "claude"],
        &fixture.repo,
        &fixture.home,
    );
    assert_exit_2(&output);
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(!fixture.repo.join(".sci-gate.toml").exists());

    // Cursor JSON conflict.
    let fixture = Fixture::new();
    fs::create_dir(fixture.repo.join(".cursor")).unwrap();
    let path = fixture.repo.join(".cursor/mcp.json");
    let original = b"{\"mcpServers\":{\"sci\":{\"command\":\"different\",\"args\":[\"x\"]}}}\n";
    fs::write(&path, original).unwrap();
    let output = run(
        &["init", "--client", "cursor"],
        &fixture.repo,
        &fixture.home,
    );
    assert_exit_2(&output);
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(!fixture.repo.join(".sci-gate.toml").exists());

    // Codex TOML conflict.
    let fixture = Fixture::new();
    fs::create_dir(fixture.repo.join(".codex")).unwrap();
    let path = fixture.repo.join(".codex/config.toml");
    let original = b"[mcp_servers.sci]\ncommand = \"other\"\nargs = [\"serve\"]\n";
    fs::write(&path, original).unwrap();
    let output = run(&["init", "--client", "codex"], &fixture.repo, &fixture.home);
    assert_exit_2(&output);
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(!fixture.repo.join(".sci-gate.toml").exists());

    // OpenCode JSON conflict.
    let fixture = Fixture::new();
    let path = fixture.repo.join("opencode.json");
    let original = b"{\"mcp\":{\"sci\":{\"type\":\"remote\",\"url\":\"https://example.test\"}}}\n";
    fs::write(&path, original).unwrap();
    let output = run(
        &["init", "--client", "opencode"],
        &fixture.repo,
        &fixture.home,
    );
    assert_exit_2(&output);
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(!fixture.repo.join(".sci-gate.toml").exists());
}

#[cfg(unix)]
#[test]
fn init_refuses_to_write_through_symlinks() {
    use std::os::unix::fs::symlink;

    // Symlinked target file.
    let fixture = Fixture::new();
    let outside = fixture._tmp.path().join("outside.json");
    fs::write(&outside, b"{\"keep\":true}\n").unwrap();
    let link = fixture.repo.join(".mcp.json");
    symlink(&outside, &link).unwrap();
    let output = run(
        &["init", "--client", "claude"],
        &fixture.repo,
        &fixture.home,
    );
    assert_exit_2(&output);
    assert!(fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(fs::read(&outside).unwrap(), b"{\"keep\":true}\n");
    assert!(!fixture.repo.join(".sci-gate.toml").exists());

    // Symlinked parent directory escaping the repository.
    let fixture = Fixture::new();
    let outside_dir = fixture._tmp.path().join("outside-dir");
    fs::create_dir(&outside_dir).unwrap();
    let parent_link = fixture.repo.join(".cursor");
    symlink(&outside_dir, &parent_link).unwrap();
    let output = run(
        &["init", "--client", "cursor"],
        &fixture.repo,
        &fixture.home,
    );
    assert_exit_2(&output);
    assert!(fs::symlink_metadata(&parent_link)
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(!outside_dir.join("mcp.json").exists());
    assert!(!fixture.repo.join(".sci-gate.toml").exists());
}

#[test]
fn init_repo_root_forwards_resolved_path_as_separate_args() {
    for (client, config_relative) in CLIENTS {
        let fixture = Fixture::new();
        let elsewhere = fixture._tmp.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        let raw_root = fixture.repo.join(".");
        let expected = fixture.repo.canonicalize().unwrap();
        let expected_str = expected.to_str().unwrap();
        let raw_root_str = raw_root.to_str().unwrap();
        let output = run(
            &["--repo-root", raw_root_str, "init", "--client", client],
            &elsewhere,
            &fixture.home,
        );
        assert_success(&output);
        let config_path = fixture.repo.join(config_relative);
        let expected_tail = json!(["--repo-root", expected_str, "mcp", "serve"]);
        match client {
            "claude" | "cursor" => {
                let value = json_file(&config_path);
                assert_eq!(value["mcpServers"]["sci"]["args"], expected_tail);
                assert_eq!(
                    value["mcpServers"]["sci"]["args"].as_array().unwrap().len(),
                    4
                );
            }
            "codex" => {
                let value = toml_file(&config_path);
                let args: Vec<String> = value["mcp_servers"]["sci"]["args"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|entry| entry.as_str().unwrap().to_owned())
                    .collect();
                assert_eq!(args, vec!["--repo-root", expected_str, "mcp", "serve"]);
            }
            "opencode" => {
                let value = json_file(&config_path);
                assert_eq!(
                    value["mcp"]["sci"]["command"],
                    json!(["sci", "--repo-root", expected_str, "mcp", "serve"])
                );
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn init_repo_root_rejects_non_directory() {
    let fixture = Fixture::new();
    let file = fixture._tmp.path().join("not-a-directory");
    fs::write(&file, b"plain file\n").unwrap();
    let output = run(
        &[
            "--repo-root",
            file.to_str().unwrap(),
            "init",
            "--client",
            "claude",
        ],
        &fixture.home,
        &fixture.home,
    );
    assert_exit_2(&output);
    assert_eq!(fs::read(&file).unwrap(), b"plain file\n");
    assert!(fs::read_dir(&fixture.home).unwrap().next().is_none());
}

#[test]
fn init_hook_installs_executable_idempotent_hook_and_refuses_third_party() {
    let fixture = Fixture::new();
    init_git_repo(&fixture.repo);
    let hook = fixture.repo.join(".git/hooks/pre-commit");
    let output = run(
        &["init", "--client", "claude", "--hook"],
        &fixture.repo,
        &fixture.home,
    );
    assert_success(&output);
    let bytes = fs::read(&hook).unwrap();
    let text = String::from_utf8(bytes.clone()).unwrap();
    assert!(
        text.lines().any(|line| line == HOOK_MARKER),
        "hook missing marker: {text}"
    );
    assert!(text.contains("exec sci check-staged"), "{text}");
    assert!(!text.contains("--repo-root"), "{text}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&hook).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755, "hook mode {:o}", mode);
    }

    let modified = fs::metadata(&hook).unwrap().modified().unwrap();
    std::thread::sleep(Duration::from_millis(30));
    let second = run(
        &["init", "--client", "claude", "--hook"],
        &fixture.repo,
        &fixture.home,
    );
    assert_success(&second);
    assert!(
        stdout(&second).contains("no changes"),
        "{}",
        stdout(&second)
    );
    assert_eq!(fs::metadata(&hook).unwrap().modified().unwrap(), modified);
    assert_eq!(fs::read(&hook).unwrap(), bytes);

    // Explicit --repo-root is embedded and safely quoted in the hook script.
    let explicit = Fixture::new();
    init_git_repo(&explicit.repo);
    let elsewhere = explicit._tmp.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let resolved = explicit.repo.canonicalize().unwrap();
    let output = run(
        &[
            "--repo-root",
            resolved.to_str().unwrap(),
            "init",
            "--client",
            "claude",
            "--hook",
        ],
        &elsewhere,
        &explicit.home,
    );
    assert_success(&output);
    let hook_text = fs::read_to_string(explicit.repo.join(".git/hooks/pre-commit")).unwrap();
    assert!(
        hook_text.contains(&format!(
            "exec sci --repo-root '{}' check-staged",
            resolved.display()
        )),
        "{hook_text}"
    );

    // Refuse to overwrite a third-party hook.
    let third_party = Fixture::new();
    init_git_repo(&third_party.repo);
    let hook = third_party.repo.join(".git/hooks/pre-commit");
    let original = b"#!/bin/sh\necho custom hook\n";
    fs::write(&hook, original).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let output = run(
        &["init", "--client", "claude", "--hook"],
        &third_party.repo,
        &third_party.home,
    );
    assert_exit_2(&output);
    assert_eq!(fs::read(&hook).unwrap(), original);
    assert!(!third_party.repo.join(".mcp.json").exists());
    assert!(!third_party.repo.join(".sci-gate.toml").exists());

    // Refuse a symlink hook target.
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let symlinked = Fixture::new();
        init_git_repo(&symlinked.repo);
        let outside = symlinked._tmp.path().join("outside-hook");
        let original = b"#!/bin/sh\necho outside hook\n";
        fs::write(&outside, original).unwrap();
        let hook = symlinked.repo.join(".git/hooks/pre-commit");
        symlink(&outside, &hook).unwrap();
        let output = run(
            &["init", "--client", "claude", "--hook"],
            &symlinked.repo,
            &symlinked.home,
        );
        assert_exit_2(&output);
        assert!(fs::symlink_metadata(&hook)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read(&outside).unwrap(), original);
        assert!(!symlinked.repo.join(".mcp.json").exists());
        assert!(!symlinked.repo.join(".sci-gate.toml").exists());
    }
}

#[test]
fn init_hook_requires_git_repository() {
    let fixture = Fixture::new();
    let output = run(
        &["init", "--client", "claude", "--hook"],
        &fixture.repo,
        &fixture.home,
    );
    assert_exit_2(&output);
    assert!(
        stderr(&output).to_lowercase().contains("git"),
        "stderr: {}",
        stderr(&output)
    );
    assert!(!fixture.repo.join(".mcp.json").exists());
    assert!(!fixture.repo.join(".sci-gate.toml").exists());
}

#[test]
fn init_hook_supports_git_worktrees() {
    let fixture = Fixture::new();
    let main = fixture._tmp.path().join("main");
    fs::create_dir(&main).unwrap();
    init_git_repo(&main);
    commit_empty(&main);
    let worktree = fixture._tmp.path().join("worktree");
    git_ok(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            worktree.to_str().unwrap(),
        ],
    );
    assert!(worktree.join(".git").is_file());
    let elsewhere = fixture._tmp.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let resolved = worktree.canonicalize().unwrap();
    let output = run(
        &[
            "--repo-root",
            resolved.to_str().unwrap(),
            "init",
            "--client",
            "claude",
            "--hook",
        ],
        &elsewhere,
        &fixture.home,
    );
    assert_success(&output);
    let hook = main.join(".git/hooks/pre-commit");
    assert!(hook.is_file(), "hook missing at {}", hook.display());
    let text = fs::read_to_string(&hook).unwrap();
    assert!(text.lines().any(|line| line == HOOK_MARKER), "{text}");
    assert!(
        text.contains(&format!(
            "exec sci --repo-root '{}' check-staged",
            resolved.display()
        )),
        "{text}"
    );
    assert!(worktree.join(".git").is_file());
    assert!(worktree.join(".mcp.json").is_file());
    assert!(worktree.join(".sci-gate.toml").is_file());
    assert!(!main.join(".mcp.json").exists());
}

#[test]
fn generated_policy_parses_and_drives_tool_execution() {
    let fixture = Fixture::new();
    init_git_repo(&fixture.repo);
    fs::write(
        fixture.repo.join("sample.py"),
        "def double(value):\n    return value * 2\n",
    )
    .unwrap();
    let output = run(
        &["init", "--client", "claude"],
        &fixture.repo,
        &fixture.home,
    );
    assert_success(&output);

    let mut child = base_command(&fixture.repo, &fixture.home)
        .args([
            "--repo-root",
            fixture.repo.to_str().unwrap(),
            "get-analysis-coverage",
            "--input",
            "-",
            "--json",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"{\"repo\":\"app\"}")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_success(&output);
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["schema_version"], "1.0");
    assert_eq!(value["tool"], "get_analysis_coverage");
}

/// The first minutes of a repository: `sci init` builds the index, and the
/// policy it writes does not turn a schema file no frontend reads into an
/// incomplete check.
#[test]
fn init_builds_the_index_and_checks_stay_complete_beside_schema_files() {
    let fixture = Fixture::new();
    init_git_repo(&fixture.repo);
    fs::write(
        fixture.repo.join("sample.py"),
        "def double(value):\n    return value * 2\n",
    )
    .unwrap();
    fs::write(
        fixture.repo.join("schema.sql"),
        "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);\n",
    )
    .unwrap();
    fs::write(
        fixture.repo.join("schema.prisma"),
        "model User {\n  id Int @id\n}\n",
    )
    .unwrap();

    let output = run(
        &["init", "--client", "claude"],
        &fixture.repo,
        &fixture.home,
    );
    assert_success(&output);
    let text = stdout(&output);
    assert!(
        text.contains("sci init: index: 1 functions in 1 files"),
        "{text}"
    );
    assert!(!text.contains("could not be read"), "{text}");

    git_ok(&fixture.repo, &["add", "."]);
    git_ok(
        &fixture.repo,
        &[
            "-c",
            "user.name=SCI Test",
            "-c",
            "user.email=sci@example.test",
            "commit",
            "-qm",
            "init",
        ],
    );
    fs::write(
        fixture.repo.join("sample.py"),
        "def double(value):\n    return value * 2\n\n\ndef triple(value):\n    return value * 3\n",
    )
    .unwrap();
    let mut child = base_command(&fixture.repo, &fixture.home)
        .args(["check-diff", "--input", "-", "--json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"{\"repo\":\".\",\"base\":\"HEAD\",\"head\":\"WORKTREE\"}")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["verdict"], "PASS", "{value}");
    assert_eq!(value["data"]["complete"], true, "{value}");

    // `sci index` refreshes it and says so; `--no-index` leaves it alone.
    let output = run(&["index"], &fixture.repo, &fixture.home);
    assert_success(&output);
    assert!(
        stdout(&output).contains("sci index: 2 functions in 1 files"),
        "{}",
        stdout(&output)
    );
    let other = Fixture::new();
    let output = run(
        &["init", "--client", "claude", "--no-index"],
        &other.repo,
        &other.home,
    );
    assert_success(&output);
    assert!(!stdout(&output).contains("index"), "{}", stdout(&output));
    assert!(stderr(&output).is_empty(), "{}", stderr(&output));
}

/// Outside a Git repository `sci init` still writes its files and says why
/// it built no index.
#[test]
fn init_outside_a_git_repository_reports_the_missing_index() {
    let fixture = Fixture::new();
    let output = run(
        &["init", "--client", "claude"],
        &fixture.repo,
        &fixture.home,
    );
    assert_success(&output);
    assert!(fixture.repo.join(".mcp.json").is_file());
    assert!(
        stderr(&output).contains("sci init: index not built"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn doctor_json_reports_diagnostics_with_self_test_and_no_leaks() {
    let fixture = Fixture::new();
    init_git_repo(&fixture.repo);
    commit_empty(&fixture.repo);
    let child_temp = fixture._tmp.path().join("tmpdir");
    fs::create_dir(&child_temp).unwrap();
    let output = base_command(&fixture.repo, &fixture.home)
        .env("TMPDIR", &child_temp)
        .env("SCI_MCP_TOKEN", "do-not-leak-secret-1234567890")
        .args([
            "--repo-root",
            fixture.repo.to_str().unwrap(),
            "doctor",
            "--json",
        ])
        .output()
        .unwrap();
    assert_success(&output);
    let text = stdout(&output);
    let errors = stderr(&output);
    assert!(!text.contains("do-not-leak-secret-1234567890"));
    assert!(!errors.contains("do-not-leak-secret-1234567890"));
    assert_eq!(text.lines().count(), 1, "expected one JSON line: {text}");
    assert!(text.ends_with('\n'));

    let value: Value = serde_json::from_str(&text).unwrap();
    let object = value.as_object().unwrap();
    for key in [
        "repo_root",
        "git_available",
        "git_head",
        "cache_path",
        "cache_writable",
        "base_policy_loaded",
        "local_policy_loaded",
        "catalog_v3_digest",
        "laws_digest",
        "grammars",
        "z3_available",
        "z3_version",
        "ml_compiled",
        "ml_status",
        "deterministic_ready",
        "mcp_revisions",
        "self_test",
        "warnings",
    ] {
        assert!(object.contains_key(key), "doctor JSON missing {key}");
    }
    assert_eq!(
        value["repo_root"],
        json!(fixture.repo.canonicalize().unwrap().display().to_string())
    );
    assert!(value["grammars"].is_array());
    assert_eq!(
        value["mcp_revisions"],
        json!(["2026-07-28", "2025-11-25", "2024-11-05"])
    );
    let self_test = value["self_test"].as_object().unwrap();
    assert_eq!(
        self_test["ok"],
        json!(true),
        "self_test: {}",
        value["self_test"]
    );
    assert!(self_test["elapsed_ms"].is_u64());
    assert_eq!(self_test["error"], Value::Null);
    assert!(value["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .all(Value::is_string));

    let leftovers: Vec<_> = fs::read_dir(&child_temp)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert!(
        leftovers.is_empty(),
        "self-test left temp entries behind: {leftovers:?}"
    );

    assert_eq!(value["deterministic_ready"], json!(true), "{text}");
    assert_eq!(value["git_available"], json!(true), "{text}");
    assert_eq!(value["cache_writable"], json!(true), "{text}");
    let invalid = run(&["doctor"], &fixture.repo, &fixture.home);
    assert_exit_2(&invalid);

    let nongit = Fixture::new();
    let nongit_out = run(
        &[
            "--repo-root",
            nongit.repo.to_str().unwrap(),
            "doctor",
            "--json",
        ],
        &nongit.repo,
        &nongit.home,
    );
    assert_eq!(
        nongit_out.status.code(),
        Some(1),
        "expected exit 1 for non-git dir\nstdout:\n{}\nstderr:\n{}",
        stdout(&nongit_out),
        stderr(&nongit_out)
    );
    let nongit_val: Value = serde_json::from_str(&stdout(&nongit_out)).unwrap();
    assert_eq!(nongit_val["git_available"], json!(false));
    assert_eq!(nongit_val["deterministic_ready"], json!(false));
}

#[test]
fn check_staged_rejects_invalid_flags_with_exit_2() {
    let fixture = Fixture::new();
    let cases: Vec<Vec<&str>> = vec![
        vec!["check-staged", "--bogus"],
        vec!["check-staged", "--timeout-ms"],
        vec!["check-staged", "--timeout-ms", "0"],
        vec!["check-staged", "--timeout-ms", "abc"],
        vec!["check-staged", "--timeout-ms", "-5"],
        vec!["check-staged", "--timeout-ms", "10", "--timeout-ms", "20"],
        vec!["check-staged", "extra"],
    ];
    for args in cases {
        let output = run(&args, &fixture.repo, &fixture.home);
        assert_eq!(
            output.status.code(),
            Some(2),
            "args {args:?}: stdout {} stderr {}",
            stdout(&output),
            stderr(&output)
        );
        assert!(!stderr(&output).is_empty(), "args {args:?}: empty stderr");
        assert!(output.stdout.is_empty(), "args {args:?}: unexpected stdout");
    }
}

fn branchy_python(name: &str) -> String {
    let conditions = (0..6)
        .map(|i| format!("    if True:\n        y = {i}\n"))
        .collect::<String>();
    format!("def {name}():\n    y = 0\n{conditions}    return y\n")
}

#[test]
fn check_staged_end_to_end_against_live_engine() {
    // 1. Non-git directory -> exit 2 with stderr diagnostic.
    let nongit = Fixture::new();
    let outside = nongit._tmp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let output = run(
        &[
            "--repo-root",
            nongit.repo.to_str().unwrap(),
            "check-staged",
            "--timeout-ms",
            "500",
        ],
        &outside,
        &nongit.home,
    );
    assert_exit_2(&output);
    assert!(output.stdout.is_empty());

    // 2. Unborn HEAD with staged file -> exit 0, non-blocking diagnostic.
    let unborn = Fixture::new();
    init_git_repo(&unborn.repo);
    fs::write(unborn.repo.join("first.py"), branchy_python("first")).unwrap();
    git_ok(&unborn.repo, &["add", "first.py"]);
    let output = run(
        &["--repo-root", unborn.repo.to_str().unwrap(), "check-staged"],
        &unborn.repo,
        &unborn.home,
    );
    assert_success(&output);
    let text = stdout(&output);
    assert_eq!(text.lines().count(), 1, "{text}");
    let val: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(val["tool"], "check_staged");
    assert_eq!(val["verdict"], "PASS");
    assert_eq!(val["data"]["unborn_head"], json!(true));

    // 3. Committed repo with enforce policy: unstaged dup ignored, staged dup blocks.
    let committed = Fixture::new();
    init_git_repo(&committed.repo);
    fs::write(
        committed.repo.join(".sci-gate.toml"),
        "version = 1\nmode = \"enforce\"\nunknown = \"block\"\n",
    )
    .unwrap();
    fs::write(committed.repo.join("fee.py"), branchy_python("fee")).unwrap();
    git_ok(&committed.repo, &["add", ".sci-gate.toml", "fee.py"]);
    git_ok(
        &committed.repo,
        &[
            "-c",
            "user.name=SCI Test",
            "-c",
            "user.email=sci@example.test",
            "commit",
            "-qm",
            "base",
        ],
    );

    fs::write(committed.repo.join("charge.py"), branchy_python("charge")).unwrap();
    let unstaged = run(
        &[
            "--repo-root",
            committed.repo.to_str().unwrap(),
            "check-staged",
        ],
        &committed.repo,
        &committed.home,
    );
    assert_success(&unstaged);
    let unstaged_val: Value = serde_json::from_str(&stdout(&unstaged)).unwrap();
    assert_eq!(unstaged_val["tool"], "check_staged");
    assert_eq!(unstaged_val["verdict"], "PASS");

    git_ok(&committed.repo, &["add", "charge.py"]);
    let staged = run(
        &[
            "--repo-root",
            committed.repo.to_str().unwrap(),
            "check-staged",
        ],
        &committed.repo,
        &committed.home,
    );
    assert_eq!(
        staged.status.code(),
        Some(1),
        "expected exit 1 for staged P4 duplicate\nstdout:\n{}\nstderr:\n{}",
        stdout(&staged),
        stderr(&staged)
    );
    let staged_text = stdout(&staged);
    assert_eq!(staged_text.lines().count(), 1, "{staged_text}");
    let staged_val: Value = serde_json::from_str(&staged_text).unwrap();
    assert_eq!(staged_val["tool"], "check_staged");
    assert_eq!(staged_val["verdict"], "FAIL");
}
