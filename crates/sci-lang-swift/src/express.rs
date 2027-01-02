//! Statements and expressions.
use crate::pattern::{self, Names};
use crate::*;
use sci_uast::fields;

/// A statement where the role is `Child`, a value elsewhere.
pub fn visit(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.nested(role, node, |cx| dispatch(cx, node, role, role != Role::Child));
}

pub fn value(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.nested(role, node, |cx| dispatch(cx, node, role, true));
}

pub fn all(cx: &mut Cx<'_>, nodes: Vec<ts::Node<'_>>, role: Role) {
    for node in nodes {
        visit(cx, node, role);
    }
}

fn operator(text: &str) -> Op {
    match text {
        "+" => Op::Add,
        "-" => Op::Sub,
        "*" => Op::Mul,
        "/" => Op::Div,
        "%" => Op::Mod,
        "&&" => Op::And,
        "||" => Op::Or,
        "==" => Op::Eq,
        "!=" => Op::Ne,
        "===" => Op::Is,
        "!==" => Op::IsNot,
        "<" => Op::Lt,
        "<=" => Op::Le,
        ">" => Op::Gt,
        ">=" => Op::Ge,
        "??" => Op::Nullish,
        "&" => Op::BitAnd,
        "|" => Op::BitOr,
        "^" => Op::BitXor,
        "<<" => Op::Shl,
        ">>" => Op::Shr,
        "~=" => Op::Match,
        _ => Op::None,
    }
}

fn is_statement(kind: &str) -> bool {
    kind.ends_with("_declaration")
        || matches!(
            kind,
            "assignment" | "control_transfer_statement" | "guard_statement" | "for_statement" | "while_statement" | "repeat_while_statement" | "do_statement" | "directive" | "statement_label" | "diagnostic"
        )
}

/// Is the only statement of a body the value it gives? `sure` where a type says
/// that there is one.
pub fn gives(cx: &Cx<'_>, node: ts::Node<'_>, sure: bool, depth: u32) -> bool {
    let each = |ways: Vec<Option<ts::Node<'_>>>| {
        depth < 40
            && !ways.is_empty()
            && ways.into_iter().all(|w| {
                let list = w.map(|w| if w.kind() == "statements" { named(w) } else { vec![w] }).unwrap_or_default();
                match list[..] {
                    [one] if leaves(one) => true,
                    [one] => gives(cx, one, sure, depth + 1) && (sure || depth > 0 || !one.kind().ends_with("call_expression")),
                    _ => false,
                }
            })
    };
    match node.kind() {
        "if_statement" => {
            let (then, other, has) = ways(node);
            has && each(vec![then, other])
        }
        "switch_statement" => each(of_kind(node, "switch_entry").into_iter().map(|e| child(e, "statements")).collect()),
        "call_expression" => !is_defer(cx, node),
        kind => !is_statement(kind),
    }
}

fn leaves(node: ts::Node<'_>) -> bool {
    node.kind() == "control_transfer_statement" && node.child(0).is_some_and(|n| n.kind().starts_with("throw"))
}

/// `defer { … }` is a call for the grammar.
fn is_defer(cx: &Cx<'_>, node: ts::Node<'_>) -> bool {
    let parts = named(node);
    parts.len() == 2 && cx.text(parts[0]) == "defer" && child(parts[1], "lambda_literal").is_some() && child(parts[1], "value_arguments").is_none()
}

