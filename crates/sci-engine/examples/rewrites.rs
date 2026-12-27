//! What `Engine::find` answers for functions of the project written again
//! without having seen them: is the original there, and what is measured on it?
//!
//!     rewrites <dir of languages> <drafts.jsonl | questions.json>... > candidates.jsonl
use sci_engine::{helpers, pair, Engine};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

const LISTED: usize = 12;

/// A name made of the first words of the request: the author's own would tell.
fn name_of(request: &str, ext: &str) -> String {
    const SMALL: &str = " a an the of to in for and or must should it its this that is are with by on from given f function method returns return ";
    let words: Vec<String> = request
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| w.len() > 1 && w.chars().all(|c| c.is_ascii_alphabetic()) && !SMALL.contains(&format!(" {} ", w.to_lowercase())))
        .take(3)
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() {
        return "draft".into();
    }
    if matches!(ext, "py" | "rb" | "rs" | "c" | "h") {
        return words.join("_");
    }
    let mut out = words[0].clone();
    for w in &words[1..] {
        out.push_str(&w[..1].to_uppercase());
        out.push_str(&w[1..]);
    }
    out
}

fn renamed(code: &str, from: &str, to: &str) -> String {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut out = String::new();
    let mut rest = code;
    while let Some(at) = rest.find(from) {
        let whole = !rest[..at].ends_with(word) && !rest[at + from.len()..].starts_with(word);
        out.push_str(&rest[..at]);
        out.push_str(if whole { to } else { from });
        rest = &rest[at + from.len()..];
    }
    out + rest
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut by_repo: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for file in &args[1..] {
        let text = std::fs::read_to_string(file).unwrap();
        let list: Vec<Value> = match serde_json::from_str(&text) {
            Ok(list) => list,
            Err(_) => text.lines().map(|l| serde_json::from_str(l).unwrap()).collect(),
        };
        for mut q in list {
            let get = |k: &str| q[k].as_str().unwrap_or("").to_owned();
            if q["bench"].is_null() {
                let last = get("function").rsplit('.').next().unwrap().to_owned();
                let ext = get("file").rsplit('.').next().unwrap().to_owned();
                let code = get("code");
                // A method alone does not parse at its indentation.
                let margin = code.len() - code.trim_start_matches([' ', '\t']).len();
                let code: Vec<&str> = code.lines().map(|l| l.get(margin..).unwrap_or(l.trim_start())).collect();
                let code = renamed(&code.join("\n"), &last, &name_of(&get("request"), &ext));
                q = json!({"set": "drafts", "repo": format!("{}/{}", get("lang"), get("repo")), "file": q["file"], "name": last, "ext": ext, "code": code});
            } else {
                q["set"] = q["bench"].clone();
            }
            let repo = q["repo"].as_str().unwrap().to_owned();
            by_repo.entry(repo).or_default().push(q);
        }
    }
    println!("{}", json!({"names": pair::NAMES.iter().chain(&helpers::NAMES).collect::<Vec<_>>()}));
    for (repo, questions) in by_repo {
        let root = std::path::Path::new(&args[0]).join(&repo);
        let cache = tempfile::tempdir().unwrap();
        let engine = Engine::open(&root, Some(cache.path())).unwrap();
        let state = engine.refresh(|_, _| {}).unwrap();
        let f = engine.functions(&state);
        for q in questions {
            let get = |k: &str| q[k].as_str().unwrap();
            let last = |n: &str| n.rsplit('.').next().unwrap_or(n).to_owned();
            let path = format!("draft.{}", get("ext"));
            let Some(text) = pair::Text::read(&path, get("code").into()) else { continue };
            let Some(side) = text.longest() else { continue };
            let lang = text.tree.lang.family();
            let ask = helpers::Ask { side: Some(&side), path: &path, ..Default::default() };
            let help: HashMap<(String, u32), Vec<f32>> = engine
                .helpers(&f, &ask, |doc| f.get(doc).1.lang.family() == lang)
                .into_iter()
                .map(|(doc, x)| ((f.get(doc).0.to_owned(), f.get(doc).2.start_line), x.to_vec()))
                .collect();
            let is = |path: &str, line: u32| {
                path == get("file") && f.files.iter().find(|x| x.0 == path).is_some_and(|x| x.1.functions.iter().any(|x| x.start_line == line && last(&x.name) == last(get("name"))))
            };
            let found: Vec<Value> = engine
                .find(&f, &path, get("code"), LISTED)
                .iter()
                .filter_map(|c| {
                    let right = is(&c.path, c.lines.0) || c.copies.iter().any(|(p, l)| is(p, *l));
                    let compared = c.compared.as_ref()?;
                    let help = help.get(&(c.path.clone(), c.lines.0)).cloned().unwrap_or(vec![-1.0; helpers::NAMES.len()]);
                    Some(json!({"path": c.path, "name": c.name, "line": c.lines.0, "right": right, "close": c.close, "pair": c.chance, "run": compared.verdict.as_ref().map(|v| format!("{v:?}").chars().take(40).collect::<String>()),
                        "f": compared.features.iter().chain(&help).collect::<Vec<_>>()}))
                })
                .collect();
            println!("{}", json!({"set": q["set"], "repo": repo, "file": get("file"), "name": get("name"), "code": get("code"), "found": found}));
        }
    }
}
