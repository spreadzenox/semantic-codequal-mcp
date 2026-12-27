//! What is found for questions whose answer is what a person called.
//!
//!     eval <dev> <directory of fetch.py> <cases.jsonl> <directory of commits> > candidates.jsonl
mod common;
use sci_engine::helpers::Ask;
use sci_engine::{pair::Text, Engine};
use common::{right, Index};
use sci_libs::api::{full, last};
use sci_libs::installed::Places;
use sci_libs::{rank, Libraries};
use sci_uast::{Kind, Lang, NodeId, Role};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

struct Case {
    kind: String,
    lang: Lang,
    repo: String,
    file: String,
    function: String,
    request: String,
    code: String,
    labels: Vec<String>,
    common: Vec<String>,
    note: Value,
}

fn flush_left(code: &str) -> String {
    let margin = code.len() - code.trim_start_matches([' ', '\t']).len();
    code.lines().map(|l| l.get(margin..).unwrap_or(l.trim_start())).collect::<Vec<_>>().join("\n")
}

fn answer(libs: &Libraries, index: &Index, case: &Case, engine: Option<(&Engine, &sci_engine::Functions)>, out: &mut Vec<Value>, spent: &mut Vec<f64>) {
    let lang = case.lang.family();
    let text = (!case.code.is_empty()).then(|| Text::read(&case.file, flush_left(&case.code))).flatten();
    let mut side = text.as_ref().and_then(Text::longest);
    if let Some(s) = &mut side {
        s.name.clone_from(&case.function);
    }
    let held: Vec<&String> = case.labels.iter().filter(|l| index.holds(l)).collect();
    let done: Vec<bool> = held
        .iter()
        .map(|l| side.as_ref().is_some_and(|s| sci_engine::helpers::called(&s.text.tree, s.node).contains(last(l))))
        .collect();
    let here = engine.filter(|_| case.kind != "asked").map_or_else(String::new, |(e, _)| std::fs::read_to_string(e.root().join(&case.file)).unwrap_or_default());
    let modes: &[(&str, bool, bool)] = match case.kind.as_str() {
        "comment" => &[("request", false, true)],
        "draft" | "asked" => &[("both", true, true), ("draft", true, false), ("request", false, true)],
        _ => &[("draft", true, false)],
    };
    for (mode, draft, request) in modes {
        if *draft && side.is_none() {
            continue;
        }
        let ask = Ask { side: side.as_ref().filter(|_| *draft), request: if *request { &case.request } else { "" }, path: &case.file };
        let t = Instant::now();
        let found = libs.candidates(&ask, Some(lang), engine.map(|e| e.1), &here);
        spent.push(t.elapsed().as_secs_f64() * 1000.0);
        let rows: Vec<Value> = found
            .iter()
            .map(|(_, e, f)| {
                let hit = held.iter().position(|l| right(l, e) || index.twin(l, e));
                json!({"n": full(e), "r": hit, "c": case.common.iter().any(|l| right(l, e)), "f": f.to_vec()})
            })
            .collect();
        let labels: Vec<Value> = held.iter().zip(&done).map(|(l, d)| json!([l, *draft && *d])).collect();
        out.push(json!({"kind": case.kind, "mode": mode, "lang": case.lang.word(), "repo": case.repo, "file": case.file, "function": case.function, "labels": labels, "missing": case.labels.len() - held.len(), "known": side.as_ref().filter(|_| *mode == "draft").map(sci_libs::answers::answered), "found": rows, "note": case.note}));
    }
}

fn functions(text: &Text) -> Vec<(String, NodeId)> {
    let parents = text.tree.parents();
    let all = text.tree.functions().filter(|f| text.tree.child(*f, Role::Body).is_some());
    all.map(|f| (sci_engine::record::name(&text.tree, &parents, f), f)).filter(|f| !f.0.is_empty()).collect()
}

