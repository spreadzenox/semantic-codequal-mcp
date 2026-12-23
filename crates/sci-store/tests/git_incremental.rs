use sci_frontend_py::lower_python;
use sci_store::*;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;

const BASE: &str = include_str!("../../../fixtures/m1_2/base.py");
const LEFT: &str = include_str!("../../../fixtures/m1_2/left.py");
const RIGHT: &str = include_str!("../../../fixtures/m1_2/right.py");
const MAIN: &str = include_str!("../../../fixtures/m1_2/main.py");
const OPAQUE: &str = include_str!("../../../fixtures/m1_2/opaque.py");
const MISSING: &str = include_str!("../../../fixtures/m1_2/missing.py");
const REVISION: &str = "refs/sci-tests/tree";

fn git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn write(repo: &Path, path: &str, body: &str) {
    fs::write(repo.join(path), body).unwrap();
}

fn repo() -> tempfile::TempDir {
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q"]);
    for (path, body) in [
        ("base.py", BASE),
        ("left.py", LEFT),
        ("right.py", RIGHT),
        ("main.py", MAIN),
        ("opaque.py", OPAQUE),
        ("missing.py", MISSING),
        ("policy.toml", "limit = 4\n"),
        ("external.contract", "v1\n"),
        (".gitignore", "ignored.py\n"),
    ] {
        write(repo.path(), path, body);
    }
    record_tree(repo.path());
    repo
}

fn record_tree(repo: &Path) {
    git(repo, &["add", "-A"]);
    let tree = git(repo, &["write-tree"]);
    git(repo, &["update-ref", REVISION, tree.trim()]);
}

fn admissible(path: &str) -> bool {
    path.ends_with(".py") || matches!(path, "policy.toml" | "external.contract")
}

fn context(snapshot: &GitSnapshot) -> ArtifactContext {
    ArtifactContext::normalization(
        snapshot
            .files
            .get("policy.toml")
            .map_or("absent".into(), |bytes| content_digest(bytes)),
        "python-1".into(),
        content_digest(sci_norm::PROOF_PROFILE.as_bytes()),
    )
}

fn inspect(path: &str, bytes: &[u8]) -> Result<FileTopology> {
    let mut result = FileTopology::default();
    if !path.ends_with(".py") {
        return Ok(result);
    }
    let source = std::str::from_utf8(bytes).unwrap();
    let module = lower_python(path, source);
    let mod_id = format!("@{path}");
    let summaries: Vec<_> = source
        .lines()
        .filter(|line| line.starts_with("# summary"))
        .collect();
    let headers: Vec<_> = source
        .lines()
        .filter(|line| line.starts_with("def "))
        .collect();
    for function in &module.functions {
        let span = &source[function.span.start as usize..function.span.end as usize];
        let header = span.lines().next().unwrap_or_default();
        let identity = if function.id == 0 {
            mod_id.clone()
        } else {
            let name = header
                .strip_prefix("def ")
                .unwrap()
                .split('(')
                .next()
                .unwrap();
            format!("{path}::{name}")
        };
        let node = UnitNode {
            path: path.into(),
            code_digest: content_digest(span.as_bytes()),
            interface_digest: content_digest(
                if function.id == 0 {
                    headers.join("\n")
                } else {
                    header.into()
                }
                .as_bytes(),
            ),
            summary_digest: content_digest(summaries.join("\n").as_bytes()),
        };
        if function.id == 0 {
            for target in source
                .lines()
                .filter_map(|line| line.strip_prefix("import "))
            {
                result.edges.insert(DepEdge {
                    source: identity.clone(),
                    target: format!("@{target}.py"),
                    kind: DepKind::Import,
                });
            }
        } else {
            result.edges.insert(DepEdge {
                source: identity.clone(),
                target: mod_id.clone(),
                kind: DepKind::Definition,
            });
            for (target, call) in [("base", "central"), ("left", "left"), ("plugin", "value")] {
                if span.contains(&format!("{target}.{call}(")) {
                    result.edges.insert(DepEdge {
                        source: identity.clone(),
                        target: format!("{target}.py::{call}"),
                        kind: DepKind::Call,
                    });
                }
            }
        }
        result.units.insert(identity, node);
    }
    Ok(result)
}

