//! How a function that is added looks among those around it: the marks its
//! callers carry, its line of documentation, the spacing of the file.
use crate::call::above;
use crate::extract::Run;
use crate::project::{words, Project};
use crate::view::{line_end, line_start, slice};
use sci_engine::pair::Text;
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, NONE};
use std::collections::BTreeSet;

/// Without them the same lines do not compile, or run elsewhere.
const NEEDED: &[&str] = &["MainActor", "available", "RequiresApi", "RequiresPermission", "OptIn", "SupportedOSPlatform", "RequiresUnreferencedCode", "target_feature"];
/// Without them the compiler complains of what it was told to accept.
const QUIET: &[&str] = &["Suppress", "SuppressLint", "SuppressWarnings", "allow", "expect"];

/// The marks written on a declaration: `@MainActor`, `#[allow(dead_code)]`.
fn marks(text: &Text, node: NodeId) -> BTreeSet<String> {
    let (tree, source) = (&text.tree, &text.source);
    let start = tree.node(node).start as usize;
    let body = tree.child(node, Role::Body).map_or(tree.node(node).end, |b| tree.node(b).start) as usize;
    let head = &source[above(source, line_start(source, start))..body.max(start)];
    let mut out = BTreeSet::new();
    for open in ["@", "#[", "["] {
        for (at, _) in head.match_indices(open) {
            let rest = &head[at + open.len()..];
            let name = words(rest).next().filter(|w| rest.starts_with(*w)).unwrap_or("");
            let known = NEEDED.contains(&name) || QUIET.contains(&name) || open == "@" && name.ends_with("Actor");
            let line = &head[line_start(head, at)..at];
            if !known || line.trim_start().starts_with(['/', '*']) || open == "[" && head[..at].ends_with('#') {
                continue;
            }
            let mut depth = i32::from(open != "@");
            let mut end = name.len();
            for (i, c) in rest[name.len()..].char_indices() {
                if depth == 0 && (i > 0 || c != '(') { break; }
                depth += match c { '(' | '[' => 1, ')' | ']' => -1, _ => 0 };
                end = name.len() + i + c.len_utf8();
                if depth == 0 { break; }
            }
            out.insert(format!("{open}{}", &rest[..end]));
        }
    }
    out
}

fn needed(mark: &str) -> bool {
    let name = words(mark).next().unwrap_or("");
    !QUIET.contains(&name)
}

/// The marks that every caller has go with what they share. `host`: where the
/// function goes; what is written on a type around it is its own already.
pub fn carried(project: &Project, runs: &[Run], functions: &[Vec<NodeId>], host: NodeId) -> Result<Vec<String>, String> {
    let of = |r: &Run, inner: &[NodeId]| {
        let mut own: BTreeSet<String> = inner.iter().flat_map(|f| marks(r.text, *f)).collect();
        let mut at = r.text.parents[inner[inner.len() - 1] as usize];
        while at != NONE && (at > host || r.text.path != runs[0].text.path) {
            if r.text.tree.node(at).kind == Kind::Class {
                own.extend(marks(r.text, at).into_iter().filter(|m| needed(m)));
                // Its first declaration speaks for its extensions.
                if let Some((unit, class)) = project.class(r.text.tree.name(at)).filter(|_| r.text.tree.lang == Lang::Swift) {
                    if let Some(text) = project.text(&unit.path).as_ref() {
                        own.extend(marks(text, class.node).into_iter().filter(|m| needed(m)));
                    }
                }
            }
            at = r.text.parents[at as usize];
        }
        own
    };
    let all: Vec<BTreeSet<String>> = runs.iter().zip(functions).map(|(r, f)| of(r, f)).collect();
    // `@available(iOS 15, *)` here and `@available(iOS 16, *)` there.
    let name = |m: &String| words(m).next().unwrap_or("").to_owned();
    let every = |m: &String| all.iter().all(|a| a.contains(m));
    if let Some(m) = all[0].iter().find(|m| needed(m) && !every(m) && all.iter().all(|a| a.iter().any(|o| name(o) == name(m)))) {
        return Err(format!("their `{}` are not the same", name(m)));
    }
    Ok(all[0].iter().filter(|m| every(m)).cloned().collect())
}

