//! Input is a shuffled JSONL projection of sources and relative paths only.
//! The caller retains corpus IDs and reattaches them in input order.
use sci_core::{Engine, Tool};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, BufRead, BufReader, Write},
    path::{Component, Path},
    process::{Command, Stdio},
    time::Instant,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const POLICY: &str = "version = 1\nmode = \"enforce\"\nexclude = []\n";

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Case {
    Pair {
        left_path: String,
        right_path: String,
        left_source: String,
        right_source: String,
    },
    Diff {
        path: String,
        before_source: String,
        after_source: String,
    },
}

fn write(root: &Path, path: &str, source: &str) -> Result<()> {
    if !path.ends_with(".py")
        || path.contains(['\n', '\r', '"', '\\'])
        || Path::new(path)
            .components()
            .any(|c| !matches!(c,Component::Normal(s) if s!=".git"))
    {
        return Err("invalid path".into());
    }
    let file = root.join(path);
    fs::create_dir_all(file.parent().unwrap())?;
    fs::write(file, source)?;
    Ok(())
}

// Import the immutable base directly into a disposable fixture repository.
fn base(root: &Path, path: &str, source: &str) -> Result<()> {
    let mut child = Command::new("git")
        .current_dir(root)
        .args(["fast-import", "--quiet"])
        .stdin(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    writeln!(input,"commit refs/heads/base\ncommitter Fixture <fixture@localhost> 1700000000 +0000\ndata 4\nbase")?;
    for (p, s) in [(path, source), (".sci-gate.toml", POLICY)] {
        writeln!(input, "M 100644 inline {p}\ndata {}\n{s}", s.len())?;
    }
    drop(input);
    if !child.wait()?.success() {
        return Err("fixture import failed".into());
    }
    Ok(())
}

fn serve() -> Result<()> {
    for line in io::stdin().lock().lines() {
        let (root, name, args): (String, String, Value) = serde_json::from_str(&line?)?;
        let r = Engine::new(root)?.execute(Tool::parse(&name).unwrap(), args)?;
        println!("{}", json!({"response":r.json,"blocked":r.blocking}));
    }
    Ok(())
}

fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--serve") {
        return serve();
    }
    let mut child = Command::new(std::env::current_exe()?)
        .arg("--serve")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    for line in io::stdin().lock().lines() {
        let case: Case = serde_json::from_str(&line?)?;
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        if !Command::new("git")
            .args(["init", "-q"])
            .current_dir(root)
            .status()?
            .success()
        {
            return Err("git init failed".into());
        }
        fs::write(root.join(".sci-gate.toml"), POLICY)?;
        let mut call = |tool: Tool, args: Value| -> Result<(Value, f64)> {
            let msg = serde_json::to_string(&(root, tool.name(), args))?;
            let start = Instant::now();
            writeln!(stdin, "{msg}")?;
            stdin.flush()?;
            let mut line = String::new();
            stdout.read_line(&mut line)?;
            let ms = start.elapsed().as_secs_f64() * 1000.;
            Ok((serde_json::from_str(&line)?, ms))
        };
        match case {
            Case::Pair {
                left_path,
                right_path,
                left_source,
                right_source,
            } => {
                if left_path == right_path {
                    write(root, &left_path, &format!("{left_source}\n{right_source}"))?;
                } else {
                    write(root, &left_path, &left_source)?;
                    write(root, &right_path, &right_source)?;
                }
                let (r, _) = call(Tool::FindFactorizableDuplicates, json!({"repo":"app"}))?;
                let positives = r["response"]["data"]["findings"]
                    .as_array()
                    .map(|a| !a.is_empty());
                println!("{}", json!({"predicted":positives}));
            }
            Case::Diff {
                path,
                before_source,
                after_source,
            } => {
                write(root, &path, &after_source)?;
                base(root, &path, &before_source)?;
                let mut out = json!({});
                for mode in ["cold", "warm"] {
                    if mode == "warm" {
                        let cache = root.join(".git/sci-v1");
                        if cache.exists() {
                            fs::remove_dir_all(cache)?;
                        }
                        let (idx, _) =
                            call(Tool::IndexRepository, json!({"repo":"app","head":"base"}))?;
                        if idx["response"]["data"]["complete"] != true {
                            return Err(format!("base index failed {idx}").into());
                        }
                    }
                    let (r, ms) = call(
                        Tool::CheckDiff,
                        json!({"repo":"app","base":"base","head":"WORKTREE"}),
                    )?;
                    let timed_out = r["response"]["reason"]["code"] == "TIMEOUT";
                    if !timed_out && r["response"]["data"]["report_id"].is_null() {
                        return Err(format!("missing report {r}").into());
                    }
                    out[mode] = json!({"blocked":r["blocked"],"mode":mode,"latency_ms":ms,"timed_out":timed_out});
                }
                println!("{out}");
            }
        }
    }
    drop(stdin);
    if !child.wait()?.success() {
        return Err("engine failed".into());
    }
    Ok(())
}
