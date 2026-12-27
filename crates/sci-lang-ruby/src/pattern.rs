//! `case`, and the patterns of `case … in`.
use crate::{fields, get, named, Reader, Use};
use sci_uast::{flag, ts, Cx, Kind, Op, Role};

impl Reader<'_> {
    pub(crate) fn switch(&self, cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, used: Use) {
        let id = cx.open(Kind::Switch, role, node);
        if used == Use::Value {
            cx.flag(id, flag::VALUED);
        }
        let subject = get(node, "value");
        if let Some(subject) = subject {
            self.visit(cx, subject, Role::Subject);
        }
        for arm in named(node).into_iter().filter(|n| Some(*n) != subject) {
            let id = cx.open(Kind::Case, Role::Case, arm);
            if arm.kind() == "else" {
                cx.flag(id, flag::DEFAULT);
                self.block(cx, &named(arm), arm, Role::Body, used);
                cx.close();
                continue;
            }
            if arm.is_error() {
                self.visit(cx, arm, Role::Pattern);
            }
            for pattern in fields(arm, "pattern") {
                if arm.kind() == "in_clause" && cx.text(pattern) == "_" {
                    cx.flag(id, flag::DEFAULT);
                }
                self.visit(cx, pattern, Role::Pattern);
            }
            for guard in fields(arm, "guard") {
                self.condition(cx, guard, guard.kind() == "unless_guard", Role::Guard);
            }
            let body = get(arm, "body");
            let nodes = body.map(named).unwrap_or_default();
            self.block(cx, &nodes, body.unwrap_or(arm), Role::Body, used);
            cx.close();
        }
        cx.close();
    }

    /// Emit `node` if it belongs to a pattern.
    pub(crate) fn pattern(&self, cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) -> bool {
        match node.kind() {
            // `x in { name: }`
            "test_pattern" => {
                let id = cx.open(Kind::Binary, role, node);
                cx.op(id, Op::InstanceOf);
                self.field(cx, node, "value", Role::Left);
                self.field(cx, node, "pattern", Role::Right);
                cx.close();
            }
            "array_pattern" | "find_pattern" | "hash_pattern" => {
                let class = get(node, "class");
                let kind = match node.kind() {
                    _ if class.is_some() => Kind::Composite,
                    "hash_pattern" => Kind::Map,
                    _ => Kind::List,
                };
                cx.open(kind, role, node);
                if let Some(class) = class {
                    let text = cx.spelled(class);
                    cx.leaf(Kind::Type, Role::Type, class, &text);
                }
                for part in named(node).into_iter().filter(|n| Some(*n) != class) {
                    self.visit(cx, part, Role::Child);
                }
                cx.close();
            }
            "keyword_pattern" => {
                let id = cx.open(Kind::Entry, role, node);
                let key = get(node, "key").unwrap_or(node);
                let text = cx.text(key).trim_matches(['"', '\'']);
                cx.name(id, text);
                match get(node, "value") {
                    Some(value) => self.visit(cx, value, Role::Value),
                    // `{ name: }` binds `name`.
                    None => {
                        cx.leaf(Kind::Name, Role::Value, key, text);
                    }
                }
                cx.close();
            }
            "alternative_pattern" => {
                self.node(cx, Kind::Set, node, role, Role::Child);
            }
            "as_pattern" => {
                cx.open(Kind::Item, role, node);
                self.field(cx, node, "value", Role::Value);
                self.field(cx, node, "name", Role::Target);
                cx.close();
            }
            // `^x` reads `x` where a bare `x` would bind it.
            "variable_reference_pattern" | "expression_reference_pattern" => {
                let id = self.node(cx, Kind::Unary, node, role, Role::Value);
                cx.op(id, Op::Eq);
            }
            _ => return false,
        }
        true
    }
}