/// Written on the line of the function, or above it.
pub fn marked(head: &str, marks: &[String], text: &Text, owner: NodeId, outer: &str) -> String {
    let line = slice(text, owner).lines().next().unwrap_or("");
    let before = text.source[line_start(&text.source, text.tree.node(owner).start as usize)..text.tree.node(owner).start as usize].to_owned() + line;
    marks.iter().rev().fold(head.to_owned(), |head, m| {
        let gap = if before.contains(m.as_str()) { " ".to_owned() } else { format!("\n{outer}") };
        format!("{m}{gap}{head}")
    })
}

/// The comment of each named function of the file, nothing where it has none.
fn comments(text: &Text) -> Vec<(usize, Option<String>)> {
    let (tree, source) = (&text.tree, &text.source);
    tree.functions().filter(|f| !tree.name(*f).is_empty() && !tree.node(*f).is(flag::LAMBDA)).map(|f| {
        let start = tree.node(f).start as usize;
        if tree.lang == Lang::Python {
            let doc = tree.child(f, Role::Body).and_then(|b| tree.children(b).next()).filter(|d| tree.node(*d).kind == Kind::Literal && tree.node(*d).op == Op::Str);
            return (start, doc.map(|d| slice(text, d).to_owned()));
        }
        let line = line_start(source, start);
        let mut from = above(source, line);
        let is = |l: &str| l.starts_with("//") || l.starts_with("/*") || l.starts_with('#') && !l.starts_with("#[") && !l.starts_with("#!");
        while from < line && !is(source[from..line_end(source, from)].trim()) { from = line_end(source, from); }
        let lines: Vec<&str> = source[from..line].lines().map(str::trim).take_while(|l| !l.starts_with('@') && !l.starts_with('[') && !l.starts_with("#[")).collect();
        (start, Some(lines.join("\n")).filter(|c| !c.is_empty()))
    }).collect()
}

/// Do most functions of the file say what they do?
pub fn said(text: &Text) -> bool {
    let all = comments(text);
    all.len() > 1 && all.iter().filter(|c| c.1.is_some()).count() * 2 >= all.len()
}

/// This line as the nearest documented function of the file has its own: above
/// the function, or, in Python, below its first line.
pub fn line(text: &Text, at: usize, outer: &str, name: &str, line: &str, width: usize) -> String {
    let all = comments(text);
    let near = all.iter().filter_map(|(start, c)| Some((start.abs_diff(at), c.as_ref()?))).min_by_key(|c| c.0).map(|c| c.1.as_str());
    let lang = text.tree.lang;
    if lang == Lang::Python {
        return format!("{outer}\"\"\"{}\"\"\"\n", line.replace('\\', "\\\\"));
    }
    let usual = match lang {
        Lang::Ruby => "#",
        Lang::Rust | Lang::Swift | Lang::CSharp => "///",
        Lang::Go | Lang::C | Lang::Cpp => "//",
        _ => "/**",
    };
    let near = near.unwrap_or(usual);
    let line = if lang == Lang::Go && words(line).next() != Some(name) {
        let mut rest = line.chars();
        format!("{name} {}{}", rest.next().map_or(String::new(), |c| c.to_lowercase().to_string()), rest.as_str())
    } else {
        line.to_owned()
    };
    let folded = |mark: &str| {
        let mut lines = vec![String::new()];
        for w in line.split_whitespace() {
            let last = lines.last().map_or(0, |l| l.chars().count());
            if last > 0 && outer.chars().count() + mark.len() + 1 + last + 1 + w.chars().count() > width.max(60) { lines.push(String::new()); }
            let last = lines.last_mut().unwrap();
            if !last.is_empty() { last.push(' '); }
            last.push_str(w);
        }
        lines.iter().map(|l| format!("{outer}{mark} {l}\n")).collect::<String>()
    };
    let first = near.lines().next().unwrap_or("");
    if first.starts_with("/*") {
        let open = if first.starts_with("/**") { "/**" } else { "/*" };
        let one = format!("{outer}{open} {line} */\n");
        return if near.contains('\n') || one.chars().count() > width.max(60) { format!("{outer}{open}\n{}{outer} */\n", folded(" *")) } else { one };
    }
    if first.contains("<summary>") {
        return format!("{outer}/// <summary>\n{}{outer}/// </summary>\n", folded("///"));
    }
    folded(["///", "//!", "//", "#"].into_iter().find(|m| first.starts_with(m)).unwrap_or(usual))
}

