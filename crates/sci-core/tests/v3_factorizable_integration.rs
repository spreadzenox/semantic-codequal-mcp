use sci_core::{Engine, Tool};
use serde_json::{json, Value};
use std::{fs, process::Command};

fn function(name: &str) -> String {
    let conditions = (0..6)
        .map(|i| format!("    if True:\n        y = {i}\n"))
        .collect::<String>();
    format!("def {name}():\n    y = 0\n{conditions}    return y\n")
}

fn repo() -> (tempfile::TempDir, Engine) {
    let temp = tempfile::tempdir().unwrap();
    assert!(Command::new("git")
        .args(["init", "-q"])
        .current_dir(temp.path())
        .status()
        .unwrap()
        .success());
    let engine = Engine::new(temp.path()).unwrap();
    (temp, engine)
}

fn find(engine: &Engine) -> Value {
    engine
        .execute(
            Tool::FindFactorizableDuplicates,
            json!({"repo":"app","limit":1}),
        )
        .unwrap()
        .json["data"]
        .clone()
}

#[test]
fn same_and_cross_file_with_limit_and_replay() {
    let (dir, engine) = repo();
    let path = dir.path();
    fs::write(path.join("a.py"), function("a") + &function("b")).unwrap();
    let data = find(&engine);
    let first = &data["findings"][0];
    assert_eq!(first["proof_level"], "P4_DEMONSTRATED", "{data}");
    assert_eq!(first["branches"], json!([6, 6]));
    assert_eq!(first["boundaries"][1]["liveness_complete"], true);
    assert_ne!(first["witnesses"][0], first["witnesses"][1]);
    assert_eq!(data, find(&engine));
    fs::write(path.join("b.py"), function("c")).unwrap();
    assert_eq!(find(&engine)["truncated"], true);
    fs::write(path.join("a.py"), function("a")).unwrap();
    let cross = find(&engine);
    assert_eq!(cross["findings"][0]["right"]["path"], "b.py", "{cross}");
    assert_eq!(cross["truncated"], false);
}

#[test]
fn exclude_paths_effects_and_threshold_misses() {
    let (dir, engine) = repo();
    let root = dir.path();
    fs::create_dir(root.join("FiXtUrEs")).unwrap();
    fs::write(root.join("FiXtUrEs/b.py"), function("b")).unwrap();
    for change in [
        "    danger()",
        "    obj.x = 1",
        "    global y",
        "    return 3",
        "    a = values\n    a[0] = 3",
    ] {
        let source = (function("a") + &function("c"))
            .replace("    y = 0\n    if", &format!("{change}\n    if"));
        fs::write(root.join("a.py"), source).unwrap();
        assert_eq!(find(&engine)["findings"], json!([]), "{change}");
    }
    fs::write(root.join("a.py"), function("a")).unwrap();
    assert_eq!(find(&engine)["findings"], json!([]));
    let small = (function("a") + &function("b")).replace("    if True:\n        y = 5\n", "");
    fs::write(root.join("a.py"), small).unwrap();
    assert_eq!(find(&engine)["findings"], json!([]));
}

#[test]
fn gate_requires_a_new_complete_pair_under_the_base_policy() {
    use std::{io::Write, process::Stdio};
    let (dir, engine) = repo();
    let path = dir.path();
    let source = function("a");
    let policy = "version = 1\nmode = \"enforce\"\nunknown = \"block\"\n";
    let mut import = Command::new("git")
        .current_dir(path)
        .args(["fast-import", "--quiet"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stream = import.stdin.take().unwrap();
    writeln!(stream,"commit refs/heads/base\ncommitter Fixture <fixture@localhost> 1700000000 +0000\ndata 4\nbase").unwrap();
    for (p, s) in [("a.py", source.as_str()), (".sci-gate.toml", policy)] {
        writeln!(stream, "M 100644 inline {p}\ndata {}\n{s}", s.len()).unwrap();
    }
    drop(stream);
    assert!(import.wait().unwrap().success());
    fs::write(path.join("a.py"), source).unwrap();
    fs::write(path.join("b.py"), function("b")).unwrap();
    let gate = || {
        engine
            .execute(
                Tool::CheckDiff,
                json!({"repo":"app","base":"base","head":"WORKTREE"}),
            )
            .unwrap()
    };
    let result = gate();
    assert!(result.blocking, "{}", result.json);
    let data = find(&engine);
    assert_eq!(
        result.json["data"]["gates"][0]["fingerprint"],
        data["findings"][0]["fingerprint"]
    );
    assert_eq!(result.json["proof_level"], "P4_DEMONSTRATED");
    fs::write(path.join("bad.py"), "def broken(").unwrap();
    let incomplete = gate();
    assert_eq!(incomplete.json["verdict"], "UNKNOWN");
    assert!(!incomplete.blocking);
}

#[test]
fn tuple_returns_and_local_lambda_preserve_the_call_boundary() {
    let (dir, engine) = repo();
    let func = |name: &str| {
        format!("def {name}(x):\n    a = 0\n{}    twice = lambda v: v * 2\n    b = twice(a)\n    return (a, b)\n","    if x > 0:\n        a = a + 1\n".repeat(6))
    };
    fs::write(dir.path().join("a.py"), func("a") + &func("b")).unwrap();
    let data = find(&engine);
    assert_eq!(
        data["findings"][0]["helper"]["calls"][0], "return shared_1(x)",
        "{data}"
    );
}
