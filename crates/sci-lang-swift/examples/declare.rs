//! What Swift files declare for others, without their code.
//!
//!     declare [--all] FILE... > declarations.swift
//!
//! Called by `packs/swift.py`. What stays: every public name, its signature, what
//! it conforms to, and the first sentence of its documentation. `--all` also keeps
//! what is not marked public.
use sci_uast::ts::{Language, Node, Parser};
use std::collections::BTreeMap;

struct File<'s> {
    source: &'s str,
    all: bool,
    out: String,
}

fn kids<'t>(node: Node<'t>) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).collect()
}

fn child<'t>(node: Node<'t>, kind: &str) -> Option<Node<'t>> {
    kids(node).into_iter().find(|n| n.kind() == kind)
}

/// Attributes and words that say nothing about what a call reaches.
const WORDS: [&str; 13] = ["@inlinable", "@usableFromInline", "@frozen", "@discardableResult", "@inline", "@_transparent", "public", "open", "final", "@unsafe", "@safe", "nonisolated", "@preconcurrency"];

impl File<'_> {
    fn text(&self, node: Node<'_>) -> &str {
        &self.source[node.byte_range()]
    }

    fn words(&self, node: Node<'_>) -> Vec<String> {
        let holders = kids(node).into_iter().filter(|n| n.kind() == "modifiers").flat_map(kids);
        let holders = holders.filter(|n| !n.kind().contains("comment"));
        holders.chain(kids(node).into_iter().filter(|n| n.kind() == "attribute")).map(|n| self.text(n).to_owned()).collect()
    }

    /// The first sentence above `node`.
    fn about(&self, node: Node<'_>) -> String {
        let mut lines = Vec::new();
        for line in self.source[..node.start_byte()].trim_end().lines().rev() {
            match line.trim().strip_prefix("///") {
                Some(text) => lines.push(text.trim()),
                None if line.trim().starts_with('@') && lines.is_empty() => {}
                None => break,
            }
        }
        lines.reverse();
        let text: Vec<_> = lines.into_iter().take_while(|l| !l.is_empty()).collect();
        let text = text.join(" ");
        let end = text.find(". ").unwrap_or(text.len());
        text[..end].trim_end_matches('.').to_owned()
    }

    fn line(&mut self, depth: usize, text: &str) {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        self.out.push_str(&format!("{}{text}\n", " ".repeat(depth)));
    }

    fn head(&self, node: Node<'_>, end: usize) -> String {
        let mut out = String::new();
        for part in kids(node) {
            if part.start_byte() >= end {
                break;
            }
            if part.kind().contains("comment") {
                continue;
            }
            if part.kind() == "attribute" {
                continue;
            }
            if part.kind() == "modifiers" {
                for word in kids(part) {
                    let text = self.text(word);
                    if word.kind().contains("comment") || text.starts_with('@') || WORDS.iter().any(|w| text.starts_with(w)) || text.contains("(set)") {
                        continue;
                    }
                    out.push_str(text);
                    out.push(' ');
                }
                continue;
            }
            let until = part.end_byte().min(end);
            let code = &self.source[part.start_byte()..until];
            let code: Vec<_> = code.lines().map(|l| l.split("//").next().unwrap_or("")).collect();
            let tight = matches!(part.kind(), "(" | ")" | "," | ":" | "." | "?" | "!" | "type_annotation" | "type_parameters");
            // `func == <T>`: an operator would swallow what follows it.
            let operator = part.kind() == "type_parameters" && out.trim_end().ends_with(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '`'));
            if tight && !operator && out.ends_with(' ') {
                out.pop();
            }
            out.push_str(&code.join(" "));
            if part.kind() != "(" {
                out.push(' ');
            }
        }
        out
    }

    fn body(&mut self, node: Node<'_>, depth: usize, shown: bool) {
        for part in kids(node) {
            self.declaration(part, depth, shown);
        }
    }

    /// `shown`: what is inside is public without a word.
    fn declaration(&mut self, node: Node<'_>, depth: usize, shown: bool) {
        let words = self.words(node);
        let has = |w: &str| words.iter().any(|x| x == w);
        let hidden = has("private") || has("fileprivate") || has("internal") || has("package");
        let public = !hidden && (has("public") || has("open") || shown || self.all);
        let gone = words.iter().any(|w| w.starts_with("@available") && !w.contains("WASI") && (w.contains("unavailable") || w.contains("obsoleted")));
        let name = node.child_by_field_name("name").map_or(String::new(), |n| self.text(n).to_owned());
        if gone || name.starts_with('_') {
            return;
        }
        let kind = node.kind();
        match kind {
            "class_declaration" | "protocol_declaration" => {
                let word = node.child_by_field_name("declaration_kind").map_or("", |n| self.text(n)).to_owned();
                let Some(body) = node.child_by_field_name("body") else { return };
                let extension = word == "extension";
                if !public && !extension {
                    return;
                }
                let about = self.about(node);
                let head = self.head(node, body.start_byte());
                let from = self.out.len();
                if !about.is_empty() {
                    self.line(depth, &format!("/// {about}"));
                }
                self.line(depth, &format!("public {head} {{"));
                let start = self.out.len();
                let open = kind == "protocol_declaration" || extension && has("public");
                self.body(body, depth + 1, open);
                if self.out.len() == start && extension && child(node, "inheritance_specifier").is_none() {
                    self.out.truncate(from);
                    return;
                }
                self.line(depth, "}");
            }
            "enum_entry" => {
                let code = self.head(node, node.end_byte());
                self.line(depth, &code);
            }
            _ if !public && kind != "associatedtype_declaration" => {}
            "function_declaration" | "protocol_function_declaration" | "init_declaration" | "typealias_declaration" | "associatedtype_declaration" | "macro_declaration" => {
                let end = node.child_by_field_name("body").or_else(|| child(node, "macro_definition")).map_or(node.end_byte(), |b| b.start_byte());
                self.write(node, end, "", depth);
            }
            "subscript_declaration" => {
                let end = child(node, "computed_property").map_or(node.end_byte(), |b| b.start_byte());
                self.write(node, end, "{ get }", depth);
            }
            "property_declaration" | "protocol_property_declaration" => {
                let code = kids(node).into_iter().find(|n| matches!(n.kind(), "computed_property" | "willset_didset_block" | "protocol_property_requirements" | "="));
                let head = self.head(node, code.map_or(node.end_byte(), |c| c.start_byte()));
                if head.contains(':') {
                    self.write(node, code.map_or(node.end_byte(), |c| c.start_byte()), "{ get }", depth);
                } else if let Some(given) = node.child_by_field_name("value").filter(|v| v.byte_range().len() < 60) {
                    self.write(node, given.end_byte(), "", depth);
                }
            }
            _ => {}
        }
    }

    fn write(&mut self, node: Node<'_>, end: usize, tail: &str, depth: usize) {
        let about = self.about(node);
        if !about.is_empty() {
            self.line(depth, &format!("/// {about}"));
        }
        let head = self.head(node, end);
        let head = if tail.is_empty() { head } else { head.replacen("let ", "var ", 1) };
        self.line(depth, &format!("public {head} {tail}"));
    }
}

