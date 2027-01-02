//! What `Engine::few` finds for functions whose author later put a call in the place of a few lines.
//!
//!     few <root> <cache> <asks.jsonl>        one line of JSON for each ask
//! An ask is a pair of `bench/v5/helpers/mine.py`; the root is the repository just before the commit.
use sci_engine::helpers::Ask;
use sci_engine::lines::{self, Levels, Lines};
use sci_engine::model::{LINES, LINES_ORDER};
use sci_engine::{pair::Text, Engine, Functions};
use serde_json::{json, Value};

fn last(name: &str) -> &str {
    name.rsplit(['.', ':']).next().unwrap_or(name)
}

/// The same for functions taken by chance, that nobody is known to have shortened by a call: `n` of 8 to 200 lines, out of the tests.
fn any(lines: &Lines, root: &std::path::Path, functions: &Functions, id: &str, n: usize) {
    let tests = functions.tested();
    let order = |name: &str| blake3::hash(format!("{id} {name}").as_bytes()).to_hex().to_string();
    let mut some: Vec<(String, usize)> = (0..functions.docs.len())
        .filter(|d| !tests[*d] && (8..200).contains(&(functions.get(*d as u32).2.end_line - functions.get(*d as u32).2.start_line + 1)))
        .map(|d| (order(&format!("{} {}", functions.get(d as u32).0, functions.get(d as u32).2.name)), d))
        .collect();
    some.sort();
    for (i, (_, d)) in some.into_iter().take(n).enumerate() {
        let (path, _, function) = functions.get(d as u32);
        let Some(text) = Text::open(root, path) else { continue };
        let Some(side) = text.function(function.start, function.end) else { continue };
        let found = lines.few(&side, None, lines::READ, None);
        let code = |p: &str, a: u32, b: u32| Text::open(root, p).map(|t| t.source.get(a as usize..b as usize).unwrap_or("").chars().take(1500).collect::<String>());
        let rows: Vec<Value> = found
            .iter()
            .map(|x| {
                let (p, _, f) = functions.get(x.doc);
                json!({"path": p, "name": f.name, "at": [f.start_line, f.end_line], "lines": [x.lines.0, x.lines.1], "code": code(p, f.start, f.end),
                    "f": x.features.iter().map(|v| (f64::from(*v) * 1e4).round() / 1e4).collect::<Vec<_>>()})
            })
            .collect();
        let own = text.source.get(function.start as usize..function.end as usize).unwrap_or("");
        println!("{}", json!({"id": format!("{id}-{i}"), "random": true, "path": path, "name": function.name, "first": function.start_line, "code": own, "language": text.tree.lang.word(), "functions": functions.docs.len(), "found": rows}));
    }
}