pub fn dispatch(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, valued: bool) {
    match node.kind() {
        // Declarations.
        "import_declaration" => import(cx, node, role),
        "class_declaration" | "protocol_declaration" => class(cx, node, role),
        "function_declaration" | "protocol_function_declaration" | "init_declaration" | "deinit_declaration" => function(cx, node, role, false),
        "property_declaration" | "protocol_property_declaration" => property(cx, node, role, false),
        "subscript_declaration" => subscript(cx, node, role),
        "typealias_declaration" | "associatedtype_declaration" => alias(cx, node, role),
        "enum_entry" => cases(cx, node, role),
        "macro_declaration" => macro_declaration(cx, node, role),
        "operator_declaration" | "precedence_group_declaration" | "shebang_line" | "directive" | "statement_label" => {}
        "diagnostic" => {
            let text = cx.text(node).split('(').next().unwrap_or("");
            let id = cx.open(Kind::Call, role, node);
            cx.flag(id, flag::MACRO);
            cx.leaf(Kind::Name, Role::Callee, node, text);
            cx.close();
        }

        // Statements.
        "statements" => {
            cx.open(Kind::Block, role, node);
            sequence(cx, &named(node), false);
            cx.close();
        }
        "if_statement" => an_if(cx, node, role, valued),
        "guard_statement" => {
            cx.open(Kind::If, role, node);
            let end = child(node, "else").map_or(node.end_byte(), |n| n.start_byte());
            let id = cx.b.open(Kind::Unary, Role::Cond, node.start_byte(), end);
            cx.op(id, Op::Not);
            pattern::conditions(cx, node, Role::Value);
            cx.close();
            block(cx, node, child(node, "statements"), Role::Then, Tail::Drop);
            cx.close();
        }
        "for_statement" | "while_statement" | "repeat_while_statement" => a_loop(cx, node, role),
        "switch_statement" => a_switch(cx, node, role, valued),
        "do_statement" => a_do(cx, node, role),
        "control_transfer_statement" => leave(cx, node, role),
        "discard_statement" => all(cx, named(node), role),
        "assignment" => {
            let sign = node.child_by_field_name("operator").map_or("", |n| cx.text(n));
            assign(cx, node, role, valued, node.child_by_field_name("target"), sign, node.child_by_field_name("result"));
        }

        // Expressions.
        "simple_identifier" | "identifier" | "type_identifier" | "wildcard_pattern" => match cx.text(node) {
            "self" => bare(cx, Kind::This, role, node),
            "super" => bare(cx, Kind::Super, role, node),
            "fallthrough" if role == Role::Child => {
                let id = cx.open(Kind::Break, role, node);
                cx.name(id, "fallthrough");
                cx.close();
            }
            _ => name(cx, node, role),
        },
        "self_expression" => bare(cx, Kind::This, role, node),
        "super_expression" => bare(cx, Kind::Super, role, node),
        "special_literal" | "availability_condition" | "playground_literal" => {
            let text = cx.spelled(node);
            cx.leaf(Kind::Name, role, node, &text);
        }
        "integer_literal" | "hex_literal" | "oct_literal" | "bin_literal" => {
            cx.literal(role, node, Op::Int);
        }
        "real_literal" => {
            cx.literal(role, node, Op::Float);
        }
        "boolean_literal" => {
            cx.literal(role, node, Op::Bool);
        }
        "nil_literal" | "nil" => {
            cx.literal(role, node, Op::Null);
        }
        "regex_literal" => {
            cx.literal(role, node, Op::Regex);
        }
        "line_string_literal" | "multi_line_string_literal" | "raw_string_literal" => text(cx, node, role),
        "array_literal" => {
            cx.open(Kind::List, role, node);
            all(cx, named(node), Role::Child);
            cx.close();
        }
        "dictionary_literal" => {
            cx.open(Kind::Map, role, node);
            let (keys, all) = (fields(node, "key"), fields(node, "value"));
            for (i, key) in keys.iter().enumerate() {
                // In a broken literal, a key may have lost its value.
                let next = keys.get(i + 1).map_or(node.end_byte(), |n| n.start_byte());
                let given = all.iter().find(|v| (key.end_byte()..next).contains(&v.start_byte()));
                cx.b.open(Kind::Entry, Role::Child, key.start_byte(), given.unwrap_or(key).end_byte());
                value(cx, *key, Role::Key);
                if let Some(given) = given {
                    value(cx, *given, Role::Value);
                }
                cx.close();
            }
            cx.close();
        }
        "tuple_expression" => tuple(cx, node, role),
        "lambda_literal" => lambda(cx, node, role),
        "call_expression" if is_defer(cx, node) => {
            cx.open(Kind::Defer, role, node);
            let inner = named(node).last().and_then(|n| child(*n, "lambda_literal")).unwrap_or(node);
            block(cx, inner, child(inner, "statements"), Role::Value, Tail::Drop);
            cx.close();
        }
        "call_expression" | "constructor_expression" | "macro_invocation" => call(cx, node, role),
        "navigation_expression" => navigation(cx, node, role),
        "user_type" => path(cx, node, role),
        "key_path_expression" | "key_path_string_expression" => key_path(cx, node, None, role),
        "selector_expression" => {
            let id = cx.open(Kind::Unary, role, node);
            cx.op(id, Op::Ref);
            must(cx, node, named(node).into_iter().find(|n| !matches!(n.kind(), "getter_specifier" | "setter_specifier")), Role::Value);
            cx.close();
        }
        "ternary_expression" => {
            let id = cx.open(Kind::If, role, node);
            cx.flag(id, flag::VALUED);
            for (field, role) in [("condition", Role::Cond), ("if_true", Role::Then), ("if_false", Role::Else)] {
                must(cx, node, node.child_by_field_name(field), role);
            }
            cx.close();
        }
        "as_expression" => {
            let id = cx.open(Kind::Cast, role, node);
            if child(node, "as_operator").is_some_and(|n| cx.text(n) == "as?") {
                cx.flag(id, flag::OPTIONAL);
            }
            if let Some(ty) = named(node).into_iter().rfind(|n| is_type(n.kind())) {
                written(cx, ty, Role::Type);
            }
            must(cx, node, node.child_by_field_name("expr"), Role::Value);
            cx.close();
        }
        "check_expression" => {
            let id = cx.open(Kind::Binary, role, node);
            cx.op(id, Op::InstanceOf);
            must(cx, node, node.child_by_field_name("target"), Role::Left);
            if let Some(ty) = named(node).into_iter().rfind(|n| is_type(n.kind())) {
                written(cx, ty, Role::Right);
            }
            cx.close();
        }
        "try_expression" => attempt(cx, node, role),
        "await_expression" => unary(cx, node, role, Op::Await, node.child_by_field_name("expr").or_else(|| named(node).last().copied())),
        "unsafe_expression" | "consume_expression" | "value_pack_expansion" | "value_parameter_pack" | "directly_assignable_expression" | "value_argument" | "interpolated_expression" => {
            match node.child_by_field_name("value").or_else(|| node.child_by_field_name("expr")).or_else(|| named(node).last().copied()) {
                Some(inner) => value(cx, inner, role),
                None => cx.opaque(role, node, |_| {}),
            }
        }
        "prefix_expression" | "postfix_expression" => affix(cx, node, role),
        "range_expression" | "open_end_range_expression" | "open_start_range_expression" | "fully_open_range" => {
            let id = cx.open(Kind::Range, role, node);
            if has_token(node, "...") {
                cx.flag(id, flag::INCLUSIVE);
            }
            for (field, role) in [("start", Role::Lo), ("end", Role::Hi)] {
                if let Some(end) = node.child_by_field_name(field) {
                    value(cx, end, role);
                }
            }
            cx.close();
        }
        "nil_coalescing_expression" => binary(cx, node, role, Op::Nullish, "", node.child_by_field_name("value"), node.child_by_field_name("if_nil")),
        _ if node.child_by_field_name("lhs").is_some() => infix(cx, node, role, valued),
        // A type where a value is meant: `[Int].self`.
        kind if is_type(kind) => written(cx, node, role),
        // `reduce(0, +)`
        kind if !node.is_named() || matches!(kind, "custom_operator" | "bang") => name(cx, node, role),
        "pattern" | "switch_pattern" => pattern::pattern(cx, node, &tokens(node), role, Names::Known),
        _ => cx.opaque(role, node, |cx| all(cx, named(node), Role::Child)),
    }
}

