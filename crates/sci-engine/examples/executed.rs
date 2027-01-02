//! What executing would say of every candidate `find` reads, likely or not, and what it costs:
//!
//!     executed <directory of repositories> < asked.jsonl > executed.jsonl
//!
//! One line for each `{"key", "lang", "repo", "path", "code"}`; the steps are those of the interpreter.
//! With `"only": [path, name]`, no other candidate is executed.
use sci_engine::pair::{self, Text};
use sci_engine::{parallel, Engine};
use sci_run::{Budget, Coverage, Verdict};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Mutex;

const READ: usize = 12;

/// `executed pairs <directory of repositories> < pairs.jsonl`: for pairs `{"repo", "lang", "a": {"path", "start_line"}, "b"}`,
/// their numbers, the chance without a search, and how alike they do.
fn pairs(root: &Path) {
    let all: Vec<Value> = std::io::stdin().lines().map(|l| serde_json::from_str(&l.expect("text")).expect("a pair")).collect();
    let mut by_repo: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, p) in all.iter().enumerate() {
        by_repo.entry(p["repo"].as_str().expect("repo").to_owned()).or_default().push(i);
    }
    let homes: Vec<_> = std::fs::read_dir(root).expect("languages").flatten().map(|e| e.path()).collect();
    for (repo, list) in by_repo {
        let Some(root) = homes.iter().map(|h| h.join(&repo)).find(|p| p.exists()) else { continue };
        let cache = tempfile::tempdir().expect("a directory");
        let engine = Engine::open(&root, Some(cache.path())).expect("a repository");
        let functions = engine.functions(&engine.refresh(|_, _| {}).expect("read"));
        let out = parallel(&list, |i| {
            let text = |s: &str| Text::open(&root, all[*i][s]["path"].as_str()?);
            let (x, y) = (text("a")?, text("b")?);
            let line = |s: &str| all[*i][s]["start_line"].as_u64().map(|l| l as u32);
            let (m, n) = (x.at_line(line("a")?)?, y.at_line(line("b")?)?);
            let (a, b) = (x.side(m), y.side(n));
            let c = pair::compare(&a, &b, &functions.index);
            sci_run::steps();
            let t = sci_run::alike((&x.tree, m), (&y.tree, n), &Budget { worlds: 60, total: 100_000, ..Budget::default() }, 3);
            Some(json!({"i": i, "f": c.features.to_vec(), "told": sci_engine::model::CHANCE.chance(&c.features), "may": c.may_be_alike(),
                        "inverse": sci_find::way::inverse(a.name(), b.name()), "alike": [t.same, t.differ, t.outside, t.lonely, t.refused, t.outcomes, sci_run::steps()]}))
        });
        out.into_iter().flatten().for_each(|x| println!("{x}"));
    }
}

fn said(v: &Verdict) -> Value {
    let row = |kind: &str, worlds: u32, c: &Coverage, assuming: usize, parameters: usize, shared: usize| {
        json!({"kind": kind, "worlds": worlds, "branches": c.branches, "reached": c.reached, "operations": c.operations, "outcomes": c.outcomes,
               "assuming": assuming, "parameters": parameters, "shared": shared})
    };
    match v {
        Verdict::Same => json!({"kind": "same"}),
        Verdict::Different { input, left, right, .. } => json!({"kind": "different", "input": input, "left": left, "right": right}),
        Verdict::Unsupported { .. } => json!({"kind": "unsupported"}),
        Verdict::Hollow { worlds, coverage } => row("hollow", *worlds, coverage, 0, 0, 0),
        Verdict::Equal { worlds, coverage, assuming } => row("equal", *worlds, coverage, assuming.len(), 0, 0),
        Verdict::Mergeable { worlds, coverage, assuming, parameters, shared, .. } => row("mergeable", *worlds, coverage, assuming.len(), parameters.len(), *shared),
    }
}

fn main() {
    let root = std::env::args().nth(1).expect("a directory");
    if root == "pairs" {
        return pairs(Path::new(&std::env::args().nth(2).expect("a directory")));
    }
    // `SCI_MOST=3`: as the product does it.
    let most = std::env::var("SCI_MOST").ok().and_then(|n| n.parse().ok()).unwrap_or(u32::MAX);
    let mut by_repo: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for line in std::io::stdin().lines() {
        let q: Value = serde_json::from_str(&line.expect("text")).expect("a question");
        by_repo.entry(format!("{}/{}", q["lang"].as_str().expect("lang"), q["repo"].as_str().expect("repo"))).or_default().push(q);
    }
    for (repo, asked) in by_repo {
        let (root, cache) = (Path::new(&root).join(&repo), tempfile::tempdir().expect("a directory"));
        if !root.exists() {
            continue;
        }
        let engine = Engine::open(&root, Some(cache.path())).expect("a repository");
        let functions = engine.functions(&engine.refresh(|_, _| {}).expect("read"));
        let texts: Mutex<HashMap<String, std::sync::Arc<Option<Text>>>> = Mutex::default();
        let load = |path: &str| {
            let known = texts.lock().unwrap().get(path).cloned();
            known.unwrap_or_else(|| {
                let text = std::sync::Arc::new(Text::open(&root, path));
                texts.lock().unwrap().insert(path.to_owned(), text.clone());
                text
            })
        };
        let out = parallel(&asked, |q| {
            let (path, code) = (q["path"].as_str()?, q["code"].as_str()?);
            let draft = Text::draft(path, code)?;
            let side = draft.longest()?;
            let found = engine.find(&functions, path, code, READ);
            let list: Vec<Value> = found.iter().map(|c| {
                let other = load(&c.path);
                sci_run::steps();
                let wanted = q["only"].as_array().is_none_or(|o| o[0] == c.path.as_str() && o[1].as_str().is_some_and(|n| c.name.ends_with(n)));
                let mut alike = Value::Null;
                let run = other.as_ref().as_ref().filter(|_| wanted).and_then(|t| {
                    let node = t.at_line(c.lines.0)?;
                    let run = said(&pair::execute(&side, &t.side(node), &Budget { values: true, ..Budget::default() }));
                    let usual = sci_run::steps();
                    let x = sci_run::alike((&draft.tree, side.node), (&t.tree, node), &Budget { worlds: 60, total: 300_000, ..Budget::default() }, most);
                    alike = json!([x.same, x.differ, x.outside, x.lonely, x.refused, x.outcomes, sci_run::steps()]);
                    Some((run, usual))
                });
                let (run, steps) = run.unzip();
                json!({"path": c.path, "name": c.name, "lines": [c.lines.0, c.lines.1], "copies": c.copies, "close": c.close, "told": c.told, "chance": c.chance, "again": c.again,
                       "ran": c.compared.as_ref().is_some_and(|x| x.verdict.is_some()), "run": run, "steps": steps, "alike": alike,
                       "f": c.compared.as_ref().map(|x| x.features.to_vec())})
            }).collect();
            Some(json!({"key": q["key"], "found": list}))
        });
        out.into_iter().flatten().for_each(|x| println!("{x}"));
        eprintln!("{repo}: {}", asked.len());
    }
}
