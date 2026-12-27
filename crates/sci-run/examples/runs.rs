//! Share of the functions of a directory the interpreter can run: each is
//! compared with itself. `runs <most functions> <dir>...`, one line of JSON.
use sci_run::{compare, Budget, Verdict};
use sci_uast::{flag, Kind, Role};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let most: usize = args.next().and_then(|n| n.parse().ok()).expect("how many functions at most");
    let mut stack: Vec<PathBuf> = args.map(PathBuf::from).collect();
    let mut files = Vec::new();
    while let Some(at) = stack.pop() {
        if at.is_symlink() {
            continue;
        } else if at.is_dir() {
            stack.extend(std::fs::read_dir(at).into_iter().flatten().flatten().map(|e| e.path()));
        } else if sci_langs::lang_of(&at.to_string_lossy(), "").is_some() {
            files.push(at);
        }
    }
    files.sort();
    let mut trees = Vec::new();
    for path in &files {
        let Ok(source) = std::fs::read_to_string(path) else { continue };
        trees.extend(sci_langs::read(&path.to_string_lossy(), &source));
    }
    let all: Vec<_> = trees
        .iter()
        .flat_map(|t| t.functions().map(move |f| (t, f)))
        .filter(|(t, f)| {
            let node = t.node(*f);
            node.kind == Kind::Function && !node.is(flag::LAMBDA) && t.child(*f, Role::Body).is_some()
        })
        .collect();
    let mut said: BTreeMap<&str, usize> = BTreeMap::new();
    let mut why: BTreeMap<String, usize> = BTreeMap::new();
    // Evenly spread over the files.
    let step = all.len().div_ceil(most).max(1);
    let tried: Vec<_> = all.iter().step_by(step).collect();
    for side in &tried {
        let word = match compare(**side, **side, &Budget::default()) {
            Verdict::Equal { .. } => "equal",
            Verdict::Same => "same",
            Verdict::Hollow { .. } => "hollow",
            Verdict::Unsupported { what } => {
                *why.entry(what).or_default() += 1;
                "unsupported"
            }
            _ => "other",
        };
        *said.entry(word).or_default() += 1;
    }
    let mut why: Vec<_> = why.into_iter().collect();
    why.sort_by_key(|w| std::cmp::Reverse(w.1));
    why.truncate(15);
    println!("{}", serde_json::json!({"functions": all.len(), "tried": tried.len(), "said": said, "why": why}));
}