// ---------------------------------------------------------------- statements

fn block(cx: &mut Cx<'_>, at: ts::Node<'_>, list: Option<ts::Node<'_>>, role: Role, tail: Tail) {
    let id = match list {
        Some(list) => cx.open(Kind::Block, role, list),
        None => cx.b.open(Kind::Block, role, at.end_byte(), at.end_byte()),
    };
    if tail == Tail::Value {
        cx.flag(id, flag::VALUED);
    }
    statements(cx, &list.map(named).unwrap_or_default(), tail);
    cx.close();
}

/// One way of an `if` or of a `switch`: `{ x }` is `x` when it is read.
pub fn way(cx: &mut Cx<'_>, at: ts::Node<'_>, list: Option<ts::Node<'_>>, role: Role, valued: bool) {
    match list.map(named).as_deref() {
        Some([one]) if valued && !is_statement(one.kind()) => value(cx, *one, role),
        _ => block(cx, at, list, role, if valued { Tail::Value } else { Tail::Drop }),
    }
}

/// `(then, else)`, and whether `else` is written.
fn ways<'t>(node: ts::Node<'t>) -> (Option<ts::Node<'t>>, Option<ts::Node<'t>>, bool) {
    let mut out = (None, None, false);
    for part in tokens(node) {
        match part.kind() {
            "else" => out.2 = true,
            "statements" | "if_statement" if out.2 => out.1 = out.1.or(Some(part)),
            "statements" => out.0 = out.0.or(Some(part)),
            _ => {}
        }
    }
    out
}

fn an_if(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, valued: bool) {
    let (then, other, has) = ways(node);
    let valued = valued && has;
    let id = cx.open(Kind::If, role, node);
    if valued {
        cx.flag(id, flag::VALUED);
    }
    pattern::conditions(cx, node, Role::Cond);
    way(cx, node, then, Role::Then, valued);
    match other {
        Some(next) if next.kind() == "if_statement" => cx.nested(Role::Else, next, |cx| an_if(cx, next, Role::Else, valued)),
        _ if has => way(cx, node, other, Role::Else, valued),
        _ => {}
    }
    cx.close();
}

