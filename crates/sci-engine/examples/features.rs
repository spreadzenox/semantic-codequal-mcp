//! The numbers of the pairs drawn by `pairs`: one JSON array per line, in order.
//!
//!     features [--run] <pairs.jsonl> <dir of repositories>... > features.jsonl
use sci_engine::{pair, Engine};
use std::collections::HashMap;
use std::path::PathBuf;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let run = args.iter().any(|a| a == "--run");
    args.retain(|a| a != "--run");
    let pairs: Vec<serde_json::Value> = std::fs::read_to_string(&args[0])
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let mut repos: HashMap<(String, String), PathBuf> = HashMap::new();
    for dir in &args[1..] {
        let dir = PathBuf::from(dir);
        let lang = dir.file_name().unwrap().to_string_lossy().into_owned();
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            repos.insert((lang.clone(), e.file_name().to_string_lossy().into_owned()), e.path());
        }
    }
    let mut out: Vec<Option<String>> = vec![None; pairs.len()];
    let mut by_repo: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, p) in pairs.iter().enumerate() {
        by_repo.entry(p["repo"].as_str().unwrap()).or_default().push(i);
    }
    let started = std::time::Instant::now();
    let mut spent = 0.0;
    for (repo, list) in by_repo {
        let root = &repos.iter().find(|((_, r), _)| r == repo).unwrap().1;
        let cache = tempfile::tempdir().unwrap();
        let engine = Engine::open(root, Some(cache.path())).unwrap();
        let state = engine.refresh(|_, _| {}).unwrap();
        let functions = engine.functions(&state);
        let mut texts: HashMap<String, Option<pair::Text>> = HashMap::new();
        for i in &list {
            for side in ["a", "b"] {
                let path = pairs[*i][side]["path"].as_str().unwrap();
                texts.entry(path.into()).or_insert_with(|| {
                    let bytes = std::fs::read(root.join(path)).ok()?;
                    pair::Text::read(path, String::from_utf8_lossy(&bytes).into_owned())
                });
            }
        }
        for i in list {
            let side = |s: &str| {
                let x = &pairs[i][s];
                let path = x["path"].as_str()?;
                let line = x["start_line"].as_u64()? as u32;
                let (_, file) = functions.files.iter().find(|f| f.0 == path)?;
                let f = file.functions.iter().find(|f| f.start_line == line && f.name == x["name"].as_str().unwrap_or(""))?;
                texts[path].as_ref()?.function(f.start, f.end)
            };
            let (Some(a), Some(b)) = (side("a"), side("b")) else { continue };
            let t = std::time::Instant::now();
            let c = pair::compare(&a, &b, &functions.index);
            spent += t.elapsed().as_secs_f64();
            let verdict = if run { format!("{:?}", pair::execute(&a, &b, &sci_run::Budget::default())) } else { String::new() };
            out[i] = Some(serde_json::json!({"features": c.features.to_vec(), "verdict": verdict.chars().take(300).collect::<String>()}).to_string());
        }
    }
    println!("{}", serde_json::json!({"names": pair::NAMES.to_vec()}));
    for line in out {
        println!("{}", line.unwrap_or_else(|| "null".into()));
    }
    eprintln!("{} pairs, {:.1} s, {:.2} ms of comparison each", pairs.len(), started.elapsed().as_secs_f64(), spent * 1000.0 / pairs.len() as f64);
}
