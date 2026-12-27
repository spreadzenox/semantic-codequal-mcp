//! What the answer to a request shows when the request describes a function the project has.
//!
//!     listed <repos dir> <queries.json>... > lists.jsonl
//!
//! `queries.json`: the search bench, [{repo, file, name, description}]. One line per question: where the
//! original stands among the functions that may do a part of the request, and among those its words find.
use sci_engine::helpers::Ask;
use sci_engine::Engine;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

const DEEP: usize = 12;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut by_repo: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for file in &args[1..] {
        let all: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        for q in all {
            by_repo.entry(q["repo"].as_str().unwrap().to_owned()).or_default().push(q);
        }
    }
    for (repo, questions) in by_repo {
        let root = Path::new(&args[0]).join(&repo);
        let cache = tempfile::tempdir().unwrap();
        let Ok(engine) = Engine::open(&root, Some(cache.path())) else {
            eprintln!("{repo}: not here");
            continue;
        };
        let state = engine.refresh(|_, _| {}).unwrap();
        let functions = engine.functions(&state);
        for q in questions {
            let text = |k: &str| q[k].as_str().unwrap_or("");
            let right = |path: &str, name: &str| path == text("file") && name.rsplit(['.', ':']).next() == text("name").rsplit(['.', ':']).next();
            let ask = Ask { request: text("description"), path: "", side: None };
            let parts = engine.suggest(&functions, &ask, DEEP, |_| true);
            let words = engine.find(&functions, "", text("description"), DEEP);
            println!(
                "{}",
                json!({
                    "bench": q["bench"], "repo": repo, "name": q["name"],
                    "parts": parts.iter().map(|h| json!([h.chance, right(&h.path, &h.name), format!("{}:{}", h.path, h.lines.0)])).collect::<Vec<_>>(),
                    "words": words.iter().map(|c| json!([c.close, right(&c.path, &c.name), format!("{}:{}", c.path, c.lines.0)])).collect::<Vec<_>>(),
                })
            );
        }
    }
}