fn a_loop(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Loop, role, node);
    let list = child(node, "statements");
    if node.kind() != "for_statement" {
        cx.op(id, if node.kind() == "while_statement" { Op::While } else { Op::DoWhile });
        if node.kind() == "while_statement" {
            pattern::conditions(cx, node, Role::Cond);
        } else {
            let cond = tokens(node).into_iter().skip_while(|n| n.kind() != "while").nth(1);
            must(cx, node, cond, Role::Cond);
        }
        block(cx, node, list, Role::Body, Tail::Drop);
        return cx.close();
    }
    cx.op(id, Op::ForEach);
    if has_token(node, "await") {
        cx.flag(id, flag::ASYNC);
    }
    if let Some(ty) = child(node, "type_annotation").and_then(annotated) {
        written(cx, ty, Role::Type);
    }
    match node.child_by_field_name("item") {
        Some(item) if has_token(item, "case") => pattern::pattern(cx, item, &tokens(item), Role::Target, Names::Known),
        Some(item) => pattern::targets(cx, item),
        None => must(cx, node, None, Role::Target),
    }
    must(cx, node, node.child_by_field_name("collection"), Role::Iter);
    let test = child(node, "where_clause").and_then(|w| named(w).into_iter().rfind(|n| n.kind() != "where_keyword"));
    match test {
        // `for a in b where c { … }` is `for a in b { if c { … } }`.
        Some(test) => {
            cx.b.open(Kind::Block, Role::Body, test.start_byte(), node.end_byte());
            cx.b.open(Kind::If, Role::Child, test.start_byte(), node.end_byte());
            value(cx, test, Role::Cond);
            block(cx, node, list, Role::Then, Tail::Drop);
            cx.close();
            cx.close();
        }
        None => block(cx, node, list, Role::Body, Tail::Drop),
    }
    cx.close();
}

fn a_switch(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, valued: bool) {
    let id = cx.open(Kind::Switch, role, node);
    if valued {
        cx.flag(id, flag::VALUED);
    }
    must(cx, node, node.child_by_field_name("expr"), Role::Subject);
    for arm in of_kind(node, "switch_entry") {
        cx.nested(Role::Case, arm, |cx| {
            let id = cx.open(Kind::Case, Role::Case, arm);
            // It never runs into the next one without a word.
            cx.flag(id, flag::VALUED | if child(arm, "default_keyword").is_some() { flag::DEFAULT } else { 0 });
            for one in of_kind(arm, "switch_pattern") {
                visit(cx, one, Role::Pattern);
            }
            let parts = tokens(arm);
            if let Some(test) = parts.iter().skip_while(|n| n.kind() != "where_keyword").nth(1) {
                value(cx, *test, Role::Guard);
            }
            let list = child(arm, "statements");
            // After a `;`, the grammar keeps the word outside of the statements.
            let falls = parts.iter().find(|n| n.kind() == "fallthrough").copied();
            match falls {
                Some(word) => {
                    cx.b.open(Kind::Block, Role::Body, list.unwrap_or(word).start_byte(), word.end_byte());
                    statements(cx, &list.map(named).unwrap_or_default(), Tail::Drop);
                    let id = cx.open(Kind::Break, Role::Child, word);
                    cx.name(id, "fallthrough");
                    cx.close();
                    cx.close();
                }
                None => way(cx, arm, list, Role::Body, valued),
            }
            cx.close();
        });
    }
    cx.close();
}

fn a_do(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let clauses = of_kind(node, "catch_block");
    let list = child(node, "statements");
    if clauses.is_empty() {
        return block(cx, node, list, role, Tail::Drop);
    }
    cx.open(Kind::Try, role, node);
    block(cx, node, list, Role::Body, Tail::Drop);
    for clause in clauses {
        cx.open(Kind::Catch, Role::Catch, clause);
        pattern::caught(cx, clause);
        block(cx, clause, child(clause, "statements"), Role::Body, Tail::Drop);
        cx.close();
    }
    cx.close();
}

/// `return a`, `break a`, `throw a`
fn leave(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let kind = match node.child(0).map_or("", |n| cx.text(n)) {
        "return" => Kind::Return,
        "break" => Kind::Break,
        "continue" => Kind::Continue,
        "throw" => Kind::Throw,
        _ => Kind::Yield,
    };
    let id = cx.open(kind, role, node);
    let given = named(node).into_iter().find(|n| n.kind() != "throw_keyword");
    match given {
        Some(given) if matches!(kind, Kind::Break | Kind::Continue) => label(cx, id, Some(given)),
        Some(given) => value(cx, given, Role::Value),
        None => {}
    }
    cx.close();
}

