//! What a function is about, as weighted terms.
use sci_uast::{Kind, NodeId, Op, Tree, NONE};
use std::collections::HashMap;

/// Where a term comes from. Each field has its own weight in [`crate::Weights`].
#[derive(
    Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd, serde::Serialize, serde::Deserialize,
)]
#[repr(u8)]
pub enum Field {
    /// Words of the function's own name.
    Title,
    /// Words of identifiers, comments and strings.
    Word,
    /// Identifiers of several words, whole.
    Whole,
    /// Called name with its number of arguments.
    Call,
    /// Operators and comparisons.
    Operator,
    /// A statement and what holds it.
    Shape,
    /// Literals other than the ones every function has.
    Constant,
}

pub const FIELDS: usize = 7;

/// `mergeRanges2` gives `merge`, `ranges`, `2`; `HTTPServer` gives `http`, `server`.
pub fn words(identifier: &str, mut each: impl FnMut(&str)) {
    let chars: Vec<char> = identifier.chars().collect();
    let mut word = String::new();
    for (i, c) in chars.iter().enumerate() {
        let boundary = i > 0 && {
            let before = chars[i - 1];
            (c.is_uppercase()
                && (before.is_lowercase()
                    || (before.is_uppercase()
                        && chars.get(i + 1).is_some_and(|n| n.is_lowercase()))))
                || (c.is_ascii_digit() != before.is_ascii_digit())
        };
        if (boundary || !c.is_alphanumeric()) && !word.is_empty() {
            each(&word);
            word.clear();
        }
        if c.is_alphanumeric() {
            word.extend(c.to_lowercase());
        }
    }
    if !word.is_empty() {
        each(&word);
    }
}

/// Plural, tense and the final `e` or `y` they hide: `range`, `ranges` and
/// `ranged` are one term, `entry` and `entries` too.
pub fn stem(word: &str) -> &str {
    let cut = ["ing", "ies", "ed", "es", "s"]
        .iter()
        .filter_map(|suffix| word.strip_suffix(suffix))
        .find(|root| root.len() >= 3 && !root.ends_with('s'))
        .unwrap_or(word);
    match cut.strip_suffix(['e', 'y']) {
        Some(root) if root.len() >= 3 => root,
        _ => cut,
    }
}

/// Words that say what language this is, not what the function does.
const NOISE: &[&str] = &[
    "def",
    "return",
    "if",
    "else",
    "elif",
    "for",
    "while",
    "in",
    "is",
    "not",
    "and",
    "or",
    "none",
    "true",
    "false",
    "self",
    "cls",
    "import",
    "from",
    "as",
    "try",
    "except",
    "raise",
    "with",
    "pass",
    "lambda",
    "yield",
    "class",
    "str",
    "int",
    "bool",
    "function",
    "const",
    "let",
    "var",
    "new",
    "this",
    "null",
    "undefined",
    "void",
    "public",
    "private",
    "protected",
    "static",
    "final",
    "func",
    "nil",
    "err",
    "fn",
    "mut",
    "pub",
    "impl",
    "ref",
    "struct",
    "enum",
    "async",
    "await",
    "throw",
    "catch",
    "finally",
    "switch",
    "case",
    "break",
    "continue",
    "default",
    "string",
    "unsigned",
    "char",
    "auto",
    "end",
    "do",
    "then",
    "unless",
    "begin",
    "rescue",
    "echo",
    "array",
    "using",
    "namespace",
    "typename",
    "template",
    "override",
    "readonly",
    "the",
    "a",
    "an",
    "of",
    "to",
    "it",
    "be",
    "this",
    "that",
    "param",
    "returns",
];

