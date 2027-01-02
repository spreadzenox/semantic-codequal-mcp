//! The lists that offer a name again and use nothing: `export { a, b } from "./x"`,
//! `module.exports = { a, b }`, `__all__ = ["a"]`, the imports of an `__init__.py`.
use crate::{read, text};
use sci_uast::Lang;

type Range = (usize, usize);

/// The lists of a file, from the bracket that opens to the one that closes, or of
/// one line without brackets.
pub fn lists(path: &str, source: &str) -> Vec<Range> {
    let Some(lang) = sci_langs::lang_of(path, source) else { return Vec::new() };
    let script = matches!(lang, Lang::JavaScript | Lang::TypeScript);
    if !script && lang != Lang::Python || sci_langs::is_page(path) || script && !source.contains("export") || lang == Lang::Python && !source.contains("__all__") && text::file_name(path) != "__init__.py" {
        return Vec::new();
    }
    let comments = read::comments(lang, source);
    let mut out = Vec::new();
    let mut at = 0;
    for line in source.split_inclusive('\n') {
        let (start, bare) = (at, line.trim_end());
        at += line.len();
        if comments.iter().any(|c| c.0 <= start && start < c.1) || out.last().is_some_and(|l: &Range| start < l.1) {
            continue;
        }
        let head = if script {
            let rest = bare.strip_prefix("export type").or(bare.strip_prefix("export")).map(str::trim_start).or_else(|| bare.strip_prefix("module.exports").and_then(|r| r.trim_start().strip_prefix('=')).map(str::trim_start));
            rest.filter(|r| r.starts_with('{')).map(|r| bare.len() - r.len())
        } else if let Some(rest) = bare.strip_prefix("__all__") {
            ["= [", "= (", "+= [", ": list[str] = ["].iter().any(|b| rest.trim_start().starts_with(b)).then(|| bare.rfind("= ").map_or(0, |i| i + 2))
        } else if text::file_name(path) == "__init__.py" && bare.starts_with("from ") {
            bare.find(" import ").map(|i| i + 8)
        } else {
            None
        };
        let Some(from) = head.map(|h| start + h) else { continue };
        let closes = match source[from..].chars().next() {
            Some('{') => '}',
            Some('[') => ']',
            Some('(') => ')',
            _ => {
                out.push((from, start + bare.len()));
                continue;
            }
        };
        if let Some(len) = source[from..].find(closes) {
            out.push((from, from + len + 1));
        }
    }
    out
}

/// The item of the list that is this name alone, quotes included: not `a as b`, nor `a: made()`.
pub fn item(source: &str, list: Range, at: usize, name: &str) -> Option<Range> {
    let (mut from, mut to) = (at, at + name.len());
    if from < list.0 || to > list.1 {
        return None;
    }
    if source[..from].ends_with(['"', '\'']) && source[to..].starts_with(['"', '\'']) {
        (from, to) = (from - 1, to + 1);
    }
    if source[..from].ends_with("type ") {
        from -= 5;
    }
    let before = source[list.0..from].trim_end();
    let after = source[to..list.1].trim_start();
    // A comment that ends the line of the one before.
    let opens = before.is_empty() || before.ends_with(['{', '[', '(', ',']);
    let closes = after.is_empty() || after.starts_with(['}', ']', ')', ',', '#']);
    (opens && closes).then_some((from, to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_alone_in_its_list() {
        let source = "import x from 'x';\nexport { a, b as c } from './a';\nexport const d = { e };\nmodule.exports = {\n  f,\n  g: h,\n};\n";
        let found = lists("a.js", source);
        assert_eq!(found.iter().map(|l| &source[l.0..l.1]).collect::<Vec<_>>(), ["{ a, b as c }", "{\n  f,\n  g: h,\n}"]);
        let is = |list: usize, name: &str| item(source, found[list], found[list].0 + source[found[list].0..].find(&format!(" {name}")).unwrap() + 1, name).is_some();
        assert!(is(0, "a") && !is(0, "b") && !is(0, "c") && is(1, "f") && !is(1, "g") && !is(1, "h"));
        let source = "from .a import b, c\nfrom .d import (\n    e,\n)\n__all__ = [\"b\", 'e']\n";
        let found = lists("p/__init__.py", source);
        assert_eq!(found.len(), 3);
        assert_eq!(item(source, found[2], source.find("\"b").unwrap() + 1, "b").map(|i| &source[i.0..i.1]), Some("\"b\""));
        assert!(lists("p/a.py", source).len() == 1);
    }
}
