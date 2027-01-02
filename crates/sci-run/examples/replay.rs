//! Verdicts over a file of real pairs, one JSON object per line with `lang`
//! and `a.code`, `b.code`.
//!
//!     replay <pairs.jsonl> [lang=go] [show=<word of the verdict>] [self=1]
//!
//! `self=1` compares each function with itself: never `Different`.
use sci_run::{compare, Budget};
use sci_uast::{Kind, NodeId, Role, Tree};
use serde_json::Value;
use std::collections::BTreeMap;

/// The largest function of the snippet that is in no other.
fn main_function(tree: &Tree) -> Option<NodeId> {
    tree.functions().filter(|id| tree.child(*id, Role::Body).is_some()).max_by_key(|id| tree.node(*id).size)
}

fn read(lang: &str, code: &str) -> Option<(Tree, NodeId)> {
    let ext = match lang {
        "python" => "py",
        "javascript" => "js",
        "typescript" => "ts",
        "csharp" => "cs",
        "java" => "java",
        "kotlin" => "kt",
        "swift" => "swift",
        "ruby" => "rb",
        "rust" => "rs",
        other => other,
    };
    // Methods live in a class; PHP lives after its tag.
    let wrap = |inner: &str| match lang {
        "php" => format!("<?php class K {{\n{inner}\n}}"),
        "csharp" | "java" => format!("class K {{\n{inner}\n}}"),
        "javascript" | "typescript" => format!("class K {{\n{inner}\n}}"),
        _ => inner.to_owned(),
    };
    let bare = if lang == "php" { format!("<?php\n{code}") } else { code.to_owned() };
    let mut last = None;
    for source in [bare, wrap(code)] {
        let tree = sci_langs::read(&format!("x.{ext}"), &source)?;
        let broken = tree.nodes.iter().any(|n| n.kind == Kind::Unread);
        if let Some(f) = main_function(&tree) {
            if !broken {
                return Some((tree, f));
            }
            last = Some((tree, f));
        }
    }
    last
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let option = |k: &str| args[1..].iter().filter_map(|a| a.split_once('=')).find(|(n, _)| *n == k).map(|(_, v)| v);
    let text = std::fs::read_to_string(&args[0]).expect("readable file");
    let mut table: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    let mut causes: BTreeMap<String, usize> = BTreeMap::new();
    for (i, line) in text.lines().enumerate() {
        let row: Value = serde_json::from_str(line).expect("json");
        let lang = row["lang"].as_str().unwrap_or("");
        if option("lang").is_some_and(|l| l != lang) {
            continue;
        }
        let code = |side: &str| row[side]["code"].as_str().unwrap_or("").to_owned();
        let (Some(a), Some(b)) = (read(lang, &code("a")), read(lang, &code("b"))) else {
            *table.entry(lang.into()).or_default().entry("(unread)".into()).or_default() += 1;
            continue;
        };
        let b = if option("self").is_some() { &a } else { &b };
        let v = format!("{:?}", compare((&a.0, a.1), (&b.0, b.1), &Budget::default()));
        let word = v.split(' ').next().unwrap_or("").to_owned();
        if word == "Unsupported" {
            let what = v.split(" near ").next().unwrap_or("");
            let what: String = what.chars().map(|c| if c.is_ascii_digit() { '9' } else { c }).collect();
            *causes.entry(what.replace("999", "99")).or_default() += 1;
        }
        *table.entry(lang.into()).or_default().entry(word).or_default() += 1;
        if option("show").is_some_and(|w| v.contains(w)) {
            let b = if option("self").is_some() { String::new() } else { code("b") };
            println!("#### {} {lang}\n{}\n----\n{b}\n==> {}\n", i + 1, code("a"), v.chars().take(500).collect::<String>());
        }
    }
    for (lang, row) in &table {
        println!("{lang:12} n={:4} {row:?}", row.values().sum::<usize>());
    }
    let mut causes: Vec<_> = causes.into_iter().collect();
    causes.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    causes.iter().for_each(|(what, n)| println!("{n:5} {what}"));
}
