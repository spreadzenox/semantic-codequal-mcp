//! Rank of the original for blind rewrites: terms alone, then as `find` answers.
//!
//! Each place counts, a copy of the original above it too; the last columns
//! count the same code once, wherever it is.
//!
//!     search_bench <dir of languages> <questions.json>... [--dump functions.jsonl]
use sci_engine::{pair, Engine};
use sci_find::terms;
use std::collections::BTreeMap;
use std::io::Write;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut dump = args.iter().position(|a| a == "--dump").map(|at| {
        let path = args.remove(at + 1);
        args.remove(at);
        std::io::BufWriter::new(std::fs::File::create(path).unwrap())
    });
    let mut by_repo: BTreeMap<String, Vec<(usize, serde_json::Value)>> = BTreeMap::new();
    let mut all = 0;
    for file in &args[1..] {
        let list: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        for q in list {
            by_repo.entry(q["repo"].as_str().unwrap().into()).or_default().push((all, q));
            all += 1;
        }
    }
    // bench -> [n, lexical top1/top5/top20, model top1/top5, words top1/top5, the last two of each counted once]
    let mut sum: BTreeMap<String, [usize; 10]> = BTreeMap::new();
    for (repo, questions) in by_repo {
        let root = std::path::Path::new(&args[0]).join(&repo);
        let cache = tempfile::tempdir().unwrap();
        let engine = Engine::open(&root, Some(cache.path())).unwrap();
        let state = engine.refresh(|_, _| {}).unwrap();
        let f = engine.functions(&state);
        if let Some(out) = &mut dump {
            for d in 0..f.docs.len() as u32 {
                let (path, _, x) = f.get(d);
                let source = std::fs::read(root.join(path)).unwrap();
                let source = String::from_utf8_lossy(&source).into_owned();
                let code: String = source.get(x.start as usize..x.end as usize).unwrap_or("").chars().take(4000).collect();
                writeln!(out, "{}", serde_json::json!({"repo": repo, "path": path, "name": x.name, "code": code})).unwrap();
            }
        }
        for (i, q) in questions {
            let get = |k: &str| q[k].as_str().unwrap();
            let bench = get("bench").to_owned();
            let last = |n: &str| n.rsplit('.').next().unwrap_or(n).to_owned();
            let is = |path: &str, name: &str| path == get("file") && last(name) == last(get("name"));
            let path = format!("draft.{}", get("ext"));
            let Some(text) = pair::Text::read(&path, get("code").into()) else { continue };
            let Some(side) = text.longest() else { continue };
            let near = f.index.search(&side.terms, 100, |_| true);
            let lexical = near.iter().position(|(d, _)| { let (p, _, x) = f.get(*d); is(p, &x.name) });
            let found = engine.find(&f, &path, get("code"), 20);
            // Rank among places, then among distinct codes.
            let rank = |list: &[sci_engine::reuse::Candidate]| {
                let mut before = 0;
                for (i, c) in list.iter().enumerate() {
                    if is(&c.path, &c.name) {
                        return (Some(before), Some(i));
                    }
                    before += 1;
                    for (path, line) in &c.copies {
                        let there = f.docs.iter().enumerate().map(|(d, _)| f.get(d as u32)).find(|(p, _, x)| p == path && x.start_line == *line);
                        if there.is_some_and(|(p, _, x)| is(p, &x.name)) {
                            return (Some(before), Some(i));
                        }
                        before += 1;
                    }
                }
                (None, None)
            };
            let (model, model_once) = rank(&found);
            let asked = terms::of_words(get("description"));
            if let Some(out) = &mut dump {
                let list = |query: &terms::Terms| -> Vec<(u32, f32)> {
                    let most = f.index.most(query);
                    f.index.search(query, 1000, |_| true).into_iter().map(|(d, s)| (d, s / most)).collect()
                };
                writeln!(out, "{}", serde_json::json!({"repo": repo, "question": i, "code": list(&side.terms), "words": list(&asked)})).unwrap();
            }
            let words = engine.find(&f, "", get("description"), 20);
            let (words, words_once) = rank(&words);
            let s = sum.entry(bench.clone()).or_default();
            s[0] += 1;
            let top = |r: Option<usize>, n: usize| usize::from(r.is_some_and(|r| r < n));
            for (k, v) in [top(lexical, 1), top(lexical, 5), top(lexical, 20), top(model, 1), top(model, 5), top(words, 1), top(words, 5), top(model_once, 5), top(words_once, 5)].into_iter().enumerate() {
                s[k + 1] += v;
            }
            println!("{}", serde_json::json!({"i": i, "bench": bench, "repo": repo, "file": get("file"), "name": get("name"), "lexical": lexical, "model": model, "words": words, "model_once": model_once, "words_once": words_once,
                "chance": found.iter().find(|c| is(&c.path, &c.name)).and_then(|c| c.chance), "best": found.first().map(|c| (&c.name, c.chance))}));
        }
    }
    eprintln!("{:20} {:>4} | search 1/5/20 | model 1/5 | words 1/5 | once 5 5", "", "n");
    let mut total = [[0usize; 10]; 2];
    for (bench, s) in &sum {
        eprintln!("{bench:20} {:>4} | {:>3} {:>3} {:>3} | {:>3} {:>3} | {:>3} {:>3} | {:>3} {:>3}", s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7], s[8], s[9]);
        let t = &mut total[usize::from(bench.ends_with("short"))];
        t.iter_mut().zip(s).for_each(|(a, b)| *a += b);
    }
    for (name, s) in ["long", "short"].iter().zip(total) {
        eprintln!("{name:20} {:>4} | {:>3} {:>3} {:>3} | {:>3} {:>3} | {:>3} {:>3} | {:>3} {:>3}", s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7], s[8], s[9]);
    }
}
