//! Runtime evidence and fallible TypeScript hints are kept separate.
use crate::scope::*;
use sci_ir::{Knowledge, TypeSet};
use tree_sitter::Node;

pub(crate) fn hint(atom: &str) -> Knowledge<TypeSet> {
    let mut set = TypeSet::closed([atom].into_iter().filter(|a| !a.is_empty()));
    set.open = true;
    Knowledge::Approx(set)
}
pub(crate) fn annotation(n: Node<'_>, src: &str) -> Option<TypeSet> {
    let ty = field(n, "type")?;
    let mut atoms = vec![];
    fn collect(n: Node<'_>, src: &str, out: &mut Vec<String>) {
        if matches!(
            n.kind(),
            "type_annotation" | "union_type" | "parenthesized_type"
        ) {
            for c in children(n) {
                collect(c, src, out)
            }
        } else if !text(n, src).is_empty() {
            out.push(text(n, src).into())
        }
    }
    collect(ty, src, &mut atoms);
    (!atoms.is_empty()).then(|| TypeSet::closed(atoms))
}

pub(crate) fn literal(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "number" => "number",
        "true" | "false" => "boolean",
        "string" | "template_string" => "string",
        "null" => "null",
        "undefined" => "undefined",
        "regex" => "RegExp",
        "jsx_text" | "string_fragment" => "string",
        _ => return None,
    })
}

pub(crate) fn test<'t, 'a>(
    n: Node<'t>,
    src: &'a str,
    mut positive: bool,
) -> Option<(Node<'t>, &'a str, bool)> {
    let mut cond = field(n, "condition")?;
    while cond.kind() == "parenthesized_expression" {
        cond = children(cond).next()?
    }
    let op = field(cond, "operator")?.kind();
    let mut left = field(cond, "left")?;
    let mut right = field(cond, "right")?;
    if op == "instanceof" {
        return Some((left, text(right, src), positive));
    }
    if !matches!(op, "==" | "===" | "!=" | "!==") {
        return None;
    }
    positive ^= op.starts_with('!');
    let is_nullish = |node: Node<'_>| {
        matches!(node.kind(), "null" | "undefined")
            || (node.kind() == "identifier" && text(node, src) == "undefined")
    };
    if left.kind() == "string" || is_nullish(left) {
        std::mem::swap(&mut left, &mut right)
    }
    if token(left, "typeof") && right.kind() == "string" {
        return Some((
            field(left, "argument")?,
            text(right, src).trim_matches(['\'', '"']),
            positive,
        ));
    }
    if is_nullish(right) {
        return Some((left, text(right, src), positive));
    }
    None
}
