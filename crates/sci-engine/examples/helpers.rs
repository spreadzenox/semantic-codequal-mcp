//! What `Engine::helpers` finds for drafts whose author called a helper.
//!
//!     helpers <dir of languages> <drafts.jsonl> > candidates.jsonl
use sci_engine::{helpers, pair, Engine};
use std::collections::BTreeMap;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut by_repo: BTreeMap<String, Vec<(usize, serde_json::Value)>> = BTreeMap::new();
    for (i, line) in std::fs::read_to_string(&args[1])
        .unwrap()
        .lines()
        .enumerate()
    {
        let d: serde_json::Value = serde_json::from_str(line).unwrap();
        let repo = format!(
            "{}/{}",
            d["lang"].as_str().unwrap(),
            d["repo"].as_str().unwrap()
        );
        by_repo.entry(repo).or_default().push((i, d));
    }
    println!("{}", serde_json::json!({"names": helpers::NAMES.to_vec()}));
    let (mut spent, mut asked) = (0.0, 0);
    for (repo, drafts) in by_repo {
        let root = std::path::Path::new(&args[0]).join(&repo);
        let cache = tempfile::tempdir().unwrap();
        let engine = Engine::open(&root, Some(cache.path())).unwrap();
        let state = engine.refresh(|_, _| {}).unwrap();
        let functions = engine.functions(&state);
        let graph = engine.calls(&state);
        for (i, d) in drafts {
            let get = |k: &str| d[k].as_str().unwrap_or("");
            let last = |n: &str| n.rsplit('.').next().unwrap_or(n).to_owned();
            let (path, own) = (get("file"), last(get("function")));
            // A method alone does not parse at its indentation.
            let code = get("code");
            let margin = code.len() - code.trim_start_matches([' ', '\t']).len();
            let code: Vec<&str> = code
                .lines()
                .map(|l| l.get(margin..).unwrap_or(l.trim_start()))
                .collect();
            let Some(text) = pair::Text::read(path, code.join("\n")) else {
                continue;
            };
            let Some(mut side) = text.longest() else {
                continue;
            };
            side.name = get("function").into();
            let lang = text.tree.lang.family();
            let t = std::time::Instant::now();
            let request = get("request");
            let nobody = helpers::Ask::default();
            let asks = [
                helpers::Ask {
                    side: Some(&side),
                    request,
                    path,
                },
                helpers::Ask {
                    side: Some(&side),
                    path,
                    ..nobody
                },
                helpers::Ask {
                    request,
                    path,
                    ..nobody
                },
                helpers::Ask { request, ..nobody },
            ];
            let keep = |doc: u32| {
                let (p, outline, f) = functions.get(doc);
                outline.lang.family() == lang && !(p == path && last(&f.name) == own)
            };
            let answers = asks.map(|ask| engine.helpers(&functions, &ask, keep));
            spent += t.elapsed().as_secs_f64();
            asked += 1;
            let helper = &d["helper"];
            let callees = graph.callees(path, get("function"));
            for (mode, found) in answers.into_iter().enumerate() {
                let rows: Vec<_> = found
                .iter()
                .map(|(doc, features)| {
                    let (p, _, f) = functions.get(*doc);
                    let right = helper[0] == p && last(&f.name) == last(helper[1].as_str().unwrap_or(""));
                    serde_json::json!({"path": p, "name": f.name, "right": right, "also": !right && callees.iter().any(|(q, n)| q == p && *n == last(&f.name)), "f": features.to_vec()})
                })
                .collect();
                let calls = helpers::called(&text.tree, side.node);
                let done = calls.contains(&last(helper[1].as_str().unwrap_or("?")));
                println!(
                    "{}",
                    serde_json::json!({"i": i, "mode": mode, "done": done, "lang": d["lang"], "repo": repo, "kind": d["kind"], "functions": functions.docs.len(), "found": rows})
                );
            }
        }
    }
    eprintln!(
        "{asked} drafts, {:.1} ms each",
        spent * 1000.0 / asked.max(1) as f64
    );
}