fn assign(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, valued: bool, target: Option<ts::Node<'_>>, sign: &str, given: Option<ts::Node<'_>>) {
    let id = cx.open(Kind::Assign, role, node);
    let own = sign.strip_suffix('=').unwrap_or(sign);
    cx.op(id, operator(own.strip_prefix('&').filter(|s| !s.is_empty()).unwrap_or(own)));
    if own.len() > 1 && own.starts_with('&') {
        cx.name(id, own);
    }
    if valued {
        cx.flag(id, flag::VALUED);
    }
    let whole = target.map(|t| if t.kind() == "directly_assignable_expression" { named(t).first().copied().unwrap_or(t) } else { t });
    match whole {
        Some(several) if several.kind() == "tuple_expression" && fields(several, "value").len() > 1 => all(cx, fields(several, "value"), Role::Target),
        other => must(cx, node, other, Role::Target),
    }
    must(cx, node, given, Role::Value);
    cx.close();
}

// --------------------------------------------------------------- expressions

fn unary(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, op: Op, inner: Option<ts::Node<'_>>) {
    let id = cx.open(Kind::Unary, role, node);
    cx.op(id, op);
    must(cx, node, inner, Role::Value);
    cx.close();
}

fn binary(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, op: Op, named: &str, left: Option<ts::Node<'_>>, right: Option<ts::Node<'_>>) {
    let id = cx.open(Kind::Binary, role, node);
    cx.op(id, op);
    if !named.is_empty() {
        cx.name(id, named);
    }
    must(cx, node, left, Role::Left);
    must(cx, node, right, Role::Right);
    cx.close();
}

fn infix(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, valued: bool) {
    let part = |field: &str| node.child_by_field_name(field);
    let (left, sign, right) = (part("lhs"), part("op"), part("rhs"));
    let text = sign.map_or("", |n| cx.text(n));
    let op = operator(text);
    if op != Op::None {
        return binary(cx, node, role, op, "", left, right);
    }
    // `&+`: the same, without a stop at the end of the numbers.
    let easy = text.strip_prefix('&').map_or(Op::None, operator);
    if easy != Op::None {
        return binary(cx, node, role, easy, text, left, right);
    }
    if matches!(text, "|=" | "&=" | "^=" | "<<=" | ">>=" | "&+=" | "&-=" | "&*=" | "&<<=" | "&>>=") {
        return assign(cx, node, role, valued, left, text, right);
    }
    cx.open(Kind::Call, role, node);
    match sign {
        Some(sign) => name(cx, sign, Role::Callee),
        None => must(cx, node, None, Role::Callee),
    }
    must(cx, node, left, Role::Arg);
    must(cx, node, right, Role::Arg);
    cx.close();
}

/// `.a`, `-a`, `a!`, `&a`
fn affix(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let (sign, target) = (node.child_by_field_name("operation"), node.child_by_field_name("target"));
    let text = sign.map_or("", |n| cx.text(n));
    let op = match text {
        "." => {
            return implicit(cx, node, target, role);
        }
        "!" if node.kind() == "postfix_expression" => Op::NonNull,
        "!" => Op::Not,
        "-" => Op::Neg,
        "+" => Op::Pos,
        "~" => Op::BitNot,
        "&" => Op::RefMut,
        _ => {
            cx.open(Kind::Call, role, node);
            match sign {
                Some(sign) => name(cx, sign, Role::Callee),
                None => must(cx, node, None, Role::Callee),
            }
            must(cx, node, target, Role::Arg);
            return cx.close();
        }
    };
    unary(cx, node, role, op, target);
}

/// `.red.opacity`: the grammar puts the dot before the whole chain.
fn implicit(cx: &mut Cx<'_>, node: ts::Node<'_>, target: Option<ts::Node<'_>>, role: Role) {
    let mut links = Vec::new();
    let mut at = target;
    while let Some(link) = at.filter(|n| n.kind() == "navigation_expression" && fuel::burn(1)) {
        links.push(link);
        at = named(link).first().copied();
    }
    let start = node.start_byte();
    for (i, link) in links.iter().enumerate() {
        let id = cx.b.open(Kind::Member, if i == 0 { role } else { Role::Object }, start, link.end_byte());
        label(cx, id, child(*link, "navigation_suffix").and_then(|s| named(s).last().copied()));
    }
    let id = cx.b.open(Kind::Member, if links.is_empty() { role } else { Role::Object }, start, at.map_or(node.end_byte(), |n| n.end_byte()));
    label(cx, id, at);
    owner(cx, id, start);
    for _ in 0..=links.len() {
        cx.close();
    }
}

