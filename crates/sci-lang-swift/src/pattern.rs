//! What a value is compared with, and the names it leaves: `case .a(let b)?`.
use crate::{bare, child, is_type, label, name, plain, spell, tokens, written};
use crate::express::value;
use sci_uast::{fuel, named, ts, Cx, Kind, NodeId, Op, Role};

/// The places a declaration fills: `a`, `(a, b)`.
pub fn targets(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let parts = inner(node);
    if parts.first().is_some_and(|n| n.kind() == "(") {
        for one in elements(&parts[1..parts.len() - 1]) {
            pattern(cx, node, one, Role::Target, Names::Bound);
        }
        return;
    }
    pattern(cx, node, &parts, Role::Target, Names::Bound);
}

/// The tokens of a pattern, the word that makes its names new left out.
fn inner<'t>(node: ts::Node<'t>) -> Vec<ts::Node<'t>> {
    let mut parts = tokens(node);
    parts.retain(|n| !matches!(n.kind(), "value_binding_pattern" | "case"));
    if let [one] = parts[..] {
        if one.kind() == "pattern" && fuel::burn(1) {
            return inner(one);
        }
    }
    parts
}

/// A function that has the name a pattern declares.
pub fn called(cx: &mut Cx<'_>, id: NodeId, node: ts::Node<'_>) {
    let found = tokens(node).into_iter().find(|n| n.kind() == "simple_identifier");
    label(cx, id, found);
}

/// What a name alone stands for.
#[derive(Clone, Copy, PartialEq)]
pub enum Names {
    /// Something to compare with.
    Known,
    /// `let (a, b)`: a new name, among things to compare.
    New,
    /// The same where nothing is compared.
    Bound,
}