/// `@_spi(Name) public func f() {` without what only the compiler reads.
fn unmarked(line: &str) -> &str {
    let mut rest = line.trim_start();
    if !rest.starts_with("@_") {
        return line;
    }
    while rest.starts_with("@_") {
        let end = rest.find(|c: char| !c.is_alphanumeric() && !matches!(c, '@' | '_')).unwrap_or(rest.len());
        rest = &rest[end..];
        if rest.starts_with('(') {
            let mut depth = 0;
            let close = rest.char_indices().find(|(_, c)| {
                depth += (*c == '(') as i32 - (*c == ')') as i32;
                depth == 0
            });
            rest = close.map_or("", |(i, _)| &rest[i + 1..]);
        }
        rest = rest.trim_start();
    }
    rest
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let all = args.iter().any(|a| a == "--all");
    args.retain(|a| a != "--all");
    let mut parser = Parser::new();
    let language: Language = tree_sitter_swift::LANGUAGE.into();
    parser.set_language(&language).expect("the grammar");
    let mut seen = BTreeMap::new();
    for path in args {
        let source = std::fs::read_to_string(&path).expect("a readable file");
        // The words of compilers that the grammar does not know.
        let source = source.replace("nonisolated(nonsending)", "").replace("__consuming ", "").replace("borrowing ", "").replace("consuming ", "").replace("__owned ", "").replace("__shared ", "");
        let source = source.lines().filter(|l| !l.trim_start().starts_with('#')).map(unmarked).map(|l| match (l.find("/*"), l.rfind("*/")) {
            // `) /* no copy */ {`: the grammar does not wait for one there.
            (Some(from), Some(to)) if from < to => format!("{}{}", &l[..from], &l[to + 2..]),
            _ => l.to_owned(),
        }).collect::<Vec<_>>().join("\n");
        let source = sci_lang_swift::easier::easier(&source).unwrap_or(source);
        let tree = parser.parse(&source, None).expect("a tree");
        let mut file = File { source: &source, all, out: String::new() };
        file.body(tree.root_node(), 0, false);
        // The same extension in the file of each platform.
        if !file.out.is_empty() && seen.insert(file.out.clone(), ()).is_none() {
            print!("{}", file.out);
        }
    }
}
