//! What is shown for the questions of the evaluation, as the product shows it.
//!
//!     shown <dev> <directory of fetch.py> <cases.jsonl> > {"id", "lang", "agreed", "labels", "shown": [[name, chance, label it is]]}
mod common;
use common::{right, Index};
use sci_engine::helpers::Ask;
use sci_engine::Engine;
use sci_libs::api::full;
use sci_libs::Libraries;
use sci_uast::Lang;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let places = common::places(&args[1]);
    let mut by_repo: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for line in std::fs::read_to_string(&args[2]).unwrap().lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        by_repo.entry(format!("{}/{}", case["lang"].as_str().unwrap(), case["project"].as_str().unwrap())).or_default().push(case);
    }
    let cache = std::env::temp_dir().join("libs-cache");
    let mut spent = Vec::new();
    for (repo, cases) in by_repo {
        let root = args[0].join(&repo);
        let engine = Engine::open(&root, Some(&std::env::temp_dir().join("libs-engine").join(repo.replace('/', "+")))).unwrap();
        let state = engine.refresh(|_, _| {}).unwrap();
        let functions = engine.functions(&state);
        let libs = Libraries::of(&engine, &state, &places, &cache, Duration::from_secs(600)).unwrap();
        let lang = *Lang::ALL.iter().find(|l| repo.starts_with(&format!("{}/", l.word()))).unwrap();
        let (_, shelves) = libs.shelves(Some(lang.family()));
        let index = Index::new(&shelves);
        for case in cases {
            let labels: Vec<&str> = case["labels"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|l| index.holds(l)).collect();
            let ask = Ask { side: None, request: case["request"].as_str().unwrap(), path: case["file"].as_str().unwrap() };
            let start = Instant::now();
            let found = libs.suggest(&ask, Some(lang), Some(&functions), "", 5);
            spent.push(start.elapsed().as_secs_f64() * 1000.0);
            let shown: Vec<Value> = found.iter().map(|f| json!([full(&f.entry), f.chance, labels.iter().position(|l| right(l, &f.entry) || index.twin(l, &f.entry))])).collect();
            println!("{}", json!({"id": case["id"], "lang": case["lang"], "agreed": case["agreed"], "labels": labels, "shown": shown}));
        }
    }
    spent.sort_by(f64::total_cmp);
    eprintln!("{} questions, median {:.1} ms, 95 % {:.1} ms", spent.len(), spent[spent.len() / 2], spent[spent.len() * 95 / 100]);
}
