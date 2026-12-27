//! Parsing, with what the grammar does not know yet worked around.
use sci_uast::ts;

type Regions = Vec<(usize, usize)>;

/// An identifier as long as `new`, that nobody writes.
const PLAIN: &str = "\u{a74f}";

/// Since Go 1.26 `new` also takes a value, the grammar only reads a type there.
/// When a file fails to read, hide the keyword before values and try again:
/// byte positions do not move and the adapter reads the original text.
pub fn parse(grammar: &ts::Language, source: &str) -> Option<(ts::Tree, Regions)> {
    let mut parser = ts::Parser::new();
    parser.set_language(grammar).ok()?;
    let tree = sci_uast::parse(&mut parser, source.as_bytes())?;
    let bad = unread(tree.root_node());
    if bad.is_empty() || !source.contains("new(") {
        return Some((tree, bad));
    }
    let mut hidden = source.to_owned();
    for (start, end) in news(source) {
        let declared = format!("type T {}\n", &source[start + "new(".len()..end]);
        let is_type = sci_uast::parse(&mut parser, declared.as_bytes())
            .is_some_and(|t| !t.root_node().has_error());
        if !is_type {
            hidden.replace_range(start..start + PLAIN.len(), PLAIN);
        }
    }
    if hidden != source {
        if let Some(retry) = sci_uast::parse(&mut parser, hidden.as_bytes()) {
            let left = unread(retry.root_node());
            if size(&left) < size(&bad) {
                return Some((retry, left));
            }
        }
    }
    Some((tree, bad))
}

fn size(regions: &Regions) -> (usize, usize) {
    let bytes = regions.iter().map(|(start, end)| end - start).sum();
    (bytes, regions.len())
}

/// Start and closing parenthesis of every `new(…)`, strings and comments skipped.
fn news(source: &str) -> Regions {
    let bytes = source.as_bytes();
    let word = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | 0x80..);
    let find = |from: usize, end: &str| {
        let rest = bytes.get(from..).unwrap_or_default();
        let found = rest.windows(end.len()).position(|w| w == end.as_bytes());
        found.map_or(bytes.len(), |i| from + i + end.len())
    };
    let (mut out, mut open, mut at) = (Vec::new(), Vec::new(), 0);
    while at < bytes.len() {
        match bytes[at] {
            b'/' if bytes[at..].starts_with(b"//") => at = find(at, "\n"),
            b'/' if bytes[at..].starts_with(b"/*") => at = find(at + 2, "*/"),
            b'`' => at = find(at + 1, "`"),
            quote @ (b'"' | b'\'') => {
                at += 1;
                while at < bytes.len() && bytes[at] != b'\n' && bytes[at] != quote {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                at += 1;
            }
            b'(' => {
                let before = bytes[..at].strip_suffix(b"new");
                let is_new = before.is_some_and(|b| !b.last().is_some_and(word));
                open.push(is_new.then(|| at - "new".len()));
                at += 1;
            }
            b')' => {
                out.extend(open.pop().flatten().map(|start| (start, at)));
                at += 1;
            }
            _ => at += 1,
        }
    }
    out
}

/// The topmost regions under `ERROR` and `MISSING` nodes.
fn unread(root: ts::Node<'_>) -> Regions {
    let mut out = Vec::new();
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        let bad = node.is_error() || node.is_missing();
        if bad {
            out.push((node.start_byte(), node.end_byte()));
        }
        if !bad && node.has_error() && cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return out;
            }
        }
    }
}
