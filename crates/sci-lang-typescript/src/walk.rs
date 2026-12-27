//! Statements and expressions.
use crate::declare::{self, Lead};
use crate::{jsx, module, types};
use sci_uast::{fields, flag, has_token, named, ts, Cx, Kind, Op, Role};

pub fn statements(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    for child in named(node) {
        visit(cx, child, Role::Child);
    }
}

/// `node` as a `Block`, a lone statement being wrapped.
pub fn body(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.open(Kind::Block, role, node);
    if node.kind() == "statement_block" {
        statements(cx, node);
    } else {
        visit(cx, node, Role::Child);
    }
    cx.close();
}

fn body_field(cx: &mut Cx<'_>, node: ts::Node<'_>, name: &str, role: Role) {
    match node.child_by_field_name(name) {
        Some(inner) => body(cx, inner, role),
        None => need(cx, node, name, role),
    }
}

pub fn field(cx: &mut Cx<'_>, node: ts::Node<'_>, name: &str, role: Role) {
    if let Some(child) = node.child_by_field_name(name) {
        visit(cx, child, role);
    }
}

/// A child the tree requires: `Unread` when a broken file lacks it.
pub fn need(cx: &mut Cx<'_>, node: ts::Node<'_>, name: &str, role: Role) {
    match node.child_by_field_name(name) {
        Some(child) => visit(cx, child, role),
        None => missing(cx, node, role),
    }
}

fn missing(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.b.open(Kind::Unread, role, node.end_byte(), node.end_byte());
    cx.close();
}

/// First named child as `role`.
fn only(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    match named(node).first() {
        Some(child) => visit(cx, *child, role),
        None => missing(cx, node, role),
    }
}

/// `[a, b] = f()` binds what `a, b = f()` binds: one target each.
pub fn targets(cx: &mut Cx<'_>, node: ts::Node<'_>, name: &str) {
    match node.child_by_field_name(name) {
        Some(list) if list.kind() == "array_pattern" => {
            let parts = named(list);
            let commas = (0..list.child_count())
                .filter(|i| list.child(*i).is_some_and(|c| c.kind() == ","))
                .count();
            if parts.len() > 1 && commas < parts.len() {
                parts.into_iter().for_each(|p| visit(cx, p, Role::Target));
            } else {
                visit(cx, list, Role::Target);
            }
        }
        _ => need(cx, node, name, Role::Target),
    }
}

pub fn spread(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, op: Op) {
    let id = cx.open(Kind::Spread, role, node);
    cx.op(id, op);
    only(cx, node, Role::Value);
    cx.close();
}

fn operator(text: &str) -> Op {
    match text {
        "+" => Op::Add,
        "-" => Op::Sub,
        "*" => Op::Mul,
        "/" => Op::Div,
        "%" => Op::Mod,
        "**" => Op::Pow,
        "<<" => Op::Shl,
        ">>" => Op::Shr,
        ">>>" => Op::UShr,
        "&" => Op::BitAnd,
        "|" => Op::BitOr,
        "^" => Op::BitXor,
        "&&" => Op::And,
        "||" => Op::Or,
        "??" => Op::Nullish,
        "==" | "===" => Op::Eq,
        "!=" | "!==" => Op::Ne,
        "<" => Op::Lt,
        "<=" => Op::Le,
        ">" => Op::Gt,
        ">=" => Op::Ge,
        "in" => Op::In,
        "instanceof" => Op::InstanceOf,
        "!" => Op::Not,
        "~" => Op::BitNot,
        "typeof" => Op::TypeOf,
        "void" => Op::Void,
        _ => Op::None,
    }
}

fn operator_of(cx: &Cx<'_>, node: ts::Node<'_>) -> Op {
    let found = node.child_by_field_name("operator");
    found.map_or(Op::None, |o| operator(cx.text(o)))
}

pub fn visit(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.nested(role, node, |cx| dispatch(cx, node, role));
}