/// `copy.count`: the grammar takes a variable of that name for the word of the
/// language, and leaves `.count` without its object.
fn owner(cx: &mut Cx<'_>, member: NodeId, dot: usize) {
    let before = cx.source.get(..dot).unwrap_or("");
    let Some(word) = ["copy", "consume", "each", "unsafe"].into_iter().find(|w| before.ends_with(w)) else { return };
    let start = dot - word.len();
    if before[..start].ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '.') {
        return;
    }
    cx.b.leaf(Kind::Name, Role::Object, start, dot, word);
    // What was opened at the dot begins with the word.
    let mut at = member;
    while cx.b.edit(at).start == dot as u32 {
        cx.b.edit(at).start = start as u32;
        let Some(before) = at.checked_sub(1) else { break };
        at = before;
    }
}

/// `try a`, `try? a`, `try! a`
fn attempt(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let inner = node.child_by_field_name("expr").or_else(|| named(node).into_iter().find(|n| n.kind() != "try_operator"));
    let word = child(node, "try_operator").map_or("", |n| cx.text(n));
    match word {
        "try!" => unary(cx, node, role, Op::NonNull, inner),
        "try?" => {
            let id = cx.open(Kind::Try, role, node);
            cx.flag(id, flag::VALUED);
            let inside = |cx: &mut Cx<'_>, at: (usize, usize)| {
                let id = cx.b.open(Kind::Block, Role::Body, at.0, at.1);
                cx.flag(id, flag::VALUED);
            };
            inside(cx, (inner.map_or(node.end_byte(), |n| n.start_byte()), node.end_byte()));
            must(cx, node, inner, Role::Child);
            cx.close();
            let end = node.end_byte();
            cx.b.open(Kind::Catch, Role::Catch, end, end);
            inside(cx, (end, end));
            let id = cx.b.leaf(Kind::Literal, Role::Child, end, end, "nil");
            cx.op(id, Op::Null);
            cx.flag(id, flag::ADDED);
            cx.close();
            cx.close();
            cx.close();
        }
        _ => must(cx, node, inner, role),
    }
}

/// `(a)`, `(a, b: c)`
fn tuple(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let parts = tokens(node);
    let all = pattern::elements(&parts[1.min(parts.len())..parts.len().saturating_sub(1).max(1.min(parts.len()))]);
    if let [[one]] = all[..] {
        return value(cx, *one, role);
    }
    cx.open(Kind::Tuple, role, node);
    for one in all {
        match one {
            [word, colon, given, ..] if colon.kind() == ":" => {
                let id = cx.b.open(Kind::Entry, Role::Child, word.start_byte(), given.end_byte());
                label(cx, id, Some(*word));
                value(cx, *given, Role::Value);
                cx.close();
            }
            _ => value(cx, one[one.len() - 1], Role::Child),
        }
    }
    cx.close();
}

fn text(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let mut holes = Vec::new();
    for part in named(node) {
        match part.kind() {
            "interpolated_expression" => holes.push(part),
            "raw_str_interpolation" => holes.extend(of_kind(part, "interpolated_expression")),
            _ => {}
        }
    }
    if holes.is_empty() {
        cx.literal(role, node, Op::Str);
        return;
    }
    let id = cx.open(Kind::Template, role, node);
    label(cx, id, Some(node));
    for hole in holes {
        argument(cx, hole, Role::Part);
    }
    cx.close();
}

/// `a`, `b: c`
fn argument(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let given = node.child_by_field_name("value").or_else(|| named(node).into_iter().rfind(|n| n.kind() != "value_argument_label"));
    // No label written: the grammar still gives a label node, with no word in it.
    let word = node.child_by_field_name("name").filter(|w| {
        let text = plain(cx, *w);
        !text.is_empty() && text != "_"
    });
    match word {
        Some(word) => {
            let id = cx.open(Kind::NamedArg, role, node);
            label(cx, id, Some(word));
            must(cx, node, given, Role::Value);
            cx.close();
        }
        None => must(cx, node, given, role),
    }
}

