//! Take an import of a project out, and ask for the line back: what the hook would tell whoever writes that file.
//!
//!     imports <repo>...    a line for each pair of files: what stood there, what is told
use sci_engine::pair::Text;
use sci_engine::Engine;
use sci_fix::{import_line, Project};
use sci_uast::{Kind, Role};
use std::collections::BTreeMap;
use std::path::Path;

/// The statements of `text` that import something, `(first byte, last byte, text)`.
fn statements(text: &str) -> Vec<(usize, usize, String)> {
    let (mut out, mut at) = (Vec::new(), 0);
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        let (start, head) = (at, lines[i]);
        at += head.len();
        i += 1;
        let begins = ["from ", "import ", "import{", "use ", "pub use ", "const {", "const{"].iter().any(|h| head.starts_with(h));
        if !begins || head.starts_with("const") && !text[start..].split(';').next().unwrap_or("").contains("require(") {
            continue;
        }
        let closed = |t: &str| t.matches(['(', '{']).count() <= t.matches([')', '}']).count();
        while !closed(&text[start..at]) && i < lines.len() && at - start < 4000 {
            at += lines[i].len();
            i += 1;
        }
        out.push((start, at, text[start..at].trim_end().to_owned()));
    }
    out
}

/// Pairs asked of one project.
const MOST: usize = 200;

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
}

/// The functions of the top level of a file.
fn tops(root: &Path, path: &str) -> Vec<String> {
    let Some(text) = Text::open(root, path) else { return Vec::new() };
    let tree = &text.tree;
    let function = |n: &u32| match tree.node(*n).kind {
        Kind::Function => tree.child(*n, Role::Body).is_some(),
        Kind::Let => tree.with_role(*n, Role::Value).any(|v| tree.node(v).kind == Kind::Function),
        _ => false,
    };
    let name = |n: u32| if tree.node(n).kind == Kind::Let { tree.with_role(n, Role::Target).next().map(|t| tree.name(t)) } else { Some(tree.name(n)) };
    tree.tops().into_iter().filter(function).filter_map(name).filter(|n| n.len() > 2).map(str::to_owned).collect()
}

fn main() {
    for root in std::env::args().skip(1) {
        let cache = std::env::temp_dir().join(format!("sci-imports-{}", std::process::id()));
        let engine = Engine::open(Path::new(&root), Some(&cache)).expect("a project");
        let state = engine.refresh(|_, _| {}).expect("readable");
        let project = Project::new(&engine, &state);
        let mut functions: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for path in &project.paths {
            for name in tops(Path::new(&root), path) {
                functions.entry(name).or_default().push(path);
            }
        }
        let mut asked = Vec::new();
        for path in &project.paths {
            let Some(text) = project.beside(path) else { continue };
            // No import between two files of one package: a call that names no other tells it.
            if path.ends_with(".go") || path.ends_with(".kt") {
                let mut seen: Vec<&str> = Vec::new();
                for (at, _) in text.match_indices('(') {
                    let name = text[..at].rsplit(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap_or("");
                    let alone = !text[..at - name.len()].ends_with('.') && !text[..at - name.len()].ends_with("func ") && !text.contains(&format!(".{name}\n"));
                    let Some((name, from)) = functions.get_key_value(name).filter(|(_, f)| alone && f.len() == 1 && f[0] != path) else { continue };
                    if !seen.contains(&from[0]) {
                        seen.push(from[0]);
                        asked.push((from[0], path, name, "(as it is)".to_owned(), text.clone()));
                    }
                }
            }
            let all = statements(&text);
            let mut seen: Vec<&str> = Vec::new();
            for (_, _, said) in &all {
                // One name that only one file of the project has.
                let one = words(said).find_map(|w| functions.get_key_value(w).filter(|(_, f)| f.len() == 1 && f[0] != path));
                let Some((name, from)) = one.filter(|(_, f)| !seen.contains(&f[0])).map(|(n, f)| (n, f[0])) else { continue };
                seen.push(from);
                // Whatever else it takes from there would give the answer.
                let stem = from.rsplit('/').next().unwrap_or("").split('.').next().unwrap_or("");
                let own = |said: &str| words(said).any(|w| w == stem || functions.get(w).is_some_and(|f| f == &[from]));
                let mut without = String::new();
                let mut last = 0;
                for (start, end, _) in all.iter().filter(|s| own(&s.2)) {
                    without += &text[last..*start];
                    last = *end;
                }
                asked.push((from, path, name, said.clone(), without + &text[last..]));
            }
        }
        // Spread over the project: each is read as a project of its own.
        let step = asked.len().div_ceil(MOST).max(1);
        for (from, path, name, said, without) in asked.iter().step_by(step) {
            let over = Project::over(&engine, &state, &[(path, without)]);
            let (told, why) = match import_line(&over, from, path, &[name]) {
                Ok(line) => (Some(line.unwrap_or_default()), None),
                Err(why) => (None, Some(why)),
            };
            println!("{}", serde_json::json!({"repo": root, "from": from, "to": path, "name": name, "was": said, "known": project.imported_as(from), "told": told, "why": why}));
        }
        let _ = std::fs::remove_dir_all(&cache);
    }
}
