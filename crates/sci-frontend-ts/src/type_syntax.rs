//! Work around gaps in the pinned TypeScript grammar for erased type syntax.
//! Keep byte offsets and line breaks intact. Lowering always reads the original
//! source. If the retry isn't clean, retain the original tree and diagnostics.
use crate::scope::{field, text};
use tree_sitter::{Node, Parser, Tree};

pub(crate) fn type_star_export(node: Node<'_>, source: &str) -> bool {
    text(node, source)
        .strip_prefix("export")
        .and_then(|s| s.trim_start().strip_prefix("type"))
        .is_some_and(|s| s.trim_start().starts_with('*'))
}

pub(crate) fn retry(parser: &mut Parser, source: &str, root: Node<'_>) -> Option<Tree> {
    let mut bytes = source.as_bytes().to_vec();
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor).filter(|c| c.has_error()) {
            pending.push(child);
            if child.is_error()
                && node.kind() == "export_statement"
                && text(child, source) == "type"
                && type_star_export(node, source)
            {
                bytes[child.byte_range()].fill(b' ');
            }
            // The grammar can reject the variance marker itself or treat it
            // as the name and reject the actual type parameter instead.
            if node.kind() == "type_parameters"
                && node
                    .parent()
                    .is_some_and(|p| p.kind() == "interface_declaration")
            {
                let marker = if child.is_error() {
                    child
                } else if let Some(name) = field(child, "name")
                    .filter(|n| n.next_named_sibling().is_some_and(|next| next.is_error()))
                {
                    name
                } else {
                    continue;
                };
                if matches!(text(marker, source), "out" | "in") {
                    bytes[marker.byte_range()].fill(b' ');
                }
            }
        }
    }

    // A generic overload on a new line can be parsed as type arguments
    // continuing the preceding return type. Make the implicit separator
    // explicit in the indentation and verify every edit in the resulting CST.
    let mut separators = Vec::new();
    for (offset, _) in source.match_indices('<') {
        let prefix = &source[..offset];
        if prefix.ends_with([' ', '\t']) && prefix.trim_end_matches([' ', '\t']).ends_with('\n') {
            bytes[offset - 1] = b';';
            separators.push(offset - 1);
        }
    }
    if bytes == source.as_bytes() {
        return None;
    }
    let tree = parser.parse(bytes, None)?;
    let root = tree.root_node();
    if root.has_error() {
        return None;
    }
    for pos in separators {
        let separator = root.descendant_for_byte_range(pos, pos + 1)?;
        if separator.kind() != ";"
            || !matches!(separator.parent()?.kind(), "interface_body" | "object_type")
            || separator.next_named_sibling()?.kind() != "call_signature"
        {
            return None;
        }
    }
    Some(tree)
}