fn dispatch(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    if node.is_missing() {
        return cx.opaque(role, node, |_| {});
    }
    let valued = !matches!(role, Role::Child | Role::Init | Role::Step);
    match node.kind() {
        // Transparent wrappers.
        "expression_statement" | "computed_property_name" => only(cx, node, role),
        "parenthesized_expression" => match node.child_by_field_name("type") {
            // Flow's `(x: T)`.
            Some(_) => {
                cx.open(Kind::Cast, role, node);
                types::annotation(cx, node, "type");
                only(cx, node, Role::Value);
                cx.close();
            }
            None => only(cx, node, role),
        },
        "empty_statement" | "debugger_statement" | "hash_bang_line" => {}
        "statement_block" => body(cx, node, role),

        // Declarations.
        "import_statement" => module::import(cx, node, role),
        "export_statement" => module::export(cx, node, role),
        "class" => declare::class(cx, node, role, &Lead::new(node)),
        "arrow_function"
        | "function_expression"
        | "generator_function"
        | "method_definition"
        | "method_signature"
        | "abstract_method_signature" => declare::function(cx, node, role, &Lead::new(node)),
        "class_body" | "interface_body" | "object_type" => declare::class_body(cx, node, role),
        _ if declare::is_declaration(node) => {
            declare::declaration(cx, node, role, &Lead::new(node));
        }

        // Assignments.
        "assignment_expression" => {
            let using = has_token(node, "using");
            let kind = if using { Kind::Let } else { Kind::Assign };
            let id = cx.open(kind, role, node);
            if using {
                cx.op(id, Op::Using);
            }
            if valued || using {
                cx.flag(id, flag::VALUED);
            }
            targets(cx, node, "left");
            // `a = b = 1` nests: two targets would mean unpacking.
            need(cx, node, "right", Role::Value);
            cx.close();
        }
        "augmented_assignment_expression" => {
            let id = cx.open(Kind::Assign, role, node);
            let sign = node.child_by_field_name("operator");
            let sign = sign.map_or("", |o| cx.text(o));
            cx.op(id, operator(sign.trim_end_matches('=')));
            if valued {
                cx.flag(id, flag::VALUED);
            }
            need(cx, node, "left", Role::Target);
            need(cx, node, "right", Role::Value);
            cx.close();
        }
        "update_expression" => {
            let id = cx.open(Kind::Assign, role, node);
            if valued {
                cx.flag(id, flag::VALUED);
            }
            let sign = node.child_by_field_name("operator").unwrap_or(node);
            let minus = cx.text(sign) == "--";
            cx.op(id, if minus { Op::Sub } else { Op::Add });
            need(cx, node, "argument", Role::Target);
            let one = cx.leaf(Kind::Literal, Role::Value, sign, "1");
            cx.op(one, Op::Int);
            cx.close();
        }
        // A default inside a pattern: `{ a = 1 }` sets `a` when it is absent.
        "assignment_pattern" | "object_assignment_pattern" => {
            let id = cx.open(Kind::Assign, role, node);
            cx.op(id, Op::Nullish);
            cx.flag(id, flag::VALUED);
            need(cx, node, "left", Role::Target);
            need(cx, node, "right", Role::Value);
            cx.close();
        }

        // Control.
        "if_statement" => {
            cx.open(Kind::If, role, node);
            need(cx, node, "condition", Role::Cond);
            body_field(cx, node, "consequence", Role::Then);
            for clause in fields(node, "alternative") {
                match named(clause).first() {
                    Some(next) if next.kind() == "if_statement" => visit(cx, *next, Role::Else),
                    Some(other) => body(cx, *other, Role::Else),
                    None => {}
                }
            }
            cx.close();
        }
        "ternary_expression" => {
            let id = cx.open(Kind::If, role, node);
            cx.flag(id, flag::VALUED);
            need(cx, node, "condition", Role::Cond);
            need(cx, node, "consequence", Role::Then);
            need(cx, node, "alternative", Role::Else);
            cx.close();
        }
        "while_statement" | "do_statement" => {
            let id = cx.open(Kind::Loop, role, node);
            let after = node.kind() == "do_statement";
            cx.op(id, if after { Op::DoWhile } else { Op::While });
            need(cx, node, "condition", Role::Cond);
            body_field(cx, node, "body", Role::Body);
            cx.close();
        }
        "for_statement" => {
            let id = cx.open(Kind::Loop, role, node);
            let parts = |name| {
                let mut found = fields(node, name);
                found.retain(|n| n.kind() != "empty_statement");
                found
            };
            let (init, cond, step) = (parts("initializer"), parts("condition"), parts("increment"));
            let endless = init.is_empty() && cond.is_empty() && step.is_empty();
            cx.op(id, if endless { Op::Infinite } else { Op::ForC });
            init.into_iter().for_each(|n| each(cx, n, Role::Init));
            cond.into_iter().for_each(|n| visit(cx, n, Role::Cond));
            step.into_iter().for_each(|n| each(cx, n, Role::Step));
            body_field(cx, node, "body", Role::Body);
            cx.close();
        }
        "for_in_statement" => {
            let id = cx.open(Kind::Loop, role, node);
            cx.op(id, Op::ForEach);
            if has_token(node, "await") {
                cx.flag(id, flag::ASYNC);
            }
            field(cx, node, "value", Role::Init);
            targets(cx, node, "left");
            // `for (k in o)` walks the keys: the operator is kept on `o`.
            if has_token(node, "in") {
                let keys = cx.open(
                    Kind::Unary,
                    Role::Iter,
                    node.child_by_field_name("right").unwrap_or(node),
                );
                cx.op(keys, Op::In);
                need(cx, node, "right", Role::Value);
                cx.close();
            } else {
                need(cx, node, "right", Role::Iter);
            }
            body_field(cx, node, "body", Role::Body);
            cx.close();
        }
        "break_statement" | "continue_statement" => {
            let stop = node.kind() == "break_statement";
            let id = cx.open(if stop { Kind::Break } else { Kind::Continue }, role, node);
            if let Some(label) = node.child_by_field_name("label") {
                let text = cx.text(label);
                cx.name(id, text);
            }
            cx.close();
        }
        "labeled_statement" => {
            let id = cx.open(Kind::Label, role, node);
            let label = node.child_by_field_name("label");
            let text = label.map_or("", |l| cx.text(l));
            cx.name(id, text);
            body_field(cx, node, "body", Role::Body);
            cx.close();
        }
        "return_statement" | "throw_statement" => {
            let back = node.kind() == "return_statement";
            cx.open(if back { Kind::Return } else { Kind::Throw }, role, node);
            for value in named(node) {
                visit(cx, value, Role::Value);
            }
            cx.close();
        }
        "yield_expression" => {
            let from = has_token(node, "*");
            cx.open(if from { Kind::YieldFrom } else { Kind::Yield }, role, node);
            if from || !named(node).is_empty() {
                only(cx, node, Role::Value);
            }
            cx.close();
        }
        "try_statement" => {
            cx.open(Kind::Try, role, node);
            body_field(cx, node, "body", Role::Body);
            if let Some(clause) = node.child_by_field_name("handler") {
                cx.open(Kind::Catch, Role::Catch, clause);
                types::annotation(cx, clause, "type");
                field(cx, clause, "parameter", Role::Target);
                body_field(cx, clause, "body", Role::Body);
                cx.close();
            }
            if let Some(clause) = node.child_by_field_name("finalizer") {
                body_field(cx, clause, "body", Role::Finally);
            }
            cx.close();
        }
        "switch_statement" => switch(cx, node, role),
        "with_statement" => {
            cx.open(Kind::With, role, node);
            cx.open(Kind::Item, Role::Item, node);
            need(cx, node, "object", Role::Value);
            cx.close();
            body_field(cx, node, "body", Role::Body);
            cx.close();
        }

        // Names and access.
        "identifier"
        | "property_identifier"
        | "private_property_identifier"
        | "shorthand_property_identifier"
        | "shorthand_property_identifier_pattern"
        | "statement_identifier"
        | "type_identifier"
        | "default"
        | "import" => {
            let text = cx.text(node);
            cx.leaf(Kind::Name, role, node, text);
        }
        "this" => {
            cx.open(Kind::This, role, node);
            cx.close();
        }
        "super" => {
            cx.open(Kind::Super, role, node);
            cx.close();
        }
        // `new.target`, `import.meta`
        "meta_property" => {
            let (object, name) = cx.text(node).split_once('.').unwrap_or(("", ""));
            let id = cx.open(Kind::Member, role, node);
            cx.name(id, name.trim());
            cx.leaf(Kind::Name, Role::Object, node, object.trim());
            cx.close();
        }
        "member_expression" | "nested_identifier" => {
            let id = cx.open(Kind::Member, role, node);
            let name = node.child_by_field_name("property");
            let text = name.map_or("", |n| cx.text(n));
            cx.name(id, text);
            optional(cx, id, node);
            field(cx, node, "object", Role::Object);
            cx.close();
        }
        "subscript_expression" => {
            let id = cx.open(Kind::Index, role, node);
            optional(cx, id, node);
            need(cx, node, "object", Role::Object);
            field(cx, node, "index", Role::Index);
            cx.close();
        }
        "instantiation_expression" => {
            cx.open(Kind::Index, role, node);
            only(cx, node, Role::Object);
            types::arguments(cx, node, Role::Index);
            cx.close();
        }

        // Calls.
        "call_expression" => {
            if module::require(cx, node, role) {
                return;
            }
            let id = cx.open(Kind::Call, role, node);
            optional(cx, id, node);
            need(cx, node, "function", Role::Callee);
            call_arguments(cx, node);
        }
        "new_expression" => {
            let id = cx.open(Kind::Call, role, node);
            cx.flag(id, flag::NEW);
            need(cx, node, "constructor", Role::Callee);
            call_arguments(cx, node);
        }
        "jsx_element" | "jsx_self_closing_element" => jsx::element(cx, node, role),
        "jsx_expression" => jsx::expression(cx, node, role),
        "spread_element" | "rest_pattern" => spread(cx, node, role, Op::None),

        // Operators.
        "binary_expression" => {
            let id = cx.open(Kind::Binary, role, node);
            let op = operator_of(cx, node);
            cx.op(id, op);
            need(cx, node, "left", Role::Left);
            need(cx, node, "right", Role::Right);
            cx.close();
        }
        "unary_expression" => {
            let sign = node.child_by_field_name("operator");
            let sign = sign.map_or("", |o| cx.text(o));
            if sign == "delete" {
                cx.open(Kind::Delete, role, node);
            } else {
                let id = cx.open(Kind::Unary, role, node);
                let op = match sign {
                    "-" => Op::Neg,
                    "+" => Op::Pos,
                    other => operator(other),
                };
                cx.op(id, op);
            }
            need(cx, node, "argument", Role::Value);
            cx.close();
        }
        "await_expression" | "non_null_expression" => {
            let id = cx.open(Kind::Unary, role, node);
            let wait = node.kind() == "await_expression";
            cx.op(id, if wait { Op::Await } else { Op::NonNull });
            only(cx, node, Role::Value);
            cx.close();
        }
        "sequence_expression" => sequence(cx, node, role),
        "as_expression" | "satisfies_expression" | "type_assertion" => cast(cx, node, role),

        // Containers.
        "array" | "array_pattern" => list(cx, node, role),
        "object" | "object_pattern" => declare::object(cx, node, role),

        // Literals.
        "number" => {
            let text = cx.text(node);
            let radix = text.len() > 1 && text[1..].starts_with(['x', 'X', 'b', 'B', 'o', 'O']);
            let float = !radix && text.contains(['.', 'e', 'E']);
            cx.literal(role, node, if float { Op::Float } else { Op::Int });
        }
        "string" => {
            cx.literal(role, node, Op::Str);
        }
        "jsx_text" | "html_character_reference" => {
            cx.literal(role, node, Op::Str);
        }
        "regex" => {
            cx.literal(role, node, Op::Regex);
        }
        "true" | "false" => {
            cx.literal(role, node, Op::Bool);
        }
        "null" => {
            cx.literal(role, node, Op::Null);
        }
        "undefined" => {
            cx.literal(role, node, Op::Undefined);
        }
        "template_string" => {
            let mut holes = named(node);
            holes.retain(|n| n.kind() == "template_substitution");
            if holes.is_empty() {
                cx.literal(role, node, Op::Str);
                return;
            }
            let id = cx.open(Kind::Template, role, node);
            let text = cx.text(node);
            cx.name(id, text);
            holes.into_iter().for_each(|h| only(cx, h, Role::Part));
            cx.close();
        }

        // Pieces of a construct that broke: their content is still read.
        _ if node.parent().is_some_and(|p| p.is_error()) && !node.is_error() => {
            for child in named(node) {
                visit(cx, child, role);
            }
        }
        _ => cx.opaque(role, node, |cx| statements(cx, node)),
    }
}

