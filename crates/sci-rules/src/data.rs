//! What files of data hold: JSON, YAML, TOML and SQL. A file of shell is
//! never read as code, so it holds nothing here; the commands of a YAML block
//! are read line by line, as data. A file that is written strangely gives
//! less, never something else.
use crate::facts::{Facts, Item, Lines, Made, Named, Query, Said, Shape, Table, Text};
use crate::{plain, read, sql};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Json,
    Yaml,
    Toml,
    Sql,
    Shell,
}

/// Files that a tool writes, or whose form a tool imposes.
const IMPOSED: &[&str] = &[
    "package.json", "package-lock.json", "composer.json", "tsconfig.json", "jsconfig.json", "manifest.json", "pnpm-lock.yaml", "pnpm-workspace.yaml", "deno.json", "bower.json", "Cargo.toml", "angular.json", "nx.json",
    "turbo.json",
];

/// The format of a path; `None` for what is not data people write.
pub fn format(path: &str) -> Option<Format> {
    let file = path.rsplit('/').next()?;
    let (_, extension) = file.rsplit_once('.')?;
    if IMPOSED.contains(&file) || file.contains("lock") || file.starts_with("tsconfig") {
        return None;
    }
    Some(match extension {
        "json" => Format::Json,
        "yml" | "yaml" => Format::Yaml,
        "toml" => Format::Toml,
        "sql" => Format::Sql,
        "sh" | "bash" | "zsh" => Format::Shell,
        _ => return None,
    })
}

pub fn facts(format: Format, source: &str) -> Facts {
    let mut out = Facts::default();
    match format {
        Format::Json => {
            // An expression of JavaScript, on the same lines.
            let source = format!("x={source}");
            if let Some(tree) = sci_langs::read("data.js", &source) {
                out = read::facts(&tree, &source);
                out.queries.clear();
                out.rules.clear();
                out.reads.clear();
                out.tables.iter_mut().filter(|t| t.name == "x").for_each(|t| t.name.clear());
            }
        }
        Format::Yaml => yaml(source, &mut out),
        Format::Toml => toml(source, &mut out),
        Format::Sql => queries(source, &mut out),
        // Shell is not read as code: no line of it is a table or a constant.
        Format::Shell => {}
    }
    out.sorted()
}

fn queries(source: &str, out: &mut Facts) {
    let line = |at: usize| source[..at].matches('\n').count() as u32 + 1;
    for (at, statement) in sql::statements(source).into_iter().filter(|(_, s)| sql::is(s)) {
        let lines = (line(at), line(at + statement.trim_end().len()));
        let (query, lists) = sql::read(statement);
        for list in lists {
            let lines = if list.shape == Shape::Columns { lines } else { (line(at + list.at), line(at + list.at)) };
            out.tables.push(Table { name: list.name, lines, shape: list.shape, items: list.items, shared: true, made: Made::Table, ordered: false, around: String::new(), local: false });
        }
        out.queries.push(Query { sql: query, name: String::new(), lines });
    }
}

/// A value without its quotes and what is said after it.
fn scalar(text: &str) -> String {
    let text = text.trim().trim_end_matches(',');
    if let Some(quote) = text.chars().next().filter(|c| matches!(c, '"' | '\'')) {
        let inner = &text[1..];
        return inner.find(quote).map_or(inner, |end| &inner[..end]).to_owned();
    }
    let text = text.split(" #").next().unwrap_or(text).trim();
    if text.starts_with(|c: char| c.is_ascii_digit()) && text.chars().all(|c| c.is_ascii_digit() || "._".contains(c)) {
        plain::number(text)
    } else if text == "~" {
        "null".into()
    } else {
        text.to_owned()
    }
}

/// `[a, "b"]`, or the same over several lines.
fn list(text: &str) -> Option<Vec<Item>> {
    let inner = text.trim().strip_prefix('[')?;
    let inner = &inner[..inner.rfind(']').unwrap_or(inner.len())];
    let lines = inner.lines().map(|l| if l.trim_start().starts_with('#') { "" } else { l });
    let parts = lines.collect::<Vec<_>>().join("\n");
    Some(parts.split(',').map(scalar).filter(|v| !v.is_empty() && !v.contains(['{', '['])).map(|key| Item { key, value: None }).collect())
}

