//! What a table of meanings learns from: every function of a directory, with
//! its terms, and with its documentation set apart.
//!
//!     meaning_corpus <dir> [most functions]   one JSON object a line
//!
//!     meaning_corpus --drafts <file.json>     the terms of `[{lang, d, c}]`
//!
//! `p` path, `n` name, `k` what holds it, `c` code, `a` comment above, `t`
//! terms; when it is documented, `d` what the documentation says first, `x`
//! and `s` the code and the terms once the documentation is gone, `w` the terms of `d`.
use sci_engine::{files, pair, record};
use sci_find::terms::Terms;
use sci_uast::{NodeId, Role, Tree};
use std::io::Write;

const CODE: usize = 4000;

fn cut(text: &str, most: usize) -> &str {
    let mut end = text.len().min(most);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The string a Python function starts with.
fn docstring(tree: &Tree, f: NodeId, source: &str) -> Option<(usize, usize)> {
    let body = tree.node(tree.child(f, Role::Body)?);
    let text = &source[body.start as usize..body.end as usize];
    let skipped = text.len() - text.trim_start_matches([' ', '\n', '\r', '\t', ':', 'r']).len();
    let text = &text[skipped..];
    let quote = ["\"\"\"", "'''"].into_iter().find(|q| text.starts_with(q))?;
    let end = text[3..].find(quote)? + 6;
    let start = body.start as usize + skipped;
    Some((start, start + end))
}

fn comment(line: &str) -> bool {
    let line = line.trim();
    ["//", "/*", "*", "--"].iter().any(|m| line.starts_with(m)) || line.ends_with("*/") || (line.starts_with('#') && !line.starts_with("#["))
}

/// First paragraph of a documentation, without its marks.
fn says(doc: &str) -> String {
    let mut out = String::new();
    for line in doc.lines() {
        let line = line.trim().trim_start_matches(['/', '*', '#', '!', '-', '"', '\'', ' ', '\t']).trim_end_matches(['*', '/', '"', '\'', ' ']);
        let mut bare = String::new();
        let mut tag = false;
        for c in line.chars() {
            match c {
                '<' => tag = true,
                '>' if tag => tag = false,
                _ if !tag => bare.push(c),
                _ => {}
            }
        }
        let bare = bare.trim();
        if bare.starts_with(['@', ':', '\\']) || bare.starts_with("Args") || bare.starts_with("Param") || bare.starts_with("Return") && bare.len() < 9 || bare.is_empty() {
            if out.is_empty() {
                continue;
            }
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(bare);
        if out.len() > 400 {
            break;
        }
    }
    out
}

struct Seen {
    id: NodeId,
    name: String,
    start: u32,
    end: u32,
    terms: Terms,
}

/// The functions of a file as `record::compute` lists them, and nothing else.
fn functions(tree: &Tree, parents: &[NodeId], source: &str) -> Vec<Seen> {
    let bodies = tree.functions().filter(|f| tree.child(*f, Role::Body).is_some());
    let named = bodies.map(|f| (f, record::name(tree, parents, f))).filter(|(_, name)| !name.is_empty());
    let seen = named.map(|(id, name)| Seen {
        terms: sci_find::terms::of(tree, id, &name, source),
        start: tree.node(id).start,
        end: tree.node(id).end,
        id,
        name,
    });
    seen.collect()
}

fn short(terms: &Terms) -> Vec<(u32, u8, u16)> {
    terms.iter().map(|(t, f, n)| (*t, *f as u8, *n)).collect()
}

/// Sentences and drafts, as `find` reads them.
fn drafts(path: &str) {
    let list: Vec<serde_json::Value> = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for draft in list {
        let get = |k: &str| draft[k].as_str().unwrap_or("");
        let ext = match get("lang") {
            "python" => "py",
            "typescript" => "ts",
            "javascript" => "js",
            "rust" => "rs",
            "csharp" => "cs",
            "kotlin" => "kt",
            "swift" => "swift",
            "ruby" => "rb",
            other => other,
        };
        let mut row = serde_json::json!({ "w": short(&sci_find::terms::of_words(get("d"))) });
        let text = pair::Text::read(&format!("draft.{ext}"), get("c").to_owned());
        if let Some(side) = text.as_ref().and_then(pair::Text::longest) {
            let node = side.text.tree.node(side.node);
            row["x"] = cut(&side.text.source[node.start as usize..node.end as usize], CODE).into();
            row["s"] = serde_json::json!(short(&side.terms));
        }
        writeln!(out, "{row}").unwrap();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args[0] == "--drafts" {
        return drafts(&args[1]);
    }
    let root = std::path::Path::new(&args[0]);
    let mut left: usize = args.get(1).map_or(usize::MAX, |n| n.parse().unwrap());
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for entry in files::list(root, std::path::Path::new("")).unwrap().files {
        let Ok(bytes) = std::fs::read(root.join(&entry.path)) else { continue };
        let source = String::from_utf8_lossy(&bytes).into_owned();
        if files::generated(&source) || bytes.iter().take(8000).any(|b| *b == 0) {
            continue;
        }
        let Some(tree) = sci_langs::read(&entry.path, &source) else { continue };
        let parents = tree.parents();
        let all = functions(&tree, &parents, &source);
        // The documentation of each function, and the file without any.
        let mut docs = Vec::new();
        let mut holds = Vec::new();
        for f in &all {
            let start = record::above(&source, f.start as usize);
            let line = source[..f.start as usize].rfind('\n').map_or(0, |n| n + 1);
            let mut ranges = Vec::new();
            let mut at = start;
            for text in source[start..line.max(start)].split_inclusive('\n') {
                if comment(text) {
                    ranges.push((at, at + text.len()));
                }
                at += text.len();
            }
            if let Some(range) = Some(f.id).filter(|_| entry.path.ends_with(".py")).and_then(|id| docstring(&tree, id, &source)) {
                ranges = vec![range];
            }
            docs.push(ranges);
            holds.push(record::holder(&tree, &parents, f.id).to_owned());
        }
        let mut gone: Vec<(usize, usize)> = docs.iter().flatten().copied().collect();
        gone.sort_unstable();
        let mut bare = String::new();
        let mut at = 0;
        for (a, b) in gone {
            if a >= at {
                bare.push_str(&source[at..a]);
                if source[a..b].starts_with(['"', '\'']) {
                    bare.push_str("pass");
                }
                at = b;
            }
        }
        bare.push_str(&source[at..]);
        let second = if docs.iter().all(Vec::is_empty) { None } else { sci_langs::read(&entry.path, &bare) };
        let second = second.map(|t| functions(&t, &t.parents(), &bare)).filter(|r| r.len() == all.len());
        for (i, f) in all.iter().enumerate() {
            if left == 0 {
                return;
            }
            left -= 1;
            let start = record::above(&source, f.start as usize);
            let mut row = serde_json::json!({
                "p": entry.path, "n": f.name, "k": holds[i],
                "c": cut(&source[f.start as usize..f.end as usize], CODE),
                "a": cut(&source[start..f.start as usize], 1500),
                "t": short(&f.terms),
            });
            let doc: String = docs[i].iter().map(|(a, b)| &source[*a..*b]).collect();
            let doc = says(&doc);
            if let Some(other) = second.as_ref().map(|r| &r[i]).filter(|g| !doc.is_empty() && g.name == f.name) {
                row["w"] = serde_json::json!(short(&sci_find::terms::of_words(&doc)));
                row["d"] = doc.into();
                row["x"] = cut(&bare[other.start as usize..other.end as usize], CODE).into();
                row["s"] = serde_json::json!(short(&other.terms));
            }
            writeln!(out, "{row}").unwrap();
        }
    }
}