fn hash(field: Field, text: &str) -> u32 {
    // FNV-1a: stable across runs and platforms, unlike the standard hasher.
    let mut h = 0xcbf2_9ce4_8422_2325_u64 ^ (field as u64);
    for byte in text.bytes() {
        h = (h ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    }
    (h ^ (h >> 32)) as u32
}

/// The term of a call to `name` with that many arguments.
pub fn call(name: &str, arguments: usize) -> u32 {
    hash(Field::Call, &format!("{}/{arguments}", name.to_lowercase()))
}

/// The terms of one function: `(term, field, count)`.
pub type Terms = Vec<(u32, Field, u16)>;

struct Bag(HashMap<(u32, Field), u16>);

impl Bag {
    fn add(&mut self, field: Field, text: &str) {
        let slot = self.0.entry((hash(field, text), field)).or_insert(0);
        *slot = slot.saturating_add(1);
    }

    fn sorted(self) -> Terms {
        let mut out: Terms = self.0.into_iter().map(|((t, f), c)| (t, f, c)).collect();
        out.sort_unstable();
        out
    }

    fn word(&mut self, field: Field, identifier: &str) -> usize {
        let mut parts = 0;
        words(identifier, |word| {
            parts += 1;
            if word.len() > 1 && !NOISE.contains(&word) {
                self.add(field, stem(word));
            }
        });
        parts
    }
}

/// Terms of function `id`, known as `name`. `source` is the whole file: the comment above the
/// function counts as part of it.
pub fn of(tree: &Tree, id: NodeId, name: &str, source: &str) -> Terms {
    let node = *tree.node(id);
    let mut bag = Bag(HashMap::new());
    bag.word(Field::Title, name.rsplit(['.', ':']).next().unwrap_or(name));
    let start = leading_comment(source, node.start as usize);
    let text = source.get(start..node.end as usize).unwrap_or("");
    for token in text.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        if token.is_empty() || token.len() > 64 || token.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        if bag.word(Field::Word, token) > 1 {
            bag.add(Field::Whole, &token.to_lowercase());
        }
    }
    let mut parents: Vec<(NodeId, Kind)> = Vec::new();
    for i in tree.subtree(id) {
        let n = tree.node(i);
        while parents.last().is_some_and(|(end, _)| i >= *end) {
            parents.pop();
        }
        let above = parents
            .iter()
            .rev()
            .map(|(_, k)| *k)
            .find(|k| *k != Kind::Block)
            .unwrap_or(Kind::Module);
        parents.push((i + n.size, n.kind));
        match n.kind {
            Kind::Call => {
                let callee = tree.child(i, sci_uast::Role::Callee);
                let called = callee.map_or("", |c| tree.name(c));
                let arity = tree.with_role(i, sci_uast::Role::Arg).count();
                if !called.is_empty() {
                    let slot = bag.0.entry((call(called, arity), Field::Call)).or_insert(0);
                    *slot = slot.saturating_add(1);
                }
            }
            Kind::Literal if n.op != Op::Null && n.op != Op::Bool && n.sym != NONE => {
                let text = tree.text(n.sym);
                if !matches!(text, "0" | "1" | "\"\"" | "''") && text.len() <= 40 {
                    bag.add(Field::Constant, text.trim_matches(['"', '\'', '`']));
                }
            }
            _ => {}
        }
        if n.op != Op::None && !matches!(n.kind, Kind::Literal | Kind::Class) {
            bag.add(Field::Operator, n.op.word());
        }
        if statement(n.kind) && i != id {
            bag.add(Field::Shape, &format!("{}>{}", above.word(), n.kind.word()));
        }
    }
    bag.sorted()
}

/// Terms of a description in plain words.
pub fn of_words(text: &str) -> Terms {
    let mut bag = Bag(HashMap::new());
    for token in text.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        if token.is_empty() || token.len() > 64 {
            continue;
        }
        bag.word(Field::Title, token);
        if bag.word(Field::Word, token) > 1 {
            bag.add(Field::Whole, &token.to_lowercase());
        }
    }
    bag.sorted()
}

fn statement(kind: Kind) -> bool {
    !matches!(
        kind,
        Kind::Block
            | Kind::Name
            | Kind::Literal
            | Kind::Type
            | Kind::Param
            | Kind::Member
            | Kind::NamedArg
            | Kind::Decorator
    )
}

/// Longer lines are not written for a reader: a whole file can be one.
const LINE: usize = 2000;

/// Start of the comment lines right above `start`, or `start`.
fn leading_comment(source: &str, start: usize) -> usize {
    let mut from = source[..start].rfind('\n').map_or(0, |n| n + 1);
    let mut kept = start;
    while from > 0 {
        let line_start = source[..from - 1].rfind('\n').map_or(0, |n| n + 1);
        let line = source[line_start..from - 1].trim();
        let comment = ["//", "#", "*", "/*", "--", "\"\"\""]
            .iter()
            .any(|mark| line.starts_with(mark))
            || line.ends_with("*/");
        if !comment || line.len() > LINE || line.starts_with("#include") || line.starts_with("#define") {
            break;
        }
        kept = line_start;
        from = line_start;
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_split_into_the_same_words_in_every_style() {
        for text in ["mergeRanges", "merge_ranges", "MergeRanges", "MERGE_RANGES"] {
            let mut out = Vec::new();
            words(text, |w| out.push(stem(w).to_owned()));
            assert_eq!(out, ["merg", "rang"], "{text}");
        }
        for same in [
            ["entry", "entries"],
            ["cache", "cached"],
            ["merge", "merging"],
            ["file", "files"],
        ] {
            assert_eq!(stem(same[0]), stem(same[1]));
        }
        let mut out = Vec::new();
        words("HTTPServer2Go", |w| out.push(w.to_owned()));
        assert_eq!(out, ["http", "server", "2", "go"]);
    }
}