/// `?.`: a named node in JavaScript, a token on TypeScript calls.
fn optional(cx: &mut Cx<'_>, id: sci_uast::NodeId, node: ts::Node<'_>) {
    if has_token(node, "?.") || has_token(node, "optional_chain") {
        cx.flag(id, flag::OPTIONAL);
    }
}

/// Type arguments and arguments of the open call, which is closed.
fn call_arguments(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    types::arguments(cx, node, Role::Type);
    match node.child_by_field_name("arguments") {
        // f`…`
        Some(text) if text.kind() == "template_string" => visit(cx, text, Role::Arg),
        Some(list) => named(list)
            .into_iter()
            .for_each(|a| visit(cx, a, Role::Arg)),
        None => {}
    }
    cx.close();
}

/// `a, b` in the header of a `for`: one node each.
fn each(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    if node.kind() == "sequence_expression" {
        named(node).into_iter().for_each(|n| each(cx, n, role));
    } else {
        visit(cx, node, role);
    }
}

/// `a, b, c` is `(a, b), c`, written without recursion: minified code chains
/// hundreds.
fn sequence(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let mut terms = Vec::new();
    let mut stack = vec![node];
    while let Some(next) = stack.pop() {
        if next.kind() == "sequence_expression" {
            stack.extend(named(next).into_iter().rev());
        } else {
            terms.push(next);
        }
    }
    let Some((first, rest)) = terms.split_first() else {
        return missing(cx, node, role);
    };
    for (i, term) in rest.iter().enumerate().rev() {
        let role = if i + 1 == rest.len() {
            role
        } else {
            Role::Left
        };
        let id =
            cx.b.open(Kind::Binary, role, first.start_byte(), term.end_byte());
        cx.op(id, Op::Comma);
    }
    visit(cx, *first, if rest.is_empty() { role } else { Role::Left });
    for term in rest {
        visit(cx, *term, Role::Right);
        cx.close();
    }
}