/// `f(a, b: c) { … } d: { … }`, `a[b]`, `[Int]()`, `#expect(a)`
fn call<'t>(cx: &mut Cx<'_>, node: ts::Node<'t>, role: Role) {
    let after = |n: ts::Node<'t>| named(n).into_iter().rfind(|s| s.kind().ends_with("_suffix"));
    let mut callee = named(node).first().copied();
    // `f(a) { … }` is one call, whatever the grammar made of it.
    let mut suffixes = Vec::new();
    let mine = after(node);
    if let Some(first) = callee.filter(|c| matches!(c.kind(), "call_expression" | "constructor_expression" | "macro_invocation"))
    {
        let inner = after(first);
        let given = |s: Option<ts::Node<'_>>| s.and_then(|s| child(s, "value_arguments")).map(|a| cx.text(a).starts_with('('));
        let blocks = |s: Option<ts::Node<'_>>| s.is_some_and(|s| child(s, "lambda_literal").is_some());
        if given(inner) == Some(true) && !blocks(inner) && given(mine).is_none() && blocks(mine) {
            suffixes.extend(inner);
            callee = named(first).first().copied();
        }
    }
    suffixes.extend(mine);
    let lists: Vec<_> = suffixes.iter().filter_map(|s| child(*s, "value_arguments")).collect();
    let index = lists.first().is_some_and(|l| cx.text(*l).starts_with('['));
    if index {
        cx.open(Kind::Index, role, node);
        must(cx, node, callee, Role::Object);
        for one in lists.into_iter().flat_map(|l| of_kind(l, "value_argument")) {
            argument(cx, one, Role::Index);
        }
        return cx.close();
    }
    // `f(_:b:)` names a function.
    let list: Vec<_> = lists.into_iter().flat_map(|l| of_kind(l, "value_argument")).collect();
    if !list.is_empty() && list.iter().all(|a| a.child_by_field_name("reference_specifier").is_some()) {
        return must(cx, node, callee, role);
    }
    let id = cx.open(Kind::Call, role, node);
    if node.kind() == "macro_invocation" {
        cx.flag(id, flag::MACRO);
    }
    if let Some(callee) = callee {
        if tokens(node).iter().any(|t| t.kind() == "?") {
            cx.flag(id, flag::OPTIONAL);
        }
        made(cx, callee);
    } else {
        must(cx, node, None, Role::Callee);
    }
    if node.kind() == "macro_invocation" {
        type_arguments(cx, node);
    }
    for one in list {
        argument(cx, one, Role::Arg);
    }
    trailing(cx, mine);
    cx.close();
}

/// `{ … } b: { … }` after the parentheses.
fn trailing(cx: &mut Cx<'_>, suffix: Option<ts::Node<'_>>) {
    let mut word = None;
    for part in suffix.map(named).unwrap_or_default() {
        match part.kind() {
            "simple_identifier" => word = Some(part),
            "lambda_literal" => match word.take() {
                Some(own) => {
                    let id = cx.b.open(Kind::NamedArg, Role::Arg, own.start_byte(), part.end_byte());
                    label(cx, id, Some(own));
                    value(cx, part, Role::Value);
                    cx.close();
                }
                None => value(cx, part, Role::Arg),
            },
            _ => {}
        }
    }
}

/// What is called: `[Int]` and `Array<Int>` are the same.
fn made(cx: &mut Cx<'_>, callee: ts::Node<'_>) {
    match callee.kind() {
        "array_literal" | "dictionary_literal" | "array_type" | "dictionary_type" => {
            let map = callee.kind().starts_with("dictionary");
            cx.leaf(Kind::Name, Role::Callee, callee, if map { "Dictionary" } else { "Array" });
            for part in named(callee) {
                meant(cx, part, Role::Type);
            }
        }
        "user_type" => {
            path(cx, callee, Role::Callee);
            type_arguments(cx, callee);
        }
        _ => value(cx, callee, Role::Callee),
    }
}

/// A type that the grammar took for a value.
fn meant(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    if is_type(node.kind()) {
        return written(cx, node, role);
    }
    cx.nested(role, node, |cx| {
        let id = cx.open(Kind::Type, role, node);
        let text = spell(cx, node);
        cx.name(id, &text);
        if matches!(node.kind(), "array_literal" | "dictionary_literal" | "tuple_expression") {
            for part in named(node) {
                meant(cx, part, Role::Child);
            }
        }
        cx.close();
    });
}

/// `a.b`, `a?.b`, `A.self`, `\.a.b`
fn navigation(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let object = named(node).first().copied();
    let last = child(node, "navigation_suffix").and_then(|s| named(s).last().copied());
    if starts_key_path(object) {
        return key_path(cx, node, Some(node), role);
    }
    if last.is_some_and(|n| cx.text(n) == "self") {
        let id = cx.open(Kind::Unary, role, node);
        cx.op(id, Op::TypeOf);
        must(cx, node, object, Role::Value);
        return cx.close();
    }
    let id = cx.open(Kind::Member, role, node);
    label(cx, id, last);
    if tokens(node).iter().any(|t| t.kind() == "?") {
        cx.flag(id, flag::OPTIONAL);
    }
    must(cx, node, object, Role::Object);
    if let Some(object) = object.filter(|o| o.kind() == "user_type") {
        type_arguments(cx, object);
    }
    cx.close();
}

fn starts_key_path(node: Option<ts::Node<'_>>) -> bool {
    let mut at = node;
    while let Some(n) = at.filter(|_| fuel::burn(1)) {
        match n.kind() {
            "key_path_expression" => return true,
            "navigation_expression" | "call_expression" | "postfix_expression" => at = named(n).first().copied(),
            _ => return false,
        }
    }
    false
}