fn resolve(input: &mut SnapshotInput, files: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    let units: Vec<_> = input
        .edges
        .iter()
        .filter(|edge| edge.target == "@external.py")
        .map(|edge| edge.source.clone())
        .collect();
    for unit in units {
        input.set_opaque_scope(OpaqueScope {
            unit,
            scope: "external.contract".into(),
            digest: files
                .get("external.contract")
                .map_or("missing".into(), |bytes| content_digest(bytes)),
        });
    }
    Ok(())
}

fn payload(
    files: &BTreeMap<String, Vec<u8>>,
    id: &str,
    node: &UnitNode,
    key: &ArtifactKey,
) -> Result<Vec<u8>> {
    let source = std::str::from_utf8(&files[&node.path]).unwrap();
    let module = lower_python(&node.path, source);
    let function = if id.starts_with('@') {
        &module.functions[0]
    } else {
        module
            .functions
            .iter()
            .find(|f| {
                let name = id.split_once("::").unwrap().1;
                source[f.span.start as usize..f.span.end as usize]
                    .starts_with(&format!("def {name}("))
            })
            .unwrap()
    };
    let normalized = sci_norm::normalize(&module, function.id, source).unwrap();
    Ok(serde_json::to_vec(&serde_json::json!({
        "unit": id,
        "fingerprints": normalized.fingerprints,
        "diagnostics": normalized.proof_blockers,
        "cache_key": key.digest(),
    }))?)
}

fn update(store: &mut Store, snapshot: &GitSnapshot, touched: &mut Vec<String>) -> BuildResult {
    store
        .update_git(
            snapshot,
            &context(snapshot),
            |path, bytes| {
                touched.push(path.to_owned());
                inspect(path, bytes)
            },
            resolve,
            |id, node, key| payload(&snapshot.files, id, node, key),
        )
        .unwrap()
}

fn compare(store: &Store, incremental: &BuildResult, head: &GitSnapshot) {
    let mut full = Store::open(":memory:").unwrap();
    let full_snapshot = GitSnapshot {
        base: None,
        changes: vec![],
        ..head.clone()
    };
    let rebuilt = update(&mut full, &full_snapshot, &mut Vec::new());
    assert_eq!(incremental.snapshot, rebuilt.snapshot);
    for digest in rebuilt.snapshot.artifacts.values() {
        let expected = full.artifact(digest).unwrap().unwrap();
        assert_eq!(store.artifact(digest).unwrap().unwrap(), expected);
    }
}

fn scenario(
    edit: impl FnOnce(&Path),
    worktree: bool,
    check: impl FnOnce(&BuildResult, &GitSnapshot, &[String]),
) {
    let repo = repo();
    let cache = tempfile::tempdir().unwrap();
    let cache_path = cache.path().join("cache.sqlite");
    let mut store = Store::open(&cache_path).unwrap();
    let base = GitSnapshot::read(repo.path(), None, REVISION, admissible).unwrap();
    update(&mut store, &base, &mut Vec::new());
    edit(repo.path());
    let head = if worktree {
        WORKTREE
    } else {
        record_tree(repo.path());
        REVISION
    };
    let head = GitSnapshot::read(repo.path(), Some(&base.revision), head, admissible).unwrap();
    let mut touched = Vec::new();
    let incremental = update(&mut store, &head, &mut touched);
    compare(&store, &incremental, &head);
    assert_eq!(
        Store::open(cache_path).unwrap().active_snapshot().unwrap(),
        Some(incremental.snapshot.clone())
    );
    check(&incremental, &head, &touched);
}

#[test]
fn added_file() {
    scenario(
        |repo| write(repo, "new.py", "def addition():\n    return 17\n"),
        false,
        |result, head, touched| {
            assert_eq!(head.changes, [Change::Added("new.py".into())]);
            assert_eq!(touched, ["new.py"]);
            assert!(result.rebuilt.contains("new.py::addition"));
        },
    );
}

#[test]
fn local_body_change_does_not_invalidate_dependents_or_siblings() {
    scenario(
        |repo| write(repo, "base.py", &BASE.replace("return 1", "return 2")),
        false,
        |result, _, touched| {
            assert_eq!(touched, ["base.py"]);
            assert!(result.rebuilt.contains("base.py::central"));
            assert!(!result.rebuilt.contains("base.py::unrelated"));
            assert!(!result.rebuilt.contains("left.py::left"));
        },
    );
}

