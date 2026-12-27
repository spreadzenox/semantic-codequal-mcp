//! Ranks of the known answer, on the committed benches.
//!
//!     bench_find <repos dir> <queries.json> [k=v ...]
//!
//! `queries.json`: [{repo, code, file?, name, skip_file?, bench, lang}]. Weights: `word=1 title=2 b=0.8`.
use sci_find::{terms, Index, Weights, FIELD_NAMES};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        if p.is_symlink() || name == ".git" || name == "node_modules" {
            continue;
        }
        if p.is_dir() {
            walk(&p, out);
        } else if sci_langs::lang_of(&name, "").is_some() {
            out.push(p);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = Path::new(&args[0]);
    let queries: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(&args[1]).unwrap()).unwrap();
    let mut weights = Weights::default();
    for (k, v) in args[2..].iter().filter_map(|a| a.split_once('=')) {
        let v: f32 = v.parse().unwrap();
        match k {
            "b" => weights.b = v,
            "k1" => weights.k1 = v,
            _ => weights.field[FIELD_NAMES.iter().position(|(_, n)| *n == k).expect(k)] = v,
        }
    }
    let mut by_repo: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    for q in &queries {
        by_repo
            .entry(q["repo"].as_str().unwrap())
            .or_default()
            .push(q);
    }
    let mut ranks: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let (mut lines, mut read, mut built, mut asked) = (0usize, 0f64, 0f64, 0f64);
    for (repo, queries) in by_repo {
        let base = root.join(repo);
        let mut files = Vec::new();
        walk(&base, &mut files);
        let mut docs = Vec::new();
        let mut who = Vec::new();
        let t = Instant::now();
        for path in files {
            let Ok(source) = std::fs::read_to_string(&path) else {
                continue;
            };
            let rel = path
                .strip_prefix(&base)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let Some(tree) = sci_langs::read(&rel, &source) else {
                continue;
            };
            lines += source.lines().count();
            for f in tree.functions() {
                if !tree.name(f).is_empty() {
                    docs.push(terms::of(&tree, f, tree.name(f), &source));
                    who.push((rel.clone(), tree.name(f).to_owned()));
                }
            }
        }
        read += t.elapsed().as_secs_f64();
        let t = Instant::now();
        let index = Index::new(&docs, weights);
        built += t.elapsed().as_secs_f64();
        for q in queries {
            let code = q["code"].as_str().unwrap();
            let ext = q["ext"].as_str().unwrap_or("py");
            let tree = sci_langs::read(&format!("draft.{ext}"), code).unwrap();
            let Some(f) = tree.functions().max_by_key(|f| tree.node(*f).size) else {
                continue;
            };
            let t = Instant::now();
            let query = terms::of(&tree, f, tree.name(f), code);
            let found = index.search(&query, 1000, |d| {
                q["skip_file"].as_str() != Some(&who[d as usize].0)
            });
            asked += t.elapsed().as_secs_f64();
            let last = |n: &str| n.rsplit(['.', ':']).next().unwrap().to_owned();
            let rank = found.iter().position(|(d, _)| {
                let (file, name) = &who[*d as usize];
                last(name) == last(q["name"].as_str().unwrap())
                    && q["file"].as_str().is_none_or(|f| f == file)
            });
            ranks
                .entry(q["bench"].as_str().unwrap().into())
                .or_default()
                .push(rank.map_or(9999, |r| r + 1));
        }
    }
    for (bench, r) in &ranks {
        let at = |k: usize| r.iter().filter(|x| **x <= k).count();
        println!(
            "{bench:14} n={:3}  top1 {:3}  top5 {:3}  top10 {:3}  top20 {:3}  top50 {:3}",
            r.len(),
            at(1),
            at(5),
            at(10),
            at(20),
            at(50)
        );
    }
    println!(
        "{lines} lines, read {read:.2}s, index {built:.2}s, {:.1} ms per question",
        asked * 1e3 / queries.len() as f64
    );
}
