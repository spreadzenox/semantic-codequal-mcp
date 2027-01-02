//! How much code a file holds: what no comment, empty line or way of writing changes.
use crate::{read, text};
use sci_uast::{Lang, Node, NodeId, Op, Role};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    /// Lines that hold code, those of its tests left out.
    pub lines: usize,
    /// Its words and signs: the same however the lines are cut.
    pub tokens: usize,
    pub tests: usize,
}

fn code_of<'a>(source: &'a str, node: &Node) -> &'a str {
    source.get(node.start as usize..node.end as usize).unwrap_or("")
}

/// Nothing for what is not code.
#[must_use]
pub fn size(path: &str, source: &str) -> Option<Size> {
    let facts = read::read(path, source)?;
    let code = sci_langs::code(path, source);
    let mut bytes = code.clone().into_owned().into_bytes();
    for (from, to) in read::comments(facts.lang?, &code) {
        bytes[from..to].iter_mut().filter(|b| **b != b'\n').for_each(|b| *b = b' ');
    }
    let code = String::from_utf8_lossy(&bytes);
    let mut spans: Vec<(usize, usize)> = facts.decls.iter().filter(|d| d.test).map(|d| (d.span.0 as usize, d.span.1 as usize)).collect();
    if let Some(tree) = sci_langs::read(path, source).filter(|t| t.lang == Lang::Rust) {
        // `#[cfg(test)] mod tests { … }`, its first and last lines too.
        let nodes = (0..tree.nodes.len() as NodeId).filter(|id| tree.node(*id).op == Op::Namespace && tree.with_role(*id, Role::Decorator).any(|d| code_of(source, tree.node(d)).contains("cfg(test)")));
        spans.extend(nodes.map(|id| (tree.node(id).start as usize, tree.node(id).end as usize)));
    }
    let mut out = Size::default();
    let mut at = 0;
    for line in code.split_inclusive('\n') {
        let first = at + line.len() - line.trim_start().len();
        at += line.len();
        if line.trim().is_empty() {
            continue;
        }
        if facts.test || spans.iter().any(|(from, to)| (*from..*to).contains(&first)) {
            out.tests += 1;
            continue;
        }
        out.lines += 1;
        let words = text::words(line).count();
        out.tokens += words + line.chars().filter(|c| !c.is_whitespace() && !text::is_word(*c)).count();
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neither_comments_nor_empty_lines_are_code() {
        let short = size("a.py", "def f(a, b):\n    return a + b\n").unwrap();
        let long = size("a.py", "# What it does.\n\ndef f(\n    a,\n    b\n):\n\n    # Both.\n    return a + b\n").unwrap();
        assert_eq!((short.lines, long.lines), (2, 5));
        assert_eq!(short.tokens, long.tokens);
        assert_eq!(size("tests/test_a.py", "def f():\n    pass\n").unwrap(), Size { lines: 0, tokens: 0, tests: 2 });
        let own = size("a.rs", "pub fn f() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn g() {\n        super::f();\n    }\n}\n").unwrap();
        assert_eq!((own.lines, own.tests), (1, 7));
    }
}