#[test]
fn deleting_file_invalidates_importers_and_calls() {
    scenario(
        |repo| fs::remove_file(repo.join("base.py")).unwrap(),
        false,
        |result, head, _| {
            assert_eq!(head.changes, [Change::Deleted("base.py".into())]);
            assert!(result.invalidated.contains("base.py::central"));
            assert!(result.rebuilt.contains("left.py::left"));
            assert!(result.rebuilt.contains("main.py::main"));
        },
    );
}

#[test]
fn git_mv_invalidates_both_paths() {
    scenario(
        |repo| {
            git(repo, &["mv", "base.py", "renamed.py"]);
        },
        false,
        |result, head, _| {
            assert_eq!(
                head.changes,
                [Change::Renamed {
                    old: "base.py".into(),
                    new: "renamed.py".into()
                }]
            );
            assert!(
                result.changed_paths.contains("base.py")
                    && result.changed_paths.contains("renamed.py")
            );
            assert!(result.invalidated.contains("base.py::central"));
            assert!(result.rebuilt.contains("renamed.py::central"));
            assert!(result.rebuilt.contains("left.py::left"));
        },
    );
}

#[test]
fn changed_import_reaches_transitive_users() {
    scenario(
        |repo| {
            write(
                repo,
                "left.py",
                &LEFT.replace("import base", "import right"),
            )
        },
        false,
        |result, _, touched| {
            assert_eq!(touched, ["left.py"]);
            assert!(result.rebuilt.contains("main.py::main"));
            assert!(!result.rebuilt.contains("right.py::right"));
        },
    );
}

#[test]
fn central_export_change_invalidates_both_branches_and_join() {
    scenario(
        |repo| {
            write(
                repo,
                "base.py",
                &BASE.replace("central()", "central(new=0)"),
            )
        },
        false,
        |result, _, _| {
            for unit in ["left.py::left", "right.py::right", "main.py::main"] {
                assert!(result.rebuilt.contains(unit), "{unit}");
            }
        },
    );
}

#[test]
fn cyclic_imports_are_one_component_and_converge() {
    scenario(
        |repo| {
            write(
                repo,
                "base.py",
                &format!("import left\n# summary: v2\n{BASE}"),
            );
        },
        false,
        |result, _, _| {
            let components = strongly_connected_components(&result.snapshot.input);
            assert!(components.contains(&vec!["@base.py".into(), "@left.py".into()]));
            let hashes = dependency_digests(&result.snapshot.input);
            assert_eq!(hashes["@base.py"], hashes["@left.py"]);
            assert!(result.rebuilt.contains("main.py::main"));
        },
    );
}

#[test]
fn policy_change_rebuilds_every_unit() {
    scenario(
        |repo| write(repo, "policy.toml", "limit = 8\n"),
        false,
        |result, _, _| {
            assert_eq!(result.rebuilt.len(), result.snapshot.input.units.len());
        },
    );
}

#[test]
fn opaque_dependency_token_changes_only_affected_scope() {
    scenario(
        |repo| write(repo, "external.contract", "v2\n"),
        false,
        |result, _, touched| {
            assert_eq!(touched, ["external.contract"]);
            assert!(result.rebuilt.contains("opaque.py::opaque"));
            assert!(!result.rebuilt.contains("base.py::central"));
        },
    );
}

#[test]
fn resolving_previously_missing_dependency_invalidates_users() {
    scenario(
        |repo| write(repo, "plugin.py", "def value():\n    return 19\n"),
        false,
        |result, _, _| {
            assert!(result.rebuilt.contains("missing.py::plugin_value"));
            assert!(result.rebuilt.contains("plugin.py::value"));
        },
    );
}

#[test]
fn worktree_uses_staged_and_unstaged_content() {
    scenario(
        |repo| {
            write(repo, "base.py", &BASE.replace("return 1", "return 2"));
            git(repo, &["add", "base.py"]);
            write(repo, "base.py", &BASE.replace("return 1", "return 3"));
            write(
                repo,
                "right.py",
                &RIGHT.replace("import base", "import left"),
            );
        },
        true,
        |result, head, _| {
            assert_eq!(head.revision, WORKTREE);
            assert!(std::str::from_utf8(&head.files["base.py"])
                .unwrap()
                .contains("return 3"));
            assert!(
                result.changed_paths.contains("base.py")
                    && result.changed_paths.contains("right.py")
            );
        },
    );
}