fn push(name: &str, lines: Lines, items: Vec<Item>, around: &str, out: &mut Facts) {
    out.hold(items.iter().flat_map(|i| [Some(&i.key), i.value.as_ref()]).flatten().filter(|w| w.len() <= 80).map(String::as_str));
    if items.len() > 1 {
        let shape = if items.iter().any(|i| i.value.is_some()) { Shape::Map } else { Shape::Set };
        out.tables.push(Table { name: name.to_owned(), lines, shape, items, shared: true, made: Made::Table, ordered: false, around: around.to_owned(), local: false });
    }
}

fn said(name: &str, value: &str, line: u32, out: &mut Facts) {
    if let Some(kind) = read::kind(value) {
        out.said.push(Said { text: value.to_owned(), kind, name: name.to_owned(), lines: (line, line), key: false, local: false, compared: false, listed: false });
    }
}

struct Open {
    indent: usize,
    name: String,
    from: u32,
    to: u32,
    items: Vec<Item>,
    /// The `uses:` of the entry that holds this one, in a workflow step.
    uses: String,
}

fn yaml(source: &str, out: &mut Facts) {
    let mut stack: Vec<Open> = vec![Open { indent: 0, name: String::new(), from: 1, to: 1, items: Vec::new(), uses: String::new() }];
    // The keys whose value may be what follows, each with its indentation.
    let mut keys: Vec<(usize, String)> = Vec::new();
    let above = |keys: &[(usize, String)], at: usize| keys.iter().rev().find(|k| k.0 < at).map_or_else(String::new, |k| k.1.clone());
    // A text over several lines: its indentation, its first line.
    let mut block: Option<(usize, u32, String)> = None;
    let close = |stack: &mut Vec<Open>, indent: usize, out: &mut Facts| {
        while stack.last().is_some_and(|o| o.indent > indent) {
            let open = stack.pop().expect("just seen");
            // The inputs of a step are the inputs of its action, said by its `uses:`.
            let around = (open.name == "with").then(|| stack.iter().rev().find(|o| !o.uses.is_empty()).map_or(String::new(), |o| o.uses.clone())).unwrap_or_default();
            push(&open.name, (open.from, open.to), open.items, &around, out);
        }
    };
    let ended = |block: &mut Option<(usize, u32, String)>, out: &mut Facts| {
        if let Some((_, from, text)) = block.take() {
            shell(&text, from, out);
        }
    };
    for (n, raw) in source.lines().enumerate() {
        let line = n as u32 + 1;
        let text = raw.trim_start();
        let indent = raw.len() - text.len();
        if let Some((outer, _, body)) = &mut block {
            if text.is_empty() || indent > *outer {
                body.push_str(raw);
                body.push('\n');
                continue;
            }
        }
        ended(&mut block, out);
        if text.is_empty() || text.starts_with('#') || text.starts_with("---") {
            continue;
        }
        let (mut at, mut text) = (indent, text);
        while let Some(rest) = text.strip_prefix("- ") {
            // A list is one level deeper than its key, wherever it is written.
            close(&mut stack, at + 1, out);
            if stack.last().is_none_or(|o| o.indent < at + 1) {
                stack.push(Open { indent: at + 1, name: above(&keys, at + 1), from: line, to: line, items: Vec::new(), uses: String::new() });
            }
            let trimmed = rest.trim_start();
            at += 2 + rest.len() - trimmed.len();
            text = trimmed;
            if key(text).is_none() {
                let open = stack.last_mut().expect("just pushed");
                open.to = line;
                open.items.push(Item { key: scalar(text), value: None });
                said(&open.name, &scalar(text), line, out);
                text = "";
            } else {
                // Each element is a table of its own.
                close(&mut stack, at.saturating_sub(1), out);
            }
        }
        let Some((name, value)) = key(text) else { continue };
        close(&mut stack, at, out);
        if stack.last().is_none_or(|o| o.indent < at) {
            stack.push(Open { indent: at, name: above(&keys, at), from: line, to: line, items: Vec::new(), uses: String::new() });
        }
        let value = value.trim();
        let open = stack.last_mut().expect("never empty");
        open.to = line;
        keys.retain(|k| k.0 < at);
        keys.push((at, name.clone()));
        if value.starts_with(['|', '>']) {
            block = Some((at, line + 1, String::new()));
        } else if let Some(items) = list(value) {
            push(&name, (line, line), items, "", out);
        } else if !value.is_empty() && !value.starts_with(['#', '{', '&', '*']) {
            said(&name, &scalar(value), line, out);
            let uses = (name == "uses").then(|| scalar(value));
            open.items.push(Item { key: name, value: Some(scalar(value)) });
            if let Some(uses) = uses {
                open.uses = uses;
            }
        }
    }
    ended(&mut block, out);
    while let Some(open) = stack.pop() {
        let around = (open.name == "with").then(|| stack.iter().rev().find(|o| !o.uses.is_empty()).map_or(String::new(), |o| o.uses.clone())).unwrap_or_default();
        push(&open.name, (open.from, open.to), open.items, &around, out);
    }
}