/// `T& a` as most of the file has it, or `T &a`.
pub fn stars(source: &str, written: &str, name: &str) -> String {
    let Some(before) = written.strip_suffix(name) else { return written.to_owned() };
    let ty = before.trim_end();
    let bare = ty.trim_end_matches(['*', '&']);
    let mark = &ty[bare.len()..];
    if mark.is_empty() {
        return written.to_owned();
    }
    let bytes = source.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'>';
    let (mut left, mut right) = (0, 0);
    for (i, _) in source.match_indices(['*', '&']) {
        let (a, b) = (if i > 0 { bytes[i - 1] } else { b' ' }, bytes.get(i + 1).copied().unwrap_or(b' '));
        let c = bytes.get(i + 2).copied().unwrap_or(b' ');
        left += usize::from(word(a) && b == b' ' && word(c));
        right += usize::from(a == b' ' && word(b) && b != b'>' && i > 1 && word(bytes[i - 2]));
    }
    let bare = bare.trim_end();
    if left > right { format!("{bare}{mark} {name}") } else { format!("{bare} {mark}{name}") }
}

/// Does the file leave an empty line above what a function gives?
pub fn airy(source: &str) -> bool {
    let (mut with, mut without, mut last, mut empty) = (0, 0, "", false);
    for line in source.lines().map(str::trim) {
        if line.is_empty() {
            empty = true;
            continue;
        }
        let first = last.is_empty() || last.ends_with(['{', ':', '(', ',']) || last.starts_with("if ") || last.starts_with("else") || last.starts_with("//") || last.starts_with('#') || last.starts_with('*');
        if (line.starts_with("return ") || line == "return;") && !first {
            if empty { with += 1; } else { without += 1; }
        }
        (last, empty) = (line, false);
    }
    with > 2 && with > without * 3
}

/// `( $a, $b )`, as WordPress writes it, where most of the file does.
pub fn padded(source: &str, list: &str) -> String {
    let wide = source.matches("( $").count() > source.matches("($").count();
    if wide && !list.is_empty() { format!(" {list} ") } else { list.to_owned() }
}

/// The last thing these statements do, when it is a call: what frees or puts back.
pub fn ends(r: &Run) -> Option<String> {
    let tree = &r.text.tree;
    let mut at = *r.nodes.last()?;
    while tree.node(at).kind == Kind::If && tree.child(at, Role::Else).is_none() {
        at = tree.children(tree.child(at, Role::Then)?).last()?;
    }
    let said = slice(r.text, at).split_whitespace().collect::<Vec<_>>().join(" ");
    (tree.node(at).kind == Kind::Call && said.chars().count() < 100).then_some(said)
}

/// A comment at the end of a line that holds what differs is about one of the places.
pub fn about_one(r: &Run, places: impl Iterator<Item = NodeId>, others: &[&Run]) -> Option<String> {
    let source = &r.text.source;
    let mark = if matches!(r.text.tree.lang, Lang::Python | Lang::Ruby) { " # " } else { " // " };
    let after = |source: &str, at: usize| source[at..line_end(source, at)].find(mark).map(|i| source[at + i..line_end(source, at)].trim().to_owned());
    places.filter_map(|p| after(source, r.text.tree.node(p).end as usize)).find(|c| {
        others.iter().any(|o| { let (a, b) = o.span(); !o.text.source[a..line_end(&o.text.source, b)].contains(c.as_str()) })
    })
}

/// What is said of a function beside that has most of the same lines.
pub const NEARLY: &str = "nearly does the same and would stay as it is";