#[test]
fn worktree_includes_untracked_admissible_paths_and_ignores_gitignore() {
    scenario(
        |repo| {
            write(repo, "new\tfile.py", "def local():\n    return 6\n");
            write(repo, "ignored.py", "def ignored():\n    return 0\n");
        },
        true,
        |result, head, _| {
            assert!(head.changes.contains(&Change::Added("new\tfile.py".into())));
            assert!(result.snapshot.input.files.contains_key("new\tfile.py"));
            assert!(!result.snapshot.input.files.contains_key("ignored.py"));
        },
    );
}

#[test]
fn rollback_before_publication_preserves_snapshot_and_retries_to_full_result() {
    let repo = repo();
    let cache = tempfile::tempdir().unwrap();
    let db = cache.path().join("cache.sqlite");
    let mut store = Store::open(&db).unwrap();
    let reader = Store::open(&db).unwrap();
    let base = GitSnapshot::read(repo.path(), None, REVISION, admissible).unwrap();
    let old = update(&mut store, &base, &mut Vec::new());
    write(
        repo.path(),
        "base.py",
        &BASE.replace("return 1", "return 8"),
    );
    record_tree(repo.path());
    let head = GitSnapshot::read(repo.path(), Some(&base.revision), REVISION, admissible).unwrap();
    let mut reference = Store::open(":memory:").unwrap();
    let full = update(&mut reference, &head, &mut Vec::new());
    let result = store.update_with_check(
        full.snapshot.input.clone(),
        &context(&head),
        &head.changes,
        |id, node, key| payload(&head.files, id, node, key),
        || {
            assert_eq!(
                reader.active_snapshot().unwrap(),
                Some(old.snapshot.clone())
            );
            assert!(reader.snapshot(&full.snapshot.id).unwrap().is_none());
            Err(Error::Invalid("simulated interruption".into()))
        },
    );
    assert!(matches!(result, Err(Error::Invalid(message)) if message == "simulated interruption"));
    let mut store = Store::open(db).unwrap();
    assert_eq!(store.active_snapshot().unwrap(), Some(old.snapshot));
    assert!(store
        .artifact(&full.snapshot.artifacts["base.py::central"])
        .unwrap()
        .is_none());
    let recovered = update(&mut store, &head, &mut Vec::new());
    compare(&store, &recovered, &head);
}

#[test]
fn consecutive_worktree_reads_reuse_unchanged_modified_files() {
    let repo = repo();
    let mut store = Store::open(":memory:").unwrap();
    let base = GitSnapshot::read(repo.path(), None, REVISION, admissible).unwrap();
    update(&mut store, &base, &mut Vec::new());
    write(
        repo.path(),
        "base.py",
        &BASE.replace("return 1", "return 10"),
    );
    let first = GitSnapshot::read(repo.path(), Some(&base.revision), WORKTREE, admissible).unwrap();
    update(&mut store, &first, &mut Vec::new());
    write(repo.path(), "new.py", "def addition():\n    return 17\n");
    let second =
        GitSnapshot::read(repo.path(), Some(&base.revision), WORKTREE, admissible).unwrap();
    let mut touched = Vec::new();
    let incremental = update(&mut store, &second, &mut touched);
    assert_eq!(touched, ["new.py"]);
    compare(&store, &incremental, &second);
}

#[test]
fn export_fixed_point_revisits_cycle_and_leaves_prior_state_if_unstable() {
    let repo = repo();
    write(repo.path(), "base.py", &format!("import left\n{BASE}"));
    let head = GitSnapshot::read(repo.path(), None, WORKTREE, admissible).unwrap();
    let mut store = Store::open(":memory:").unwrap();
    let mut input = update(&mut store, &head, &mut Vec::new()).snapshot.input;
    let original = input.clone();
    let recompute = |id: &str, exports: &BTreeMap<String, ExportDigests>| {
        let mut next = exports[id].clone();
        match id {
            "@base.py" => next.summary = "stable-v2".into(),
            "@left.py" => next.summary = exports["@base.py"].summary.clone(),
            "@main.py" => next.summary = exports["@left.py"].summary.clone(),
            _ => {}
        }
        Ok(next)
    };
    assert!(stabilize_exports(&mut input, ["@base.py".into()], 1, recompute).is_err());
    assert_eq!(input, original);
    let changed = stabilize_exports(&mut input, ["@base.py".into()], 10, recompute).unwrap();
    assert_eq!(
        changed.into_iter().collect::<Vec<_>>(),
        ["@base.py", "@left.py", "@main.py"]
    );
    assert_eq!(input.units["@main.py"].summary_digest, "stable-v2");
}