/// `name: value` and `name:`, not `http://`.
fn key(text: &str) -> Option<(String, &str)> {
    let end = if let Some(quote) = text.chars().next().filter(|c| matches!(c, '"' | '\'')) {
        let end = 1 + text[1..].find(quote)? + 1;
        text[end..].starts_with(':').then_some(end)?
    } else {
        text.match_indices(':').map(|(i, _)| i).find(|i| text[i + 1..].is_empty() || text[i + 1..].starts_with(' '))?
    };
    Some((text[..end].trim_matches(['"', '\'']).to_owned(), &text[end + 1..]))
}

fn toml(source: &str, out: &mut Facts) {
    let mut open = Open { indent: 0, name: String::new(), from: 1, to: 1, items: Vec::new(), uses: String::new() };
    let mut lines = source.lines().enumerate();
    while let Some((n, raw)) = lines.next() {
        let line = n as u32 + 1;
        let text = raw.trim();
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        if text.starts_with('[') && !text.contains('=') {
            let name = text.trim_matches(['[', ']', ' ']).to_owned();
            let done = std::mem::replace(&mut open, Open { indent: 0, name, from: line, to: line, items: Vec::new(), uses: String::new() });
            push(&done.name, (done.from, done.to), done.items, "", out);
            continue;
        }
        let Some((name, value)) = text.split_once('=') else { continue };
        let name = name.trim().trim_matches('"').to_owned();
        let mut value = value.trim().to_owned();
        let mut end = line;
        if value.starts_with('[') {
            while value.matches('[').count() > value.matches(']').count() {
                let Some((n, more)) = lines.next() else { break };
                end = n as u32 + 1;
                value = format!("{value}\n{more}");
            }
            push(&name, (line, end), list(&value).unwrap_or_default(), "", out);
        } else if !value.starts_with('{') {
            let value = scalar(&value);
            said(&name, &value, line, out);
            open.items.push(Item { key: name, value: Some(value) });
        }
        open.to = end;
    }
    push(&open.name, (open.from, open.to), open.items, "", out);
}

/// Commands: the words of each are a list, `NAME=value` a constant. A text
/// of several lines that is a script: its commands are no table.
fn shell(source: &str, first: u32, out: &mut Facts) {
    let mut lines = source.lines().enumerate().peekable();
    // The same command several times with one word changed is a table too, but
    // of a kind nobody would write otherwise: one command on its own, not the
    // lines of a script.
    let script = {
        let mut count = 0usize;
        let mut continued = false;
        for raw in source.lines() {
            let text = raw.trim();
            if !continued && !text.is_empty() && !text.starts_with('#') {
                count += 1;
            }
            continued = text.ends_with('\\');
        }
        count > 1
    };
    let mut seen = BTreeMap::<String, u32>::new();
    while let Some((n, raw)) = lines.next() {
        let from = first + n as u32;
        let mut to = from;
        let mut text = raw.trim().to_owned();
        if text.starts_with('#') {
            continue;
        }
        while text.ends_with('\\') {
            text.pop();
            let Some((n, more)) = lines.next() else { break };
            to = first + n as u32;
            text.push_str(more.trim());
        }
        let words = split(&text);
        let Some(head) = words.first() else { continue };
        let assigned = words.iter().find(|w| !matches!(w.as_str(), "export" | "readonly" | "local" | "declare")).and_then(|w| w.split_once('='));
        if let Some((name, value)) = assigned.filter(|(n, _)| read::screaming(n)) {
            // A value made by running a command is no table and no constant:
            // its words are the command, not what the project holds.
            if value.contains(['$', '`']) {
                continue;
            }
            let several: Vec<Item> = value.split_whitespace().map(|w| Item { key: w.to_owned(), value: None }).collect();
            if several.len() > 1 {
                push(name, (from, to), several, "", out);
            } else if !value.is_empty() && !value.contains(['$', '`']) {
                let number = value.parse::<f64>().is_ok();
                let kind = if number { Text::Number } else { read::kind(value).unwrap_or(Text::Word) };
                out.named.push(Named { name: name.to_owned(), value: value.to_owned(), line: from, kind, shared: false, list: false, enum_case: false, local: false });
            }
            continue;
        }
        for word in &words {
            said(head, word, from, out);
        }
        let given: Vec<Item> = words.iter().filter(|w| !w.starts_with('-') && !w.contains('$')).map(|w| Item { key: w.clone(), value: None }).collect();
        if !script && given.len() > 4 && *seen.entry(text).and_modify(|n| *n += 1).or_insert(1) == 1 {
            let name = words.iter().filter(|w| !w.starts_with('-')).take(4).cloned().collect::<Vec<_>>().join(" ");
            push(&name, (from, to), given, "", out);
        }
    }
}