/// What is said of the functions that hold the lines of a commit: `changed`: each path with the first and last of each run of new lines.
fn changed(lines: &Lines, root: &std::path::Path, functions: &Functions, ask: &Value) {
    for file in ask["changed"].as_array().into_iter().flatten() {
        let path = file[0].as_str().unwrap_or("");
        let runs: Vec<(u32, u32)> = file[1].as_array().into_iter().flatten().map(|r| (r[0].as_u64().unwrap_or(0) as u32, r[1].as_u64().unwrap_or(0) as u32)).collect();
        if sci_dup::is_test(path) {
            continue;
        }
        let Some(text) = Text::open(root, path) else { continue };
        let line = |at: u32| text.source.as_bytes()[..at as usize].iter().filter(|b| **b == b'\n').count() as u32 + 1;
        let all: Vec<u32> = text.tree.functions().collect();
        for node in all.iter().copied() {
            let at = |n: u32| { let n = text.tree.node(n); (line(n.start), line(n.end)) };
            let own = at(node);
            // A function inside another is asked about on its own.
            let holds = |r: &&(u32, u32)| r.0 <= own.1 && own.0 <= r.1;
            let mine: Vec<&(u32, u32)> = runs.iter().filter(holds).collect();
            let (Some(from), Some(to)) = (mine.iter().map(|r| r.0.max(own.0)).min(), mine.iter().map(|r| r.1.min(own.1)).max()) else { continue };
            let side = text.side(node);
            let clock = std::time::Instant::now();
            let told = lines.told(&side, Some((from, to)));
            let seconds = clock.elapsed().as_secs_f64();
            let part = |p: &str, a: u32, b: u32| Text::open(root, p).map(|t| t.source.get(a as usize..b as usize).unwrap_or("").chars().take(4000).collect::<String>());
            let rows: Vec<Value> = told.iter().take(3).map(|d| {
                let (p, _, f) = functions.get(d.doc);
                // Written by the same commit.
                let fresh = ask["changed"].as_array().into_iter().flatten().filter(|c| c[0] == p).flat_map(|c| c[1].as_array().into_iter().flatten()).any(|r| r[0].as_u64() <= Some(f.start_line.into()) && Some(f.end_line.into()) <= r[1].as_u64());
                json!({"path": p, "name": f.name, "at": [f.start_line, f.end_line], "lines": [d.lines.0, d.lines.1], "chance": d.chance, "fresh": fresh, "code": part(p, f.start, f.end)})
            }).collect();
            println!("{}", json!({"id": ask["id"], "path": path, "name": side.name, "at": [own.0, own.1], "new": [from, to], "seconds": seconds,  "functions": functions.docs.len(), "found": rows,
                "code": text.source.get(text.tree.node(node).start as usize..text.tree.node(node).end as usize).unwrap_or("").chars().take(8000).collect::<String>()}));
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = std::path::Path::new(&args[0]);
    let engine = Engine::open(root, Some(std::path::Path::new(&args[1]))).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    let lines = Lines::new(&engine, &functions);
    println!("{}", json!({"names": lines::NAMES.to_vec(), "functions": functions.docs.len()}));
    for ask in std::fs::read_to_string(&args[2]).unwrap().lines() {
        let ask: Value = serde_json::from_str(ask).unwrap();
        let get = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_owned();
        let number = |v: &Value| v.as_u64().unwrap_or(0) as u32;
        let id = &ask["id"];
        if ask["changed"].is_array() {
            changed(&lines, root, &functions, &ask);
            continue;
        }
        if let Some(n) = ask["random"].as_u64() {
            any(&lines, root, &functions, id.as_str().unwrap_or(""), n as usize);
            continue;
        }
        // All that is measured for one function of a commit, its new lines given: `at` its first and last line, `new` those of what is new.
        if ask["new"].is_array() {
            let Some(text) = Text::open(root, &get(&ask, "path")) else { continue };
            let line = |at: u32| text.source.as_bytes()[..at as usize].iter().filter(|b| **b == b'\n').count() as u32 + 1;
            let is = |n: &u32| { let n = text.tree.node(*n); (line(n.start), line(n.end)) == (number(&ask["at"][0]), number(&ask["at"][1])) };
            let Some(node) = text.tree.functions().find(is) else { continue };
            let found: Vec<Value> = lines.few(&text.side(node), Some((number(&ask["new"][0]), number(&ask["new"][1]))), lines::READ, None).iter().map(|x| {
                let (p, _, f) = functions.get(x.doc);
                json!({"path": p, "name": f.name, "lines": [x.lines.0, x.lines.1], "f": x.features.to_vec()})
            }).collect();
            println!("{}", json!({"id": id, "new": true, "found": found}));
            continue;
        }
        let (path, name) = (get(&ask, "path"), get(&ask, "name"));
        let Some(text) = Text::open(root, &path) else {
            println!("{}", json!({"id": id, "why": "file not read"}));
            continue;
        };
        let line = |n: u32| text.source.as_bytes()[..text.tree.node(n).start as usize].iter().filter(|b| **b == b'\n').count() as u32 + 1;
        let near = text.tree.functions().filter(|n| last(text.tree.name(*n)) == last(&name)).min_by_key(|n| line(*n).abs_diff(number(&ask["first"])));
        // Named otherwise by another reader: the one that holds the lines.
        let run = (number(&ask["run"][0]), number(&ask["run"][1]));
        let ends = |n: u32| text.source.as_bytes()[..text.tree.node(n).end as usize].iter().filter(|b| **b == b'\n').count() as u32 + 1;
        let near = near.filter(|n| line(*n) <= run.0 && run.1 <= ends(*n)).or_else(|| text.tree.functions().filter(|n| line(*n) <= run.0 && run.1 <= ends(*n)).min_by_key(|n| line(*n).abs_diff(number(&ask["first"]))));
        let Some(node) = near else {
            println!("{}", json!({"id": id, "why": "function not read"}));
            continue;
        };
        let side = text.side(node);
        let (helper, there) = (&ask["helper"], get(&ask["helper"], "path"));
        let right = functions
            .docs
            .iter()
            .enumerate()
            .filter(|(_, (f, _))| functions.files[*f as usize].0 == there)
            .map(|(d, _)| d as u32)
            .filter(|d| last(&functions.get(*d).2.name) == last(&get(helper, "name")) || functions.get(*d).2.start_line == number(&helper["first"]))
            .min_by_key(|d| functions.get(*d).2.start_line.abs_diff(number(&helper["first"])));
        let Some(right) = right else {
            println!("{}", json!({"id": id, "why": "helper not read"}));
            continue;
        };
        let place = |levels: &[f32]| {
            let mine = levels.get(right as usize).copied().unwrap_or(0.0);
            if mine > 0.0 { levels.iter().filter(|x| **x >= mine).count() } else { 0 }
        };
        let mut row = json!({"id": id, "language": text.tree.lang.word(), "functions": functions.docs.len()});
        for (key, only) in [("whole", None), ("run", Some(run))] {
            let mut levels = Levels { plain: vec![], meaning: vec![] };
            let started = std::time::Instant::now();
            lines.few(&side, only, lines::READ, Some(&mut levels));
            let long = started.elapsed().as_secs_f64();
            let started = std::time::Instant::now();
            let found = lines.few(&side, only, lines::READ, None);
            let short = started.elapsed().as_secs_f64();
            let mine = functions.get(right);
            let target = Text::open(root, mine.0);
            let target = target.as_ref().and_then(|t| t.function(mine.2.start, mine.2.end));
            let rows: Vec<Value> = found
                .iter()
                .map(|x| {
                    let (p, _, f) = functions.get(x.doc);
                    let twin = x.doc != right && target.as_ref().is_some_and(|t| {
                        f.statements == mine.2.statements && Text::open(root, p).is_some_and(|o| o.function(f.start, f.end).is_some_and(|s| lines::same(&s, t)))
                    });
                    json!({"path": p, "name": f.name, "at": [f.start_line, f.end_line], "lines": [x.lines.0, x.lines.1], "right": x.doc == right, "twin": twin,
                        // As the program says it, with the trees that are built in.
                        "order": LINES_ORDER.score(&x.features), "chance": LINES.chance(&x.features),
                        // Its text, for a reader.
                        "code": if key == "whole" { Text::open(root, p).map(|t| t.source.get(f.start as usize..f.end as usize).unwrap_or("").chars().take(1500).collect::<String>()) } else { None },
                        "f": x.features.iter().map(|v| (f64::from(*v) * 1e4).round() / 1e4).collect::<Vec<_>>()})
                })
                .collect();
            row[key] = json!({ "plain": place(&levels.plain), "meaning": place(&levels.meaning), "seconds": [long, short], "found": rows});
        }
        let ask = Ask { side: Some(&side), request: "", path: &path };
        let today = engine.suggest(&functions, &ask, 50, |_| true);
        let mine = functions.get(right);
        row["today"] = json!(today.iter().position(|h| h.path == mine.0 && h.name == mine.2.name).map_or(0, |i| i + 1));
        println!("{row}");
    }
}