fn cast(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let kids = named(node);
    let (value, written) = match kids.as_slice() {
        // `<T>x`
        [list, value] if list.kind() == "type_arguments" => (*value, named(*list).first().copied()),
        [value, written, ..] => (*value, Some(*written)),
        [value] => (*value, None),
        [] => return missing(cx, node, role),
    };
    cx.open(Kind::Cast, role, node);
    match written {
        Some(written) => types::written(cx, written, Role::Type),
        // `as const`
        None => {
            cx.leaf(Kind::Type, Role::Type, node, "const");
        }
    }
    visit(cx, value, Role::Value);
    cx.close();
}

fn list(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.open(Kind::List, role, node);
    let mut cursor = node.walk();
    let mut empty = true;
    for child in node.children(&mut cursor) {
        if child.kind() == "," {
            if empty {
                // `[, b]`
                let id = cx.leaf(Kind::Literal, Role::Child, child, "");
                cx.op(id, Op::Undefined);
            }
            empty = true;
        } else if child.is_named() && !child.kind().contains("comment") {
            visit(cx, child, Role::Child);
            empty = false;
        }
    }
    cx.close();
}

fn switch(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.open(Kind::Switch, role, node);
    field(cx, node, "value", Role::Subject);
    let arms = node
        .child_by_field_name("body")
        .map(named)
        .unwrap_or_default();
    let mut rest = arms.as_slice();
    while let Some(first) = rest.first() {
        if !first.kind().starts_with("switch_") {
            // A broken arm: kept as a case that matches nothing.
            cx.open(Kind::Case, Role::Case, *first);
            visit(cx, *first, Role::Body);
            cx.close();
            rest = &rest[1..];
            continue;
        }
        // `case 1: case 2: …` is one case with two patterns.
        let shared = rest
            .iter()
            .position(|a| !fields(*a, "body").is_empty())
            .unwrap_or(rest.len() - 1);
        let (group, next) = rest.split_at(shared + 1);
        let last = group[shared];
        let id =
            cx.b.open(Kind::Case, Role::Case, first.start_byte(), last.end_byte());
        for arm in group {
            if arm.kind() == "switch_default" {
                cx.flag(id, flag::DEFAULT);
            }
            field(cx, *arm, "value", Role::Pattern);
        }
        match fields(last, "body").as_slice() {
            [block] if block.kind() == "statement_block" => body(cx, *block, Role::Body),
            statements => {
                let start = statements
                    .first()
                    .map_or(last.end_byte(), |s| s.start_byte());
                cx.b.open(Kind::Block, Role::Body, start, last.end_byte());
                statements.iter().for_each(|s| visit(cx, *s, Role::Child));
                cx.close();
            }
        }
        cx.close();
        rest = next;
    }
    cx.close();
}