/// The words of a command, up to the next one.
fn split(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut quote = None;
    for c in text.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, '#') if out.last().is_some_and(String::is_empty) => break,
            (None, '|' | ';' | '&' | '>' | '<') => break,
            (None, c) if c.is_whitespace() => out.push(String::new()),
            _ => out.last_mut().expect("never empty").push(c),
        }
    }
    out.retain(|w| !w.is_empty());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tables(format: Format, source: &str) -> Vec<String> {
        let item = |i: &Item| i.value.as_ref().map_or(i.key.clone(), |v| format!("{}={v}", i.key));
        let mut out: Vec<String> = facts(format, source).tables.iter().map(|t| format!("{}@{}-{}: {}", t.name, t.lines.0, t.lines.1, t.items.iter().map(item).collect::<Vec<_>>().join(" "))).collect();
        out.sort();
        out
    }

    #[test]
    fn yaml_gives_its_lists_and_its_tables() {
        let source = "a:\n  b: 1\n  c: 'x' # why\n  files:\n    - one.py\n    - two.py\non:\n  push:\n    paths: [a/b, \"c/d\"]\nsteps:\n- name: x\n  run: |\n    ruff check a b/c.py \\\n      d.py e.py\n- name: y\n  uses: z\n";
        assert_eq!(tables(Format::Yaml, source), ["a@2-4: b=1 c=x", "files@5-6: one.py two.py", "paths@9-9: a/b c/d", "ruff check a b/c.py@13-14: ruff check a b/c.py d.py e.py", "steps@15-16: name=y uses=z"]);
    }

    #[test]
    fn toml_and_json_too() {
        assert_eq!(tables(Format::Toml, "[a.b]\nx = 1\ny = \"z\"\nl = [\n  \"p\",\n  # no\n  \"q\",\n]\n"), ["a.b@1-8: x=1 y=z", "l@4-8: p q"]);
        assert_eq!(tables(Format::Json, "{\n \"a\": {\"b\": 1, \"c\": \"d\"},\n \"l\": [\"p\", \"q\"]\n}"), ["@1-4: a l=p q", "a@2-2: b=1 c=d", "l@3-3: p q"]);
    }

    #[test]
    fn a_file_of_shell_gives_no_table_and_no_constant() {
        let source = "#!/usr/bin/env bash\nROOT=\"$(cd \"$(dirname \"$0\")/..\" && pwd)\"\nLEVEL=5\nFILES=\"a b\"\nruff check a b/c.py d.py e.py\n";
        let held = facts(Format::Shell, source);
        assert!(held.tables.is_empty() && held.named.is_empty() && held.said.is_empty(), "{held:?}");
        // A value made by a command substitution is no table through a block either.
        let block = "run: |\n  ROOT=\"$(cd \"$(dirname \"$0\")/..\" && pwd)\"\n  echo \"$ROOT\"\n";
        assert_eq!(tables(Format::Yaml, block), Vec::<String>::new());
        // One command on its own in a block is still a table.
        let one = "run: |\n  ruff check a b/c.py d.py e.py\n";
        assert_eq!(tables(Format::Yaml, one), ["ruff check a b/c.py@2-2: ruff check a b/c.py d.py e.py"]);
    }
}
