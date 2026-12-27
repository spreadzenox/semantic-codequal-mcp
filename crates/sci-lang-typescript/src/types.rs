//! Written types: one `Type` per type, spelled without spaces, the types it
//! is made of below it.
use crate::declare::class_body;
use sci_uast::{named, ts, Cx, Kind, Op, Role};

/// Source of `node` without white space nor comments.
pub fn spelled(cx: &Cx<'_>, node: ts::Node<'_>) -> String {
    let mut out = String::new();
    let mut at = node.start_byte();
    let mut stack = vec![node];
    while let Some(next) = stack.pop() {
        if next.kind() == "comment" {
            out.extend(cx.source.get(at..next.start_byte()).unwrap_or("").split_whitespace());
            at = next.end_byte();
        } else {
            let mut cursor = next.walk();
            let kids: Vec<_> = next.named_children(&mut cursor).collect();
            stack.extend(kids.into_iter().rev());
        }
    }
    out.extend(cx.source.get(at..node.end_byte()).unwrap_or("").split_whitespace());
    out
}

/// `: T`, `: x is T`, `: asserts x`.
pub fn annotation(cx: &mut Cx<'_>, node: ts::Node<'_>, field: &str) {
    if let Some(found) = node.child_by_field_name(field) {
        match named(found).first() {
            Some(inner) if found.kind().ends_with("annotation") => written(cx, *inner, Role::Type),
            _ => written(cx, found, Role::Type),
        }
    }
}

/// `<A, B>` of a call, a base or an instantiation.
pub fn arguments(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    if let Some(list) = node.child_by_field_name("type_arguments") {
        named(list).into_iter().for_each(|t| written(cx, t, role));
    }
}

pub fn written(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.nested(role, node, |cx| {
        if let ("parenthesized_type", Some(inner)) = (node.kind(), named(node).first()) {
            return written(cx, *inner, role);
        }
        let id = cx.open(Kind::Type, role, node);
        let text = spelled(cx, node);
        cx.name(id, &text);
        match node.kind() {
            "union_type" | "intersection_type" => members(cx, node),
            // `typeof x`, `import('m').T`, `ns.T`: a name, not a structure.
            "type_query"
            | "member_expression"
            | "call_expression"
            | "nested_type_identifier"
            | "literal_type" => {}
            // An interface without a name.
            "object_type" if !mapped(node) => {
                let id = cx.open(Kind::Class, Role::Child, node);
                cx.op(id, Op::Interface);
                cx.name(id, "");
                class_body(cx, node, Role::Body);
                cx.close();
            }
            _ => parts(cx, node),
        }
        cx.close();
    });
}

/// `{ [K in Keys]: T }`
fn mapped(node: ts::Node<'_>) -> bool {
    named(node).iter().any(|n| {
        n.kind() == "index_signature"
            && named(*n).iter().any(|c| c.kind() == "mapped_type_clause")
    })
}

/// `<T extends A = B>` of a declaration.
pub fn parameters(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let Some(list) = node.child_by_field_name("type_parameters") else {
        return;
    };
    for one in named(list) {
        if one.kind() != "type_parameter" {
            continue;
        }
        let id = cx.open(Kind::Type, Role::TypeParam, one);
        let name = one.child_by_field_name("name");
        let text = name.map_or("", |n| cx.text(n));
        cx.name(id, text);
        if let Some(bound) = one.child_by_field_name("constraint") {
            named(bound)
                .into_iter()
                .for_each(|t| written(cx, t, Role::Child));
        }
        cx.close();
    }
}

/// `A | B | C` nests to the left, thousands deep in generated code.
fn members(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let mut out = Vec::new();
    let mut stack = vec![node];
    while let Some(next) = stack.pop() {
        if next.kind() == node.kind() {
            stack.extend(named(next));
        } else {
            out.push(next);
        }
    }
    for member in out.into_iter().rev() {
        written(cx, member, Role::Child);
    }
}

/// The types below `node`, through the grammar's wrappers.
pub fn parts(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let mut cursor = node.walk();
    let binder = matches!(
        node.kind(),
        "generic_type" | "type_parameter" | "mapped_type_clause" | "type_predicate"
    );
    let kids: Vec<_> = node
        .children(&mut cursor)
        .enumerate()
        .filter(|(i, n)| {
            n.is_named() && !(binder && node.field_name_for_child(*i as u32) == Some("name"))
        })
        .map(|(_, n)| n)
        .collect();
    for child in kids {
        match child.kind() {
            kind if is_type(kind) => written(cx, child, Role::Child),
            "comment" | "decorator" => {}
            _ => cx.nested(Role::Child, child, |cx| parts(cx, child)),
        }
    }
}

fn is_type(kind: &str) -> bool {
    matches!(
        kind,
        "type_identifier"
            | "nested_type_identifier"
            | "asserts"
            | "type_predicate"
            | "index_type_query"
            | "type_query"
            | "flow_maybe_type"
    ) || (kind.ends_with("_type") && kind != "default_type" && kind != "template_type")
}
