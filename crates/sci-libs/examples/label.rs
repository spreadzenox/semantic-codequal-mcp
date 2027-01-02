//! Which functions of the standard libraries answers point to.
//!
//!     label entries                > what is said of each function, one line each, in the order of the packs
//!     label <questions of dump.py> > {"id", "links": [[numbers]], "calls": [[name, [numbers]]]}
mod common;
use common::right;
use sci_engine::pair::Text;
use sci_libs::api::{full, last, Entry};
use sci_uast::Lang;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::io::BufRead;

const ENDS: [(&str, &str, &str, &str, &str); 11] = [
    ("swift", "swift", "func ", "func f() {\n", "\n}"),
    ("python", "py", "", "", ""), ("javascript", "js", "function (", "function f() {\n", "\n}"), ("typescript", "ts", "function (", "function f() {\n", "\n}"), ("go", "go", "func ", "func f() {\n", "\n}"), ("rust", "rs", "fn ", "fn f() {\n", "\n}"),
    ("c", "c", ") {", "void f() {\n", "\n}"), ("cpp", "cpp", ") {", "void f() {\n", "\n}"), ("csharp", "cs", "class ", "class A { void f() {\n", "\n} }"), ("ruby", "rb", "", "", ""), ("php", "php", "", "<?php\n", ""),
];

fn main() {
    let arg = std::env::args().nth(1).expect("entries, or a file");
    let mut packs: HashMap<Lang, (Vec<Entry>, HashMap<String, Vec<usize>>)> = HashMap::new();
    for lang in [Lang::Python, Lang::TypeScript, Lang::Go, Lang::Rust, Lang::C, Lang::CSharp, Lang::Ruby, Lang::Php, Lang::Swift] {
        let bytes = std::fs::read(format!("{}/std/{}.bin", env!("CARGO_MANIFEST_DIR"), lang.word())).unwrap();
        let entries = sci_libs::unpack(&bytes).unwrap();
        let mut by: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, e) in entries.iter().enumerate() {
            by.entry(e.last().to_lowercase()).or_default().push(i);
            if arg == "entries" {
                println!("{}", json!({"lang": lang.word(), "i": i, "full": full(e), "name": e.name, "from": e.from, "signature": e.signature, "about": e.about, "asked": e.asked.iter().map(|a| &a.1).collect::<Vec<_>>(), "uses": e.uses}));
            }
        }
        packs.insert(lang, (entries, by));
    }
    if arg == "entries" {
        return;
    }
    let find = |lang: Lang, label: &str| -> Vec<usize> {
        let (entries, by) = &packs[&lang.family()];
        by.get(&last(label).to_lowercase()).into_iter().flatten().copied().filter(|i| right(label, &entries[*i])).collect()
    };
    for line in std::io::BufReader::new(std::fs::File::open(&arg).unwrap()).lines() {
        let q: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let word = q["lang"].as_str().unwrap();
        let lang = *Lang::ALL.iter().find(|l| l.word() == word).unwrap();
        let (_, end, defines, head, tail) = ENDS.iter().find(|e| e.0 == word).unwrap();
        let mut answers = Vec::new();
        for a in q["answers"].as_array().unwrap() {
            let links: Vec<Value> = a["links"].as_array().unwrap().iter().map(|l| json!([l, find(lang, l.as_str().unwrap())])).collect();
            let mut names = BTreeSet::new();
            for code in a["code"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|c| c.len() < 4000) {
                let bare = defines.is_empty() || !code.contains(defines) && !code.contains("function");
                let code = if bare && !(word == "php" && code.contains("<?")) { format!("{head}{code}{tail}") } else { code.to_owned() };
                if let Some(t) = Text::read(&format!("x.{end}"), code) {
                    names.extend(common::calls(&t.tree, 0, &common::imports(&t.tree)));
                }
            }
            let calls: Vec<Value> = names.iter().map(|n| (n, find(lang, n))).filter(|c| !c.1.is_empty()).take(24).map(|(n, f)| json!([n, f.len(), f.iter().take(12).collect::<Vec<_>>()])).collect();
            answers.push(json!({"ok": a["ok"], "score": a["score"], "size": a["size"], "links": links, "calls": calls, "named": names.len()}));
        }
        println!("{}", json!({"id": q["id"], "lang": word, "score": q["score"], "title": q["title"], "answers": answers}));
    }
}