/// `\A.b.c`: a function from an `A` to its `b.c`.
fn key_path(cx: &mut Cx<'_>, node: ts::Node<'_>, members: Option<ts::Node<'_>>, role: Role) {
    let mut root = members.unwrap_or(node);
    let mut chain = Vec::new();
    while root.kind() != "key_path_expression" {
        let Some(next) = named(root).first().copied().filter(|_| fuel::burn(1)) else { break };
        chain.push(root);
        root = next;
    }
    let id = cx.open(Kind::Function, role, node);
    cx.flag(id, flag::LAMBDA);
    let start = root.start_byte();
    let param = cx.b.open(Kind::Param, Role::Param, start, root.end_byte());
    cx.name(param, "$0");
    let ty: Vec<_> = named(root).into_iter().filter(|n| n.kind() == "type_identifier" || is_type(n.kind())).collect();
    if let (Some(first), Some(last)) = (ty.first(), ty.last()) {
        let text: String = cx.source.get(first.start_byte()..last.end_byte()).unwrap_or("").split_whitespace().collect();
        cx.b.leaf(Kind::Type, Role::Type, first.start_byte(), last.end_byte(), &text);
    }
    cx.close();
    cx.b.open(Kind::Block, Role::Body, start, node.end_byte());
    cx.b.open(Kind::Return, Role::Child, start, node.end_byte());
    let mut depth = 0;
    // `\.a!`, `\.a()`: what stands around a member is left out, and the member is still the value.
    for one in &chain {
        let role = if depth == 0 { Role::Value } else { Role::Object };
        match one.kind() {
            "navigation_expression" => {
                let id = cx.open(Kind::Member, role, *one);
                label(cx, id, child(*one, "navigation_suffix").and_then(|s| named(s).last().copied()));
            }
            _ => continue,
        }
        depth += 1;
    }
    cx.b.leaf(Kind::Name, if depth == 0 { Role::Value } else { Role::Object }, start, start, "$0");
    for _ in 0..depth + 3 {
        cx.close();
    }
}

/// The highest of `$0`, `$1`… that this closure, and none inside it, reads.
fn numbered(cx: &Cx<'_>, node: ts::Node<'_>) -> Option<usize> {
    let mut stack = vec![node];
    let mut most = None;
    while let Some(at) = stack.pop() {
        if !fuel::burn(1) {
            break;
        }
        match at.kind() {
            "simple_identifier" => {
                if let Some(n) = cx.text(at).strip_prefix('$').and_then(|t| t.parse::<usize>().ok()).filter(|n| *n < 10) {
                    most = most.max(Some(n));
                }
            }
            "lambda_literal" if at != node => {}
            _ => stack.extend(named(at)),
        }
    }
    most
}

fn lambda(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Function, role, node);
    cx.flag(id, flag::LAMBDA);
    let head = child(node, "lambda_function_type");
    if head.is_some_and(|h| has_token(h, "async")) {
        cx.flag(id, flag::ASYNC);
    }
    let start = node.start_byte();
    for holder in head.and_then(|h| child(h, "lambda_function_type_parameters")).map(named).unwrap_or_default() {
        let words: Vec<_> = named(holder).into_iter().filter(|n| matches!(n.kind(), "simple_identifier" | "self_expression" | "wildcard_pattern")).collect();
        let id = cx.open(Kind::Param, Role::Param, holder);
        label(cx, id, words.last().copied());
        if has_token(holder, "inout") || child(holder, "parameter_modifiers").is_some_and(|m| cx.text(m).contains("inout")) {
            cx.op(id, Op::RefMut);
        }
        if let Some(ty) = annotated(holder) {
            written(cx, ty, Role::Type);
        }
        cx.close();
    }
    if head.is_none() {
        for i in 0..numbered(cx, node).map_or(0, |n| n + 1) {
            cx.b.leaf(Kind::Param, Role::Param, start, start, &format!("${i}"));
        }
    }
    if let Some(ty) = head.and_then(result) {
        written(cx, ty, Role::Type);
    }
    let list = child(node, "statements");
    let kept: Vec<_> = child(node, "capture_list").map(|c| of_kind(c, "capture_list_item")).unwrap_or_default().into_iter().filter(|c| c.child_by_field_name("value").is_some()).collect();
    let from = kept.first().or(list.as_ref()).map_or(node.end_byte(), |n| n.start_byte());
    cx.b.open(Kind::Block, Role::Body, from, node.end_byte());
    for one in kept {
        let id = cx.open(Kind::Let, Role::Child, one);
        cx.flag(id, flag::VALUED);
        must(cx, one, one.child_by_field_name("name"), Role::Target);
        must(cx, one, one.child_by_field_name("value"), Role::Value);
        cx.close();
    }
    statements(cx, &list.map(named).unwrap_or_default(), Tail::Lambda);
    cx.close();
    cx.close();
}