/// What a commit replaced by a call: `(function as it was, labels)`, and functions it left alone.
fn commit(json: &Value) -> Vec<Case> {
    let mut out = Vec::new();
    for file in json["files"].as_array().into_iter().flatten() {
        let get = |k: &str| file[k].as_str().unwrap_or("").to_owned();
        let (path, before, after) = (get("path"), get("before"), get("after"));
        let (Some(a), Some(b)) = (Text::read(&path, before.clone()), Text::read(&path, after.clone())) else { continue };
        let (ia, ib) = (common::imports(&a.tree), common::imports(&b.tree));
        let (fa, fb) = (functions(&a), functions(&b));
        let all = |t: &Text, i| -> BTreeSet<String> { common::calls(&t.tree, 0, i).into_iter().collect() };
        let added: BTreeSet<String> = all(&b, &ib).difference(&all(&a, &ia)).cloned().collect();
        let own: BTreeSet<&str> = fa.iter().chain(&fb).map(|f| last(&f.0)).collect();
        let source = |t: &Text, n: NodeId| t.source[t.tree.node(n).start as usize..t.tree.node(n).end as usize].to_owned();
        let mut left = 0;
        for (name, f) in &fa {
            let code = source(&a, *f);
            if a.tree.node(*f).kind != Kind::Function || code.lines().count() < 3 || code.len() > 8000 {
                continue;
            }
            let old: BTreeSet<String> = common::calls(&a.tree, *f, &ia).into_iter().collect();
            let now = fb.iter().filter(|x| x.0 == *name).map(|x| x.1).next();
            let labels: BTreeSet<String> = match now {
                Some(n) if source(&b, n) == code => {
                    left += 1;
                    if left > 3 {
                        continue;
                    }
                    BTreeSet::new()
                }
                Some(n) => common::calls(&b.tree, n, &ib).into_iter().filter(|c| !old.contains(c)).collect(),
                // The helper is gone: its callers call something else.
                None => added.clone(),
            };
            let labels: Vec<String> = labels.into_iter().filter(|l| !own.contains(last(l))).collect();
            if labels.is_empty() && now.is_none_or(|n| source(&b, n) != code) || labels.len() > 4 {
                continue;
            }
            out.push(Case {
                kind: "commit".into(), lang: a.tree.lang, repo: json["repo"].as_str().unwrap_or("").into(), file: path.clone(), function: name.clone(), request: String::new(), code, labels, common: old.into_iter().collect(),
                note: json!({"sha": json["sha"], "message": json["message"], "gone": now.is_none()}),
            });
        }
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `NEAR=<dir>`: vectors taught without the libraries asked for.
    if let Some(dir) = std::env::var_os("NEAR") {
        sci_libs::near::read_from(Path::new(&dir)).unwrap();
    }
    let (dev, installed) = (PathBuf::from(&args[0]), PathBuf::from(&args[1]));
    let places = common::places(&installed);
    let cache = std::env::temp_dir().join("libs-cache");
    let mut by_repo: BTreeMap<String, Vec<Case>> = BTreeMap::new();
    for line in std::fs::read_to_string(&args[2]).unwrap().lines() {
        let v: Value = serde_json::from_str(line).unwrap();
        let get = |k: &str| v[k].as_str().unwrap_or("").to_owned();
        let many = |k: &str| v[k].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_owned)).collect();
        let lang = *Lang::ALL.iter().find(|l| l.word() == get("lang")).unwrap();
        by_repo.entry(format!("{}/{}", get("lang"), get("project"))).or_default().push(Case {
            kind: get("kind"), lang, repo: get("repo"), file: get("file"), function: get("function"), request: get("request"), code: get("code"), labels: many("labels"), common: many("common"), note: json!({"statements": v["statements"], "asked": v["id"], "agreed": v["agreed"], "request": v["request"]}),
        });
    }
    println!("{}", json!({"names": rank::NAMES.to_vec()}));
    let repos: Vec<(&String, &Vec<Case>)> = by_repo.iter().collect();
    let next = AtomicUsize::new(0);
    let all_langs: BTreeSet<Lang> = Lang::ALL.iter().map(|l| l.family()).collect();
    std::thread::scope(|s| {
        // Times are only true with `AT_ONCE=1`.
        for _ in 0..std::env::var("AT_ONCE").ok().and_then(|n| n.parse().ok()).unwrap_or(5) {
            s.spawn(|| {
                while let Some((repo, cases)) = repos.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let root = dev.join(repo);
                    for (link, to) in [("node_modules", "npm/node_modules"), ("vendor", "php/vendor")] {
                        if link == "node_modules" || repo.starts_with("php") {
                            let _ = std::os::unix::fs::symlink(installed.join(to), root.join(link));
                        }
                    }
                    let index_dir = std::env::temp_dir().join("libs-engine").join(repo.replace('/', "+"));
                    let engine = Engine::open(&root, Some(&index_dir)).unwrap();
                    let state = engine.refresh(|_, _| {}).unwrap();
                    let functions = engine.functions(&state);
                    let cold = Instant::now();
                    let libs = Libraries::of(&engine, &state, &places, &cache, Duration::from_secs(600)).unwrap();
                    let cold = cold.elapsed();
                    let warm = Instant::now();
                    let libs2 = Libraries::of(&engine, &state, &places, &cache, Duration::from_secs(600)).unwrap();
                    let warm = warm.elapsed();
                    drop(libs2);
                    let lang = cases[0].lang.family();
                    let (held, shelves) = libs.shelves(Some(lang));
                    let index = Index::new(&shelves);
                    let (mut out, mut spent) = (Vec::new(), Vec::new());
                    for case in *cases {
                        answer(&libs, &index, case, Some((&engine, &functions)), &mut out, &mut spent);
                    }
                    let text: String = out.iter().map(|v| format!("{v}\n")).collect();
                    print!("{text}");
                    spent.sort_by(f64::total_cmp);
                    eprintln!("{repo}: {} packages, {} without functions, {} library functions, {:.1} MB; opened cold {:.0} ms, warm {:.0} ms; asked {} times, median {:.1} ms, 95 % {:.1} ms", held.len() - 1, libs.silent.len(), shelves.len(), held.iter().map(|h| h.shelf.bytes()).sum::<usize>() as f64 / 1e6, cold.as_secs_f64() * 1e3, warm.as_secs_f64() * 1e3, spent.len(), spent.get(spent.len() / 2).unwrap_or(&0.0), spent.get(spent.len() * 95 / 100).unwrap_or(&0.0));
                }
            });
        }
    });
    // A commit is read alone: only the standard library is known.
    let empty = tempfile::tempdir().unwrap();
    let libs = Libraries::open(empty.path(), &all_langs, &[], &Places::default(), &cache, Duration::MAX).unwrap();
    let mut indexes: HashMap<Lang, Index> = HashMap::new();
    let mut spent = Vec::new();
    for path in std::fs::read_dir(Path::new(&args[3])).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")) {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        for case in commit(&v) {
            let lang = case.lang.family();
            let index = indexes.entry(lang).or_insert_with(|| Index::new(&libs.shelves(Some(lang)).1));
            let mut out = Vec::new();
            answer(&libs, index, &case, None, &mut out, &mut spent);
            for mut v in out {
                v["code"] = case.code.clone().into();
                println!("{v}");
            }
        }
    }
}