/// A function of these files that has most of these lines together and keeps them:
/// `differ`: what the lines give as values.
pub fn nearly<'a>(runs: &[Run<'a>], differ: &[String]) -> Option<(&'a Text, NodeId)> {
    let base = &runs[0];
    let (from, to) = base.span();
    let packed = |l: &str| l.split_whitespace().collect::<String>();
    let long = |l: &&str| l.chars().filter(|c| c.is_alphanumeric()).count() > 5;
    let mut own: Vec<Vec<String>> = Vec::new();
    for l in base.text.source[from..to].lines().filter(long) {
        // What is before and after a value that differs.
        let held = differ.iter().filter(|d| !d.is_empty() && l.contains(d.as_str())).max_by_key(|d| d.len());
        own.push(match held {
            Some(d) => l.split(d.as_str()).map(packed).collect(),
            None => vec![packed(l)],
        });
    }
    own.sort();
    own.dedup();
    if own.len() < 3 {
        return None;
    }
    let is = |l: &str, parts: &Vec<String>| {
        let l = packed(l);
        if parts.len() == 1 { return l == parts[0]; }
        let mut at = 0;
        parts.iter().enumerate().all(|(i, p)| match l[at..].find(p.as_str()) {
            Some(k) if i > 0 || k == 0 => { at += k + p.len(); true }
            _ => false,
        }) && l.ends_with(parts[parts.len() - 1].as_str())
    };
    let mut seen: Vec<&str> = Vec::new();
    for r in runs {
        if seen.contains(&r.text.path.as_str()) { continue; }
        seen.push(&r.text.path);
        let (tree, source) = (&r.text.tree, &r.text.source);
        let gone: Vec<(usize, usize)> = runs.iter().filter(|x| x.text.path == r.text.path).map(Run::span).collect();
        for f in tree.functions().filter(|f| !tree.name(*f).is_empty()) {
            let (start, end) = (tree.node(f).start as usize, tree.node(f).end as usize);
            let mut at = line_start(source, start);
            let mut lines = Vec::new();
            while at < end {
                let next = line_end(source, at);
                if !gone.iter().any(|(a, b)| *a < next && at < *b) { lines.push(&source[at..next]); }
                if next == at { break; }
                at = next;
            }
            // Close to each other: a long function has a line of everything.
            let near = own.len() * 2 + 2;
            let known: Vec<Vec<usize>> = lines.iter().map(|l| (0..own.len()).filter(|i| is(l, &own[*i])).collect()).collect();
            let found = (0..lines.len()).filter(|i| !known[*i].is_empty()).map(|i| known[i..(i + near).min(lines.len())].iter().flatten().collect::<std::collections::BTreeSet<_>>().len()).max().unwrap_or(0);
            if found > 2 && found * 5 >= own.len() * 3 || found == own.len() {
                return Some((r.text, f));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_star_stands_where_the_file_has_it() {
        let left = "void f(const std::string& a, char* b) {\n    x = a & b;\n}\n";
        let right = "void f(const char *a, char **b);\n";
        assert_eq!(stars(left, "const std::string&cmd", "cmd"), "const std::string& cmd");
        assert_eq!(stars(left, "Options &opts", "opts"), "Options& opts");
        assert_eq!(stars(right, "char *cmd", "cmd"), "char *cmd");
        assert_eq!(stars(right, "int n", "n"), "int n");
    }

    #[test]
    fn a_list_is_padded_as_the_file_does() {
        assert_eq!(padded("f( $a ); g( $b, 1 );", "$x"), " $x ");
        assert_eq!(padded("f($a);", "$x"), "$x");
        assert_eq!(padded("f( $a );", ""), "");
    }

    #[test]
    fn a_line_is_written_as_its_neighbour() {
        let of = |path: &str, source: &str| line(&Text::read(path, source.into()).unwrap(), 0, "", "f", "What it does.", 80);
        assert_eq!(of("a.php", "<?php\n/**\n * Adds.\n *\n * @param int $a One.\n */\nfunction g($a) {}\n"), "/**\n * What it does.\n */\n");
        assert_eq!(of("a.ts", "/** Adds. */\nfunction g(a: number) {}\n"), "/** What it does. */\n");
        assert_eq!(of("a.cpp", "// Adds.\nvoid g(int a) {}\n"), "// What it does.\n");
        assert_eq!(of("a.go", "package a\n"), "// f what it does.\n");
        assert_eq!(of("a.py", "def g():\n    pass\n"), "\"\"\"What it does.\"\"\"\n");
    }
}