/// Cut at the commas that no parenthesis holds.
pub fn elements<'s, 't>(parts: &'s [ts::Node<'t>]) -> Vec<&'s [ts::Node<'t>]> {
    let (mut out, mut from, mut depth) = (Vec::new(), 0, 0usize);
    for (i, part) in parts.iter().enumerate() {
        match part.kind() {
            "(" => depth += 1,
            ")" => depth = depth.saturating_sub(1),
            "," if depth == 0 => {
                out.push(&parts[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(&parts[from..]);
    out.retain(|p| !p.is_empty());
    out
}

/// `parts` are tokens of `at`: of the pattern itself, or of the condition it is in.
pub fn pattern(cx: &mut Cx<'_>, at: ts::Node<'_>, parts: &[ts::Node<'_>], role: Role, names: Names) {
    cx.nested(role, at, |cx| read(cx, at, parts, role, names));
}

fn read(cx: &mut Cx<'_>, at: ts::Node<'_>, parts: &[ts::Node<'_>], role: Role, names: Names) {
    let names = if names == Names::Known && parts.first().is_some_and(|n| n.kind() == "value_binding_pattern") { Names::New } else { names };
    let parts: Vec<_> = parts.iter().filter(|n| !matches!(n.kind(), "value_binding_pattern" | "case")).copied().collect();
    let (Some(first), Some(last)) = (parts.first().copied(), parts.last().copied()) else {
        return bare(cx, Kind::Unread, role, at);
    };
    let (start, end) = (first.start_byte(), last.end_byte());
    if parts.len() == 1 {
        return match first.kind() {
            "pattern" | "switch_pattern" => pattern(cx, first, &tokens(first), role, names),
            "wildcard_pattern" => name(cx, first, role),
            "simple_identifier" if plain(cx, first) == "_" || names == Names::Bound => name(cx, first, role),
            "simple_identifier" if names == Names::New => anything(cx, first, role),
            _ => value(cx, first, role),
        };
    }
    // `a?`
    if last.kind() == "?" {
        cx.b.open(Kind::Composite, role, start, end);
        cx.b.leaf(Kind::Type, Role::Type, last.start_byte(), end, ".some");
        pattern(cx, at, &parts[..parts.len() - 1], Role::Child, names);
        return cx.close();
    }
    if is_type(last.kind()) {
        return match parts.len() {
            2 => written(cx, last, role),
            _ => {
                cx.b.open(Kind::Item, role, start, end);
                written(cx, last, Role::Value);
                let what = &parts[..parts.len() - 2];
                pattern(cx, at, what, Role::Target, if names == Names::New { Names::Bound } else { names });
                cx.close();
            }
        };
    }
    if first.kind() == "(" {
        cx.b.open(Kind::Tuple, role, start, end);
        for one in elements(&parts[1..parts.len() - 1]) {
            element(cx, at, one, Role::Child, names);
        }
        return cx.close();
    }
    // `.a`, `A.a`, `.a(…)`
    let open = parts.iter().position(|n| n.kind() == "(");
    let head = &parts[..open.unwrap_or(parts.len())];
    let Some(case) = head.last().filter(|n| n.kind() == "simple_identifier").copied() else {
        let id = cx.b.open(Kind::Opaque, role, start, end);
        cx.name(id, "pattern");
        for one in named(at) {
            value(cx, one, Role::Child);
        }
        return cx.close();
    };
    let owner = head.first().filter(|n| is_type(n.kind()));
    let Some(open) = open else {
        let id = cx.b.open(Kind::Member, role, start, end);
        label(cx, id, Some(case));
        if let Some(owner) = owner {
            crate::path(cx, *owner, Role::Object);
        }
        return cx.close();
    };
    cx.b.open(Kind::Composite, role, start, end);
    let text = format!("{}.{}", owner.map_or(String::new(), |o| spell(cx, *o)), plain(cx, case));
    cx.b.leaf(Kind::Type, Role::Type, start, case.end_byte(), &text);
    for one in elements(&parts[open + 1..parts.len() - 1]) {
        element(cx, at, one, Role::Child, names);
    }
    cx.close();
}

/// `b: let c` inside parentheses.
fn element(cx: &mut Cx<'_>, at: ts::Node<'_>, parts: &[ts::Node<'_>], role: Role, names: Names) {
    if let [word, colon, rest @ ..] = parts {
        if colon.kind() == ":" && !rest.is_empty() {
            let id = cx.b.open(Kind::NamedArg, role, word.start_byte(), rest[rest.len() - 1].end_byte());
            label(cx, id, Some(*word));
            pattern(cx, at, rest, Role::Value, names);
            return cx.close();
        }
    }
    pattern(cx, at, parts, role, names);
}

/// `let a`: takes any value and calls it `a`.
fn anything(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.open(Kind::Item, role, node);
    cx.b.leaf(Kind::Name, Role::Value, node.start_byte(), node.start_byte(), "_");
    name(cx, node, Role::Target);
    cx.close();
}

/// `if let a = b, case .c(let d) = e, f`: one condition out of all of them.
pub fn conditions(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let parts = tokens(node);
    let from = parts.iter().position(|n| matches!(n.kind(), "if" | "guard" | "while")).map_or(0, |i| i + 1);
    let to = parts[from..].iter().position(|n| matches!(n.kind(), "{" | "statements" | "else")).map_or(parts.len(), |i| from + i);
    let all = elements(&parts[from..to]);
    let Some((first, rest)) = all.split_first() else {
        return bare(cx, Kind::Unread, role, node);
    };
    let start = first[0].start_byte();
    for (i, last) in rest.iter().rev().enumerate() {
        let id = cx.b.open(Kind::Binary, if i == 0 { role } else { Role::Left }, start, last[last.len() - 1].end_byte());
        cx.op(id, Op::And);
    }
    condition(cx, node, first, if rest.is_empty() { role } else { Role::Left });
    for one in rest {
        condition(cx, node, one, Role::Right);
        cx.close();
    }
}

fn condition(cx: &mut Cx<'_>, node: ts::Node<'_>, parts: &[ts::Node<'_>], role: Role) {
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    let is_case = first.kind() == "case";
    if !is_case && first.kind() != "value_binding_pattern" {
        return value(cx, last, role);
    }
    let sign = parts.iter().position(|n| n.kind() == "=");
    let id = cx.b.open(Kind::Let, role, first.start_byte(), last.end_byte());
    cx.flag(id, sci_uast::flag::VALUED);
    let left = &parts[usize::from(is_case)..sign.unwrap_or(parts.len())];
    let ty = left.iter().find(|n| n.kind() == "type_annotation").copied();
    let left: Vec<_> = left.iter().filter(|n| n.kind() != "type_annotation").copied().collect();
    pattern(cx, node, &left, Role::Target, if is_case { Names::Known } else { Names::Bound });
    if let Some(ty) = ty.and_then(crate::annotated) {
        written(cx, ty, Role::Type);
    }
    match sign {
        Some(_) => value(cx, last, Role::Value),
        // `if let a`: the value has the name already.
        None => match left.last() {
            Some(own) if plain(cx, *own) == "self" => bare(cx, Kind::This, Role::Value, *own),
            Some(own) => name(cx, *own, Role::Value),
            None => {}
        },
    }
    cx.close();
}

/// `catch let e as E where c`, `catch E.a(let b)`, `catch`.
pub fn caught(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let mut cursor = node.walk();
    let patterns: Vec<_> = node.children_by_field_name("error", &mut cursor).collect();
    let mut kept = None;
    let mut guard = None;
    for one in &patterns {
        let parts = inner(*one);
        let ty = parts.iter().find(|n| is_type(n.kind())).copied();
        match (parts.last(), ty) {
            // `E.a`, `E.a(…)`
            (Some(last), Some(ty)) if !is_type(last.kind()) => {
                let case = parts.iter().rfind(|n| n.kind() == "simple_identifier");
                let text = format!("{}.{}", spell(cx, ty), case.map_or("", |n| plain(cx, *n)));
                cx.b.leaf(Kind::Type, Role::Type, one.start_byte(), one.end_byte(), &text);
                if last.kind() == ")" {
                    guard = Some(*one);
                }
            }
            (_, Some(ty)) => {
                written(cx, ty, Role::Type);
                kept = kept.or_else(|| parts.iter().find_map(|n| bound(*n)));
            }
            _ if parts.iter().any(|n| n.kind() == "(") || parts.first().is_some_and(|n| n.kind() == ".") => guard = Some(*one),
            _ => kept = kept.or_else(|| parts.iter().find_map(|n| bound(*n))),
        }
    }
    match kept {
        Some(own) => name(cx, own, Role::Target),
        None => {
            let at = node.start_byte();
            cx.b.leaf(Kind::Name, Role::Target, at, at, "error");
        }
    }
    if let Some(one) = guard {
        let id = cx.open(Kind::Let, Role::Guard, one);
        cx.flag(id, sci_uast::flag::VALUED);
        pattern(cx, one, &tokens(one), Role::Target, Names::Known);
        cx.b.leaf(Kind::Name, Role::Value, one.end_byte(), one.end_byte(), "error");
        cx.close();
    }
    if let Some(test) = child(node, "where_clause").and_then(|w| named(w).into_iter().rfind(|n| n.kind() != "where_keyword")) {
        if guard.is_none() {
            value(cx, test, Role::Guard);
        }
    }
}

fn bound<'t>(node: ts::Node<'t>) -> Option<ts::Node<'t>> {
    match node.kind() {
        "simple_identifier" => Some(node),
        "pattern" => tokens(node).into_iter().find(|n| n.kind() == "simple_identifier"),
        _ => None,
    }
}
