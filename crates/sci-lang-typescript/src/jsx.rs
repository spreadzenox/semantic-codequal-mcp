//! JSX: an element is a call of its component, attributes are named arguments
//! and children are arguments.
use crate::walk::visit;
use crate::{types, walk};
use sci_uast::{fields, flag, named, ts, Cx, Kind, Op, Role};

pub fn element(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let open = node.child_by_field_name("open_tag").unwrap_or(node);
    let id = cx.open(Kind::Call, role, node);
    match open.child_by_field_name("name") {
        Some(name) if name.kind() == "member_expression" => visit(cx, name, Role::Callee),
        Some(name) => {
            let text = cx.text(name);
            if text.starts_with(|c: char| c.is_ascii_lowercase()) || text.contains([':', '-']) {
                cx.flag(id, flag::MACRO);
            }
            cx.leaf(Kind::Name, Role::Callee, name, text);
        }
        // `<>…</>`
        None => {
            cx.flag(id, flag::MACRO);
            cx.leaf(Kind::Name, Role::Callee, open, "Fragment");
        }
    }
    types::arguments(cx, open, Role::Type);
    for part in fields(open, "attribute") {
        attribute(cx, part);
    }
    if open != node {
        children(cx, node);
    }
    cx.close();
}

fn attribute(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    if node.kind() != "jsx_attribute" {
        return expression(cx, node, Role::Arg);
    }
    let kids = named(node);
    let Some(name) = kids.first() else { return };
    let id = cx.open(Kind::NamedArg, Role::Arg, node);
    let text = cx.text(*name);
    cx.name(id, text);
    match kids.get(1) {
        Some(value) if value.kind() == "jsx_expression" && named(*value).is_empty() => {
            cx.opaque(Role::Value, *value, |_| {});
        }
        Some(value) => visit(cx, *value, Role::Value),
        // `<input disabled />`
        None => {
            let id = cx.leaf(Kind::Literal, Role::Value, *name, "true");
            cx.op(id, Op::Bool);
        }
    }
    cx.close();
}

/// `{e}`, `{...e}`, `{/* nothing */}`.
pub fn expression(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    for inner in named(node) {
        if inner.kind() == "spread_element" {
            walk::spread(cx, inner, role, Op::MapOf);
        } else {
            visit(cx, inner, role);
        }
    }
}

fn children(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    // Entities cut a text in pieces: one literal per run.
    let mut run: Option<(usize, usize)> = None;
    for child in named(node) {
        match child.kind() {
            "jsx_text" | "html_character_reference" => {
                let start = run.map_or(child.start_byte(), |r| r.0);
                run = Some((start, child.end_byte()));
            }
            "jsx_opening_element" => {}
            _ => {
                text(cx, run.take());
                if child.kind() != "jsx_closing_element" {
                    visit(cx, child, Role::Arg);
                }
            }
        }
    }
    text(cx, run);
}

/// White space between two tags is layout, not text.
fn text(cx: &mut Cx<'_>, run: Option<(usize, usize)>) {
    let Some((start, end)) = run else { return };
    let whole = cx.source.get(start..end).unwrap_or("");
    let text = whole.trim();
    if !text.is_empty() {
        let start = start + whole.len() - whole.trim_start().len();
        let end = start + text.len();
        let id = cx.b.leaf(Kind::Literal, Role::Arg, start, end, text);
        cx.op(id, Op::Str);
    }
}
