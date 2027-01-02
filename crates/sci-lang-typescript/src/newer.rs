//! What TypeScript takes and its grammar does not: `class C<in out T>`, and an escape in the text of a type
//! (`` `\\${infer R}` ``). Both are hidden, in as many bytes, and read as if they were not there.
use sci_uast::ts;

/// What stands for the mark that escapes, and for those that an escape keeps from ending the text.
const HIDDEN: [(char, char); 3] = [('\\', '\u{2}'), ('`', '\u{3}'), ('$', '\u{4}')];
/// Words after `in` or `out` when it is the name of something.
const NAMED: [&str; 8] = ["as", "in", "of", "is", "satisfies", "instanceof", "extends", "keyof"];

/// `None` when there is none of them.
pub fn hidden(source: &str, grammar: &ts::Language) -> Option<String> {
    if source.contains(HIDDEN.map(|(_, by)| by)) {
        return None;
    }
    // Where they are is known once every suspect is out of the way.
    let suspects: Vec<(usize, &'static str, String)> = escapes(source).into_iter().chain(variances(source)).collect();
    let put = |kept: &dyn Fn(&(usize, &'static str, String)) -> bool| {
        let mut text = source.as_bytes().to_vec();
        for (at, _, by) in suspects.iter().filter(|s| kept(s)) {
            text[*at..at + by.len()].copy_from_slice(by.as_bytes());
        }
        text
    };
    if suspects.is_empty() {
        return None;
    }
    let mut parser = ts::Parser::new();
    parser.set_language(grammar).ok()?;
    let tree = sci_uast::parse(&mut parser, &put(&|_| true))?;
    let inside = |(at, kind, _): &(usize, &'static str, String)| {
        let node = tree.root_node().descendant_for_byte_range(*at, at + 1);
        std::iter::successors(node, |n| n.parent()).take(4).any(|n| n.kind() == *kind)
    };
    let text = put(&inside);
    (text != source.as_bytes()).then(|| String::from_utf8(text).ok()).flatten()
}

/// The text as it is written.
pub fn shown(text: &str) -> Option<String> {
    let by = |c: char| HIDDEN.iter().find(|h| h.1 == c).map_or(c, |h| h.0);
    text.contains(HIDDEN.map(|(_, by)| by)).then(|| text.chars().map(by).collect())
}

/// Each `\` and what it escapes.
fn escapes(source: &str) -> Vec<(usize, &'static str, String)> {
    let (mut out, mut chars) = (Vec::new(), source.char_indices());
    let hide = |c: char| HIDDEN.iter().find(|h| h.0 == c).map_or(c, |h| h.1);
    while let Some((at, c)) = chars.next() {
        if c == '\\' {
            let next = chars.next().map(|(_, n)| hide(n));
            out.push((at, "template_literal_type", [Some(hide(c)), next].into_iter().flatten().collect()));
        }
    }
    out
}

/// Each `in` and `out` before the name of a type parameter.
fn variances(source: &str) -> Vec<(usize, &'static str, String)> {
    let mut out = Vec::new();
    for (at, _) in source.match_indices(['<', ',']) {
        let mut from = at + 1;
        for _ in 0..2 {
            let rest = source[from..].trim_start();
            let start = source.len() - rest.len();
            let Some(word) = ["in", "out"].into_iter().find(|w| rest.strip_prefix(w).is_some_and(|r| r.starts_with(char::is_whitespace))) else { break };
            let after = rest[word.len()..].trim_start();
            let name = &after[..after.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).unwrap_or(after.len())];
            if name.is_empty() || NAMED.contains(&name) && !(word == "in" && name == "out") {
                break;
            }
            out.push((start, "type_parameters", " ".repeat(word.len())));
            from = start + word.len();
        }
    }
    out
}
