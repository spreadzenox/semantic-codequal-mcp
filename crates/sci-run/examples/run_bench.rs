//! What the interpreter says of pairs whose answer is known.
//!
//!     run_bench <repos dir> <repo,repo> [show=<word>] [only=<word>] [mutants=0]
//!
//! Reads `bench/depth_eval/` of the working directory. `show=Different` prints
//! the pairs with that verdict, `only=blind` keeps the pairs whose name says so.
use sci_run::{compare, Budget, Verdict};
use sci_uast::{Kind, NodeId, Role, Tree};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

#[path = "shared/mutants.rs"]
mod mutants;
use mutants::mutants;

/// Processor time of this thread: the machine is shared.
fn cpu_ms() -> f64 {
    let text = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap_or_default();
    text.split(' ').next().and_then(|n| n.parse::<f64>().ok()).unwrap_or(0.0) / 1e6
}

struct File {
    tree: Tree,
    source: String,
}

struct Pair<'a> {
    group: String,
    name: String,
    a: (&'a File, NodeId),
    b: (&'a File, NodeId),
}

fn read(path: &str, source: String) -> File {
    File { tree: sci_langs::read(path, &source).expect("known language"), source }
}

/// The function whose `def` is on `line`, counted from 1.
fn at_line(f: &File, line: usize) -> Option<NodeId> {
    let start: usize = f.source.split_inclusive('\n').take(line - 1).map(str::len).sum();
    let end = start + f.source[start..].find('\n').unwrap_or(0);
    f.tree
        .functions()
        .filter(|id| {
            let n = f.tree.node(*id);
            let body = f.tree.child(*id, Role::Body).map_or(n.end, |b| f.tree.node(b).start) as usize;
            (n.start as usize) < end && body >= start && !f.tree.name(*id).is_empty()
        })
        .filter(|id| f.source[start..end].contains(&format!("def {}", f.tree.name(*id))))
        .max_by_key(|id| f.tree.node(*id).start)
}

fn verb(v: &Verdict) -> &'static str {
    match v {
        Verdict::Equal { .. } => "Equal",
        Verdict::Different { .. } => "Different",
        Verdict::Mergeable { .. } => "Mergeable",
        Verdict::Same => "Same",
        Verdict::Hollow { .. } => "Hollow",
        Verdict::Unsupported { .. } => "Unsupported",
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = Path::new(&args[0]);
    let repos: Vec<&str> = args[1].split(',').collect();
    let option = |k: &str| args[2..].iter().filter_map(|a| a.split_once('=')).find(|(n, _)| *n == k).map(|(_, v)| v);
    let load = |f: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(format!("bench/depth_eval/{f}.json")).unwrap()).unwrap()
    };
    let text = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_owned();
    // Files first: the pairs borrow them.
    let (drafts, blind, tasks, labels) = (load("drafts"), load("blind_drafts"), load("blind_tasks"), load("review_labels"));
    let mut wanted: Vec<(String, String, Result<usize, String>, String)> = Vec::new(); // name, file, where, draft
    for d in drafts.as_array().unwrap() {
        if text(d, "category") == "reuse" && d["duplicates"].as_u64().unwrap_or(0) > 0 && repos.contains(&&*text(d, "repo")) {
            let file = format!("{}/{}", text(d, "repo"), text(d, "helper_file"));
            let name = format!("{}/{}", text(d, "task_id"), text(d, "label"));
            wanted.push((name, file, Err(text(d, "helper_name")), text(d, "code")));
        }
    }
    let rewrites = wanted.len();
    for d in blind.as_array().unwrap() {
        let id = text(d, "task_id");
        let t = tasks.as_array().unwrap().iter().find(|t| text(t, "task_id") == id).unwrap();
        if repos.contains(&&*text(t, "repo")) {
            let line = t["start_line"].as_u64().unwrap() as usize;
            wanted.push((id, format!("{}/{}", text(t, "repo"), text(t, "file")), Ok(line), text(d, "code")));
        }
    }
    let mut files: BTreeMap<String, File> = BTreeMap::new();
    let mut open = |path: &str| {
        if !files.contains_key(path) {
            let source = std::fs::read_to_string(root.join(path)).unwrap();
            files.insert(path.to_owned(), read(path, source));
        }
    };
    let mut by_hand = Vec::new();
    for (key, v) in labels.as_object().unwrap() {
        let parts: Vec<&str> = key.split('|').collect();
        if repos.contains(&parts[0]) {
            let place = |s: &str| {
                let (f, l) = s.rsplit_once(':').unwrap();
                (format!("{}/{f}", parts[0]), l.parse::<usize>().unwrap())
            };
            let (a, b) = (place(parts[1]), place(parts[2]));
            open(&a.0);
            open(&b.0);
            by_hand.push((text(v, "label"), key.clone(), a, b));
        }
    }
    wanted.iter().for_each(|w| open(&w.1));
    let written: Vec<File> = wanted.iter().map(|w| read("draft.py", w.3.clone())).collect();
    let mut pairs = Vec::new();
    for (i, (name, path, place, _)) in wanted.iter().enumerate() {
        let f = &files[path];
        let a = match place {
            Ok(line) => at_line(f, *line),
            Err(name) => f.tree.functions().find(|id| f.tree.name(*id) == name),
        };
        let d = &written[i];
        // The public function: the largest at the top level.
        let b = d.tree.children(0).filter(|c| d.tree.node(*c).kind == Kind::Function).max_by_key(|c| d.tree.node(*c).size);
        let (Some(a), Some(b)) = (a, b) else {
            println!("not found: {name}");
            continue;
        };
        let group = if i < rewrites { "rewrite" } else { "blind" };
        pairs.push(Pair { group: group.into(), name: name.clone(), a: (f, a), b: (d, b) });
    }
    for (label, key, a, b) in &by_hand {
        let (f, g) = (&files[&a.0], &files[&b.0]);
        match (at_line(f, a.1), at_line(g, b.1)) {
            (Some(x), Some(y)) => pairs.push(Pair { group: format!("label {label}"), name: key.clone(), a: (f, x), b: (g, y) }),
            _ => println!("not found: {key}"),
        }
    }
    // Functions drawn at random are not the same, whatever the labels missed.
    let all: Vec<(&File, &String, NodeId)> = files
        .iter()
        .flat_map(|(p, f)| f.tree.functions().map(move |id| (f, p, id)))
        .filter(|(f, _, id)| f.tree.node(*id).size > 25 && !f.tree.name(*id).is_empty())
        .collect();
    let mut seed = 7u64;
    let mut draw = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize
    };
    let random = option("random").map_or(600, |n| n.parse().unwrap());
    let mut tries = 0;
    let mut made = 0;
    while made < random && tries < random * 40 && !all.is_empty() {
        tries += 1;
        let (x, y) = (all[draw() % all.len()], all[draw() % all.len()]);
        let n = |f: &File, id| f.tree.with_role(id, Role::Param).count();
        if x.2 != y.2 && n(x.0, x.2) == n(y.0, y.2) && x.0.tree.name(x.2) != y.0.tree.name(y.2) {
            made += 1;
            let name = format!("{}:{}|{}:{}", x.1, x.0.tree.name(x.2), y.1, y.0.tree.name(y.2));
            pairs.push(Pair { group: "random".into(), name, a: (x.0, x.2), b: (y.0, y.2) });
        }
    }

    let budget = Budget::default();
    let mut table: BTreeMap<String, BTreeMap<&str, usize>> = BTreeMap::new();
    let mut causes: BTreeMap<String, usize> = BTreeMap::new();
    let (mut times, mut equal) = (Vec::new(), Vec::new());
    for p in &pairs {
        if option("only").is_some_and(|w| !p.group.contains(w) && !p.name.contains(w)) {
            continue;
        }
        let t = cpu_ms();
        let v = compare((&p.a.0.tree, p.a.1), (&p.b.0.tree, p.b.1), &budget);
        let ms = cpu_ms() - t;
        times.push((ms, p.name.clone()));
        *table.entry(p.group.clone()).or_default().entry(verb(&v)).or_default() += 1;
        if let (Verdict::Unsupported { what }, true) = (&v, p.group != "random") {
            *causes.entry(format!("{}: {what}", p.group)).or_default() += 1;
        }
        if option("show").is_some_and(|w| w == "all" || w == verb(&v)) && (p.group != "random" || option("only") == Some("random")) {
            println!("[{}] {} {ms:.0} ms\n    {}", p.group, p.name, serde_json::to_string(&v).unwrap());
        }
        if matches!(v, Verdict::Equal { .. }) {
            if matches!(&*p.group, "random" | "label no" | "label near") {
                println!("EQUAL [{}] {} {}", p.group, p.name, serde_json::to_string(&v).unwrap());
            } else {
                equal.push(p);
            }
        }
    }
    for (group, row) in &table {
        println!("{group:12} n={:3} {row:?}", row.values().sum::<usize>());
    }
    for (cause, n) in &causes {
        println!("  {n:3} {cause}");
    }
    times.sort_by(|a, b| a.0.total_cmp(&b.0));
    if !times.is_empty() {
        let q = |x: f64| times[((times.len() - 1) as f64 * x) as usize].0;
        println!("ms per pair: median {:.1}, p90 {:.1}, p99 {:.1}, max {:.1} ({})", q(0.5), q(0.9), q(0.99), q(1.0), times[times.len() - 1].1);
    }
    if option("mutants") == Some("0") {
        return;
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut score: BTreeMap<&str, usize> = BTreeMap::new();
    for p in equal {
        // Twelve identical rewrites would count one function twelve times.
        let shape = (p.a.0.tree.dump(p.a.1), p.b.0.tree.dump(p.b.1));
        if !seen.insert(shape) {
            continue;
        }
        for (what, tree) in mutants(&p.b.0.tree, p.b.1) {
            let v = compare((&p.a.0.tree, p.a.1), (&tree, p.b.1), &budget);
            *score.entry(verb(&v)).or_default() += 1;
            if matches!(v, Verdict::Equal { .. } | Verdict::Hollow { .. } | Verdict::Unsupported { .. }) {
                println!("ALIVE {} {what} {}", p.name, serde_json::to_string(&v).unwrap());
            }
        }
    }
    let total: usize = score.values().sum();
    let told = score.get("Different").unwrap_or(&0) + score.get("Mergeable").unwrap_or(&0);
    println!("mutants {total}: told apart {told} ({:.1} %) {score:?}", 100.0 * told as f64 / total.max(1) as f64);
}
