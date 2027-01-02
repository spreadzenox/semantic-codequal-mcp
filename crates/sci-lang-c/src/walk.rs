//! Statements and expressions.
use crate::declare::{self, Place, Scope};
use crate::{repair, types};
use sci_uast::{fields, flag, has_token, named, ts, Adapter, Builder, Cx, Kind, Op, Role, Tree};

pub fn module(cx: &mut Cx<'_>, root: ts::Node<'_>) {
    let mut tops = named(root);
    let scope = Scope::file();
    // `#ifndef FILE_H` around the whole file says nothing.
    if let Some(at) = tops.iter().position(|n| guard(cx, *n)) {
        let others = tops.iter().enumerate();
        let quiet = |n: &ts::Node<'_>| {
            matches!(n.kind(), "preproc_call" | "preproc_include" | "preproc_def")
        };
        if others.filter(|(i, _)| *i != at).all(|(_, n)| quiet(n)) {
            let inner = named(tops[at]).into_iter().skip(1);
            let inner: Vec<_> = inner
                .filter(|n| !define_of_guard(cx, tops[at], *n))
                .collect();
            tops.splice(at..=at, inner);
        }
    }
    items(cx, &tops, scope);
}

fn guard(cx: &Cx<'_>, node: ts::Node<'_>) -> bool {
    node.kind() == "preproc_ifdef"
        && has_token(node, "#ifndef")
        && node.child_by_field_name("alternative").is_none()
        && named(node)
            .get(1)
            .is_some_and(|n| define_of_guard(cx, node, *n))
}

fn define_of_guard(cx: &Cx<'_>, guard: ts::Node<'_>, node: ts::Node<'_>) -> bool {
    let name = |n: ts::Node<'_>| n.child_by_field_name("name").map(|n| cx.text(n));
    node.kind() == "preproc_def"
        && name(node) == name(guard)
        && node.child_by_field_name("value").is_none()
}

/// The elements of a file, a class or a block.
pub fn items(cx: &mut Cx<'_>, nodes: &[ts::Node<'_>], mut scope: Scope<'_>) {
    let mut i = 0;
    while i < nodes.len() {
        let node = nodes[i];
        i += 1;
        if node.kind() == "access_specifier" {
            scope.hidden = matches!(cx.text(node), "private" | "protected");
            continue;
        }
        // `FOR_EACH(…) { … }`: the repair closed the call.
        if let Some(call) = open_call(cx, node) {
            let next = nodes.get(i).copied();
            let name = call.child_by_field_name("function").unwrap_or(call);
            let name = cx.text(name).to_ascii_lowercase();
            let name = name.split('(').next().unwrap_or("");
            let each = ["foreach", "for_each", "_for"]
                .iter()
                .any(|w| name.contains(w));
            if let Some(next) = next.filter(|n| each || n.kind() == "compound_statement") {
                let id = cx.b.open(
                    if each { Kind::Loop } else { Kind::With },
                    Role::Child,
                    node.start_byte(),
                    next.end_byte(),
                );
                let list = call
                    .child_by_field_name("arguments")
                    .map_or(Vec::new(), named);
                if let (true, [item, all]) = (name.ends_with("foreach"), list.as_slice()) {
                    // `foreach (int x, xs)`
                    cx.op(id, Op::ForEach);
                    let text = cx.text(*item);
                    let word = text
                        .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
                        .next()
                        .unwrap_or("");
                    let mut kind = String::new();
                    types::glue(&mut kind, &text[..text.len() - word.len()]);
                    if !kind.is_empty() {
                        cx.leaf(Kind::Type, Role::Type, *item, &kind);
                    }
                    cx.leaf(Kind::Name, Role::Target, *item, word);
                    visit(cx, *all, Role::Iter);
                } else if each {
                    cx.op(id, Op::ForEach);
                    visit(cx, call, Role::Iter);
                } else {
                    cx.open(Kind::Item, Role::Item, node);
                    visit(cx, call, Role::Value);
                    cx.close();
                }
                body(cx, Some(next), node, Role::Body);
                cx.close();
                i += 1;
                continue;
            }
        }
        cx.nested(Role::Child, node, |cx| item(cx, node, Role::Child, scope));
    }
}

/// The macro call of a statement whose `;` is not in the source.
fn open_call<'t>(cx: &Cx<'_>, node: ts::Node<'t>) -> Option<ts::Node<'t>> {
    if node.kind() != "expression_statement" {
        return None;
    }
    let last = node.child(node.child_count().checked_sub(1)?)?;
    let call = *named(node).first()?;
    let shape = matches!(call.kind(), "call_expression" | "identifier");
    (shape && last.kind() == ";" && cx.text(last) != ";").then_some(call)
}

/// A body: always a `Block`.
pub fn body(cx: &mut Cx<'_>, node: Option<ts::Node<'_>>, at: ts::Node<'_>, role: Role) {
    let node = match node {
        Some(node) => node,
        None => {
            cx.b.open(Kind::Block, role, at.end_byte(), at.end_byte());
            cx.close();
            return;
        }
    };
    cx.open(Kind::Block, role, node);
    if node.kind() == "compound_statement" {
        items(cx, &named(node), Scope::code());
    } else {
        items(cx, &[node], Scope::code());
    }
    cx.close();
}

/// The field, or `Unread` where a broken tree lacks it.
pub fn must(cx: &mut Cx<'_>, node: Option<ts::Node<'_>>, at: ts::Node<'_>, role: Role) {
    match node {
        Some(node) => visit(cx, node, role),
        None => {
            cx.b.open(Kind::Unread, role, at.start_byte(), at.start_byte());
            cx.close();
        }
    }
}

fn need(cx: &mut Cx<'_>, node: ts::Node<'_>, field: &str, role: Role) {
    must(cx, node.child_by_field_name(field), node, role);
}

pub fn field(cx: &mut Cx<'_>, node: ts::Node<'_>, name: &str, role: Role) {
    if let Some(child) = node.child_by_field_name(name) {
        visit(cx, child, role);
    }
}

pub fn visit(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.nested(role, node, |cx| item(cx, node, role, Scope::code()));
}

fn all(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    for child in named(node) {
        visit(cx, child, role);
    }
}

/// `a, b` as two nodes of the same role.
fn spread(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let mut now = node;
    while now.kind() == "comma_expression" {
        need(cx, now, "left", role);
        match now.child_by_field_name("right") {
            Some(right) => now = right,
            None => return,
        }
    }
    visit(cx, now, role);
}

fn operator(text: &str) -> Op {
    match text {
        "+" => Op::Add,
        "-" => Op::Sub,
        "*" => Op::Mul,
        "/" => Op::Div,
        "%" => Op::Mod,
        "<<" => Op::Shl,
        ">>" => Op::Shr,
        "&" | "bitand" | "and_eq" => Op::BitAnd,
        "|" | "bitor" | "or_eq" => Op::BitOr,
        "^" | "xor" | "xor_eq" => Op::BitXor,
        "==" => Op::Eq,
        "!=" | "not_eq" => Op::Ne,
        "<" => Op::Lt,
        "<=" => Op::Le,
        ">" => Op::Gt,
        ">=" => Op::Ge,
        "<=>" => Op::Cmp,
        "&&" | "and" => Op::And,
        "||" | "or" => Op::Or,
        "," => Op::Comma,
        _ => Op::None,
    }
}

/// `void (*hook)() = f;` reads as a call of what `void(*hook)` gives.
fn pointer(
    cx: &mut Cx<'_>,
    node: ts::Node<'_>,
    inner: ts::Node<'_>,
    role: Role,
    scope: Scope<'_>,
) -> bool {
    let set = inner.kind() == "assignment_expression";
    let left = if set {
        inner.child_by_field_name("left")
    } else {
        Some(inner)
    };
    let found = left
        .filter(|n| n.kind() == "call_expression")
        .and_then(|outer| {
            let cast = outer.child_by_field_name("function")?;
            let list = outer.child_by_field_name("arguments")?;
            let kind = cast.child_by_field_name("function")?;
            let held = named(cast.child_by_field_name("arguments")?);
            let [held] = held[..] else { return None };
            let name = held.child_by_field_name("argument")?;
            let kinds = kind.kind() == "primitive_type"
                || scope.place != Place::Code && kind.kind() == "identifier";
            (cast.kind() == "call_expression"
                && kinds
                && named(list).is_empty()
                && held.kind() == "pointer_expression"
                && cx.text(held).starts_with('*')
                && name.kind() == "identifier")
                .then_some((kind, name))
        });
    let Some((kind, name)) = found else {
        return false;
    };
    cx.open(Kind::Let, role, node);
    visit(cx, name, Role::Target);
    let text = format!("{}(*)()", types::spelled(cx, kind));
    types::written(cx, Role::Type, kind, &text, None, &[]);
    if set {
        field(cx, inner, "right", Role::Value);
    }
    cx.close();
    true
}

/// Any node. Declarations need to know where they are: `scope`.
pub fn item(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, scope: Scope<'_>) {
    let unary = |cx: &mut Cx<'_>, op: Op, value: Option<ts::Node<'_>>| {
        let id = cx.open(Kind::Unary, role, node);
        cx.op(id, op);
        must(cx, value, node, Role::Value);
        cx.close();
    };
    let one = |cx: &mut Cx<'_>, kind: Kind, each: Role| {
        let id = cx.open(kind, role, node);
        all(cx, node, each);
        cx.close();
        id
    };
    let first = || named(node).into_iter().next();
    let member = scope.place == Place::Class;
    match node.kind() {
        // Transparent.
        "expression_statement" | "simple_requirement" => {
            if let Some(inner) = first() {
                if !pointer(cx, node, inner, role, scope) {
                    spread(cx, inner, role);
                }
            }
        }
        "extension_expression"
        | "condition_clause"
        | "linkage_specification"
        | "declaration_list"
            if role != Role::Child =>
        {
            let value = node.child_by_field_name("value");
            must(
                cx,
                value.or_else(|| named(node).into_iter().next_back()),
                node,
                role,
            );
        }
        "extension_expression" => must(cx, first(), node, role),
        "linkage_specification" => {
            if let Some(inner) = node.child_by_field_name("body") {
                item(cx, inner, role, scope);
            }
        }
        "declaration_list" => items(cx, &named(node), scope),
        "parenthesized_expression" => match named(node).as_slice() {
            [only] => visit(cx, *only, role),
            [] => must(cx, None, node, role),
            _ => {
                one(cx, Kind::Tuple, Role::Child);
            }
        },
        "attributed_statement" => {
            let inner = named(node)
                .into_iter()
                .filter(|n| n.kind() != "attribute_declaration");
            items(cx, &inner.collect::<Vec<_>>(), scope);
        }
        "access_specifier"
        | "seh_leave_statement"
        | "attribute_declaration"
        | "attribute_specifier" => {}
        "compound_statement" => {
            let id = cx.open(Kind::Block, role, node);
            if role != Role::Child && role != Role::Body {
                cx.flag(id, flag::VALUED);
            }
            items(cx, &named(node), Scope::code());
            cx.close();
        }

        // Declarations.
        "declaration" | "field_declaration" => declare::declaration(cx, node, role, scope),
        "function_definition" => declare::definition(cx, node, role, scope),
        "struct_specifier" | "union_specifier" | "class_specifier" | "enum_specifier" => {
            declare::class(cx, node, role, scope, None);
        }
        "enumerator" => declare::enumerator(cx, node, role),
        "type_definition" => declare::typedef(cx, node, role, scope),
        "alias_declaration" => {
            let name = node.child_by_field_name("name");
            declare::alias(cx, node, role, scope, name, |cx| {
                field(cx, node, "type", Role::Type)
            });
        }
        "namespace_definition" => {
            let id = cx.open(Kind::Class, role, node);
            cx.op(id, Op::Namespace);
            let name = node.child_by_field_name("name");
            let name = name.map_or(String::new(), |n| types::dotted(cx, n));
            cx.name(id, &name);
            if name.is_empty() {
                cx.flag(id, flag::PRIVATE);
            }
            if let Some(list) = node.child_by_field_name("body") {
                cx.open(Kind::Block, Role::Body, list);
                items(cx, &named(list), Scope::file());
                cx.close();
            }
            cx.close();
        }
        "namespace_alias_definition" => {
            let name = node.child_by_field_name("name");
            let target = named(node).into_iter().find(|n| Some(*n) != name);
            declare::alias(cx, node, role, scope, name, |cx| {
                if let Some(target) = target {
                    types::ty(cx, target, Role::Type);
                }
            });
        }
        "using_declaration" => declare::using(cx, node, role),
        "template_declaration" => declare::template(cx, node, role, scope),
        "template_instantiation" => declare::declaration(cx, node, role, scope),
        "friend_declaration" => {
            for inner in named(node) {
                if matches!(inner.kind(), "declaration" | "function_definition") {
                    item(cx, inner, role, Scope::file());
                } else {
                    types::ty(cx, inner, role);
                }
            }
        }
        "concept_definition" => {
            cx.open(Kind::Let, role, node);
            need(cx, node, "name", Role::Target);
            let value = named(node).into_iter().nth(1);
            must(cx, value, node, Role::Value);
            cx.close();
        }
        "static_assert_declaration" => {
            cx.open(Kind::Assert, role, node);
            need(cx, node, "condition", Role::Cond);
            field(cx, node, "message", Role::Value);
            cx.close();
        }

        // The preprocessor.
        "preproc_include" => include(cx, node, node.child_by_field_name("path"), role),
        "preproc_def" | "preproc_function_def" => declare::define(cx, node, role),
        "preproc_call" => directive(cx, node, role),
        "preproc_if" | "preproc_ifdef" | "preproc_elif" | "preproc_elifdef" => {
            conditional(cx, node, role, scope);
        }
        "preproc_defined" => unary(cx, Op::Defined, first()),

        // Control.
        "if_statement" => {
            let test = node.child_by_field_name("condition");
            scoped(cx, node, role, test, |cx, role| {
                cx.open(Kind::If, role, node);
                must(cx, test, node, Role::Cond);
                body(
                    cx,
                    node.child_by_field_name("consequence"),
                    node,
                    Role::Then,
                );
                if let Some(other) = node.child_by_field_name("alternative") {
                    let other = named(other).into_iter().next().unwrap_or(other);
                    let plain = other.kind() == "if_statement";
                    if plain {
                        visit(cx, other, Role::Else);
                    } else {
                        body(cx, Some(other), node, Role::Else);
                    }
                }
                cx.close();
            });
        }
        "conditional_expression" => match node.child_by_field_name("consequence") {
            Some(then) => {
                let id = cx.open(Kind::If, role, node);
                cx.flag(id, flag::VALUED);
                need(cx, node, "condition", Role::Cond);
                visit(cx, then, Role::Then);
                need(cx, node, "alternative", Role::Else);
                cx.close();
            }
            None => {
                // GNU `a ?: b`.
                let id = cx.open(Kind::Binary, role, node);
                cx.op(id, Op::Or);
                need(cx, node, "condition", Role::Left);
                need(cx, node, "alternative", Role::Right);
                cx.close();
            }
        },
        "while_statement" | "do_statement" => {
            let id = cx.open(Kind::Loop, role, node);
            let again = node.kind() == "do_statement";
            cx.op(id, if again { Op::DoWhile } else { Op::While });
            if !again {
                need(cx, node, "condition", Role::Cond);
            }
            body(cx, node.child_by_field_name("body"), node, Role::Body);
            if again {
                need(cx, node, "condition", Role::Cond);
            }
            cx.close();
        }
        "for_statement" => {
            let id = cx.open(Kind::Loop, role, node);
            let part = |name: &str| node.child_by_field_name(name);
            let (init, test, step) = (part("initializer"), part("condition"), part("update"));
            let endless = init.is_none() && test.is_none() && step.is_none();
            cx.op(id, if endless { Op::Infinite } else { Op::ForC });
            for (child, role) in [(init, Role::Init), (test, Role::Cond), (step, Role::Step)] {
                match child {
                    Some(child) if role == Role::Cond => visit(cx, child, role),
                    Some(child) => spread(cx, child, role),
                    None => {}
                }
            }
            body(cx, part("body"), node, Role::Body);
            cx.close();
        }
        "for_range_loop" => {
            let id = cx.open(Kind::Loop, role, node);
            cx.op(id, Op::ForEach);
            if let Some(init) = node
                .child_by_field_name("initializer")
                .and_then(|i| named(i).into_iter().next())
            {
                visit(cx, init, Role::Init);
            }
            let bound = types::declared(cx, node.child_by_field_name("declarator"), 0);
            let text = types::head(cx, node) + &bound.suffix;
            declare::typed(cx, node, &text, &bound);
            targets(cx, &bound, node, Role::Target);
            need(cx, node, "right", Role::Iter);
            body(cx, node.child_by_field_name("body"), node, Role::Body);
            cx.close();
        }
        "switch_statement" => {
            let test = node.child_by_field_name("condition");
            scoped(cx, node, role, test, |cx, role| {
                cx.open(Kind::Switch, role, node);
                must(cx, test, node, Role::Subject);
                if let Some(list) = node.child_by_field_name("body") {
                    cases(cx, list);
                }
                cx.close();
            });
        }
        "case_statement" => {
            // Inside a loop inside its switch (Duff's device).
            let arm = Arm::read(node);
            arm.write(cx, role);
        }
        "break_statement" => {
            one(cx, Kind::Break, Role::Value);
        }
        "continue_statement" => {
            one(cx, Kind::Continue, Role::Value);
        }
        "goto_statement" => {
            let id = cx.open(Kind::Goto, role, node);
            let label = node.child_by_field_name("label").map_or("", |l| cx.text(l));
            cx.name(id, label);
            cx.close();
        }
        "labeled_statement" => {
            let label = node.child_by_field_name("label");
            let id = cx.open(Kind::Label, role, node);
            let text = label.map_or("", |l| cx.text(l));
            cx.name(id, text);
            let rest = named(node).into_iter().find(|n| Some(*n) != label);
            if let Some(rest) = rest.filter(|r| cx.text(*r) != ";") {
                body(cx, Some(rest), node, Role::Body);
            }
            cx.close();
        }
        "return_statement" | "co_return_statement" => {
            one(cx, Kind::Return, Role::Value);
        }
        "co_yield_statement" => {
            one(cx, Kind::Yield, Role::Value);
        }
        "throw_statement" => {
            one(cx, Kind::Throw, Role::Value);
        }
        "try_statement" | "constructor_try_statement" | "seh_try_statement" => {
            cx.open(Kind::Try, role, node);
            body(cx, node.child_by_field_name("body"), node, Role::Body);
            for clause in named(node) {
                match clause.kind() {
                    "catch_clause" => catch(cx, clause),
                    "seh_except_clause" => {
                        cx.open(Kind::Catch, Role::Catch, clause);
                        field(cx, clause, "filter", Role::Guard);
                        body(cx, clause.child_by_field_name("body"), clause, Role::Body);
                        cx.close();
                    }
                    "seh_finally_clause" => {
                        body(
                            cx,
                            clause.child_by_field_name("body"),
                            clause,
                            Role::Finally,
                        );
                    }
                    _ => {}
                }
            }
            cx.close();
        }

        // Names.
        "identifier"
        | "field_identifier"
        | "statement_identifier"
        | "type_identifier"
        | "namespace_identifier" => {
            let text = cx.text(node);
            let plain = text.bytes().all(crate::tokens::wordy);
            if !plain || repair::is_type_word(text.as_bytes()) {
                covered(cx, node, role);
            } else if node.kind() == "type_identifier" {
                types::ty(cx, node, role);
            } else {
                cx.leaf(Kind::Name, role, node, text);
            }
        }
        "this" => {
            cx.open(Kind::This, role, node);
            cx.close();
        }
        "field_expression" => {
            if node.child_by_field_name("operator").is_some_and(|o| {
                // `->*`: the repair blanks the star.
                cx.text(o) == ".*" || cx.source.as_bytes().get(o.end_byte()) == Some(&b'*')
            }) {
                cx.open(Kind::Index, role, node);
                need(cx, node, "argument", Role::Object);
                need(cx, node, "field", Role::Index);
                cx.close();
            } else {
                reach(cx, node, role, "argument", "field");
            }
        }
        "qualified_identifier" => {
            let name = node.child_by_field_name("name");
            if name.is_some_and(|n| n.kind() == "pointer_type_declarator") {
                types::ty(cx, node, role);
            } else {
                reach(cx, node, role, "scope", "name");
            }
        }
        "template_function" | "template_method" => {
            // `f<int>` without a call.
            cx.open(Kind::Index, role, node);
            need(cx, node, "name", Role::Object);
            if let Some(list) = node.child_by_field_name("arguments") {
                types::arguments(cx, list, Role::Index);
            }
            cx.close();
        }
        "dependent_name" => must(cx, first(), node, role),
        "operator_name" | "destructor_name" | "operator_cast" => {
            let name = types::dotted(cx, node);
            cx.leaf(Kind::Name, role, node, &name);
        }
        "subscript_expression" => {
            cx.open(Kind::Index, role, node);
            need(cx, node, "argument", Role::Object);
            field(cx, node, "index", Role::Index);
            if let Some(list) = node.child_by_field_name("indices") {
                all(cx, list, Role::Index);
            }
            cx.close();
        }

        // Calls.
        "call_expression" => call(cx, node, role),
        "new_expression" => {
            let id = cx.open(Kind::Call, role, node);
            cx.flag(id, flag::NEW);
            let kind = node.child_by_field_name("type");
            match node.child_by_field_name("declarator") {
                Some(size) => {
                    // `new T[n]`
                    cx.open(Kind::Index, Role::Callee, node);
                    constructed(cx, kind, node, Role::Object);
                    let mut size = Some(size);
                    while let Some(part) = size {
                        field(cx, part, "length", Role::Index);
                        size = named(part)
                            .into_iter()
                            .find(|n| n.kind() == "new_declarator");
                    }
                    cx.close();
                }
                None => constructed(cx, kind, node, Role::Callee),
            }
            if let Some(place) = node.child_by_field_name("placement") {
                for value in named(place) {
                    let id = cx.open(Kind::NamedArg, Role::Arg, value);
                    cx.name(id, "placement");
                    visit(cx, value, Role::Value);
                    cx.close();
                }
            }
            if let Some(list) = node.child_by_field_name("arguments") {
                all(cx, list, Role::Arg);
            }
            cx.close();
        }
        "delete_expression" => {
            one(cx, Kind::Delete, Role::Value);
        }
        "cast_expression" => cast(
            cx,
            node,
            role,
            node.child_by_field_name("type"),
            node.child_by_field_name("value"),
        ),
        "sizeof_expression" => {
            let operand = node
                .child_by_field_name("type")
                .or_else(|| node.child_by_field_name("value"));
            unary(cx, Op::SizeOf, operand);
        }
        "alignof_expression"
        | "offsetof_expression"
        | "generic_expression"
        | "gnu_asm_expression" => {
            builtin(cx, node, role);
        }

        // Operators.
        "assignment_expression" => {
            let id = cx.open(Kind::Assign, role, node);
            let op = node
                .child_by_field_name("operator")
                .map_or("", |o| cx.text(o));
            cx.op(id, operator(op.trim_end_matches('=')));
            if op.ends_with("_eq") {
                cx.op(id, operator(op));
            }
            if role != Role::Child && role != Role::Init && role != Role::Step {
                cx.flag(id, flag::VALUED);
            }
            need(cx, node, "left", Role::Target);
            need(cx, node, "right", Role::Value);
            cx.close();
        }
        "update_expression" => {
            let id = cx.open(Kind::Assign, role, node);
            let sign = node.child_by_field_name("operator");
            let minus = sign.is_some_and(|o| cx.text(o) == "--");
            cx.op(id, if minus { Op::Sub } else { Op::Add });
            if role != Role::Child && role != Role::Init && role != Role::Step {
                cx.flag(id, flag::VALUED);
            }
            need(cx, node, "argument", Role::Target);
            let one = cx.leaf(Kind::Literal, Role::Value, sign.unwrap_or(node), "1");
            cx.op(one, Op::Int);
            cx.close();
        }
        "binary_expression" | "constraint_conjunction" | "constraint_disjunction" => {
            let id = cx.open(Kind::Binary, role, node);
            let op = node
                .child_by_field_name("operator")
                .map_or("", |o| cx.text(o));
            cx.op(id, operator(op));
            need(cx, node, "left", Role::Left);
            need(cx, node, "right", Role::Right);
            cx.close();
        }
        "comma_expression" => {
            let id = cx.open(Kind::Binary, role, node);
            cx.op(id, Op::Comma);
            need(cx, node, "left", Role::Left);
            need(cx, node, "right", Role::Right);
            cx.close();
        }
        "unary_expression" | "pointer_expression" => {
            let op = match node
                .child_by_field_name("operator")
                .map_or("", |o| cx.text(o))
            {
                "!" | "not" => Op::Not,
                "~" | "compl" => Op::BitNot,
                "-" => Op::Neg,
                "*" => Op::Deref,
                "&" | "&&" => Op::Ref,
                _ => Op::Pos,
            };
            unary(cx, op, node.child_by_field_name("argument"));
        }
        "co_await_expression" => unary(cx, Op::Await, node.child_by_field_name("argument")),
        "parameter_pack_expansion" => {
            cx.open(Kind::Spread, role, node);
            need(cx, node, "pattern", Role::Value);
            cx.close();
        }
        "fold_expression" => fold(cx, node, role),

        // Containers and literals.
        "initializer_list" => {
            let pairs = named(node).iter().any(|n| n.kind() == "initializer_pair");
            one(
                cx,
                if pairs { Kind::Composite } else { Kind::List },
                Role::Child,
            );
        }
        "initializer_pair" => {
            let path = fields(node, "designator");
            pair(cx, node, role, &path);
        }
        "compound_literal_expression" => {
            let kind = node.child_by_field_name("type");
            composite(cx, node, role, kind, node.child_by_field_name("value"));
        }
        "lambda_expression" => declare::lambda(cx, node, role),
        "requires_expression" => declare::requires(cx, node, role),
        "requires_clause" => need(cx, node, "constraint", role),
        "compound_requirement" => {
            must(cx, first(), node, role);
            if let Some(kind) = named(node)
                .into_iter()
                .find(|n| n.kind() == "trailing_return_type")
            {
                all(cx, kind, role);
            }
        }
        "type_requirement" => {
            if let Some(kind) = first() {
                types::ty(cx, kind, role);
            }
        }
        "number_literal" => number(cx, node, role),
        "user_defined_literal" => {
            let float = cx.text(node).starts_with(|c: char| c.is_ascii_digit());
            let kind = first().map_or("", |n| n.kind());
            let op = match kind {
                "char_literal" => Op::Char,
                "number_literal" if !float || cx.text(node).contains('.') => Op::Float,
                "number_literal" => Op::Int,
                _ => Op::Str,
            };
            cx.literal(role, node, op);
        }
        "char_literal" => {
            cx.literal(role, node, Op::Char);
        }
        "string_literal" | "raw_string_literal" | "system_lib_string" => {
            if cx.text(node).ends_with(['"', '>']) || cx.text(node).starts_with('"') {
                cx.literal(role, node, Op::Str);
            } else {
                // A macro between strings.
                covered(cx, node, role);
            }
        }
        "concatenated_string" => {
            let parts = named(node);
            // In bytes: a string cut by a line break may end inside a character.
            let source = cx.source.as_bytes();
            let text = |n: &ts::Node<'_>| {
                n.kind() != "identifier" && source[..n.end_byte()].ends_with(b"\"")
            };
            if parts.iter().all(text) {
                cx.literal(role, node, Op::Str);
            } else {
                let id = cx.open(Kind::Template, role, node);
                let whole = cx.text(node);
                cx.name(id, whole);
                for part in parts.iter().filter(|p| !text(p)) {
                    visit(cx, *part, Role::Part);
                }
                cx.close();
            }
        }
        "true" | "false" => {
            cx.literal(role, node, Op::Bool);
        }
        "null" => {
            cx.literal(role, node, Op::Null);
        }

        // Types.
        "type_descriptor"
        | "primitive_type"
        | "sized_type_specifier"
        | "template_type"
        | "decltype"
        | "dependent_type"
        | "placeholder_type_specifier"
        | "auto"
        | "macro_type_specifier"
        | "nested_namespace_specifier" => types::ty(cx, node, role),
        "type_parameter_pack_expansion" => {
            cx.open(Kind::Spread, role, node);
            need(cx, node, "pattern", Role::Value);
            cx.close();
        }

        "ERROR" => cx.opaque(role, node, |cx| {
            let nodes = named(node);
            if member || scope.place == Place::File {
                items(cx, &nodes, scope);
            } else {
                items(cx, &nodes, Scope::code());
            }
        }),
        _ => cx.opaque(role, node, |cx| all(cx, node, Role::Child)),
    }
}

/// `if (init; test)` is `{ init; if (test) }`.
fn scoped(
    cx: &mut Cx<'_>,
    node: ts::Node<'_>,
    role: Role,
    test: Option<ts::Node<'_>>,
    statement: impl FnOnce(&mut Cx<'_>, Role),
) {
    let init = test.and_then(|t| t.child_by_field_name("initializer"));
    match init.and_then(|i| named(i).into_iter().next()) {
        Some(init) => {
            cx.open(Kind::Block, role, node);
            visit(cx, init, Role::Child);
            statement(cx, Role::Child);
            cx.close();
        }
        None => statement(cx, role),
    }
}

pub fn targets(cx: &mut Cx<'_>, bound: &types::Declared<'_>, at: ts::Node<'_>, role: Role) {
    match (bound.binding, bound.name) {
        (Some(list), _) => all(cx, list, role),
        (None, Some(name)) => {
            let text = types::dotted(cx, name);
            cx.leaf(Kind::Name, role, name, &text);
        }
        _ => must(cx, None, at, role),
    }
}

/// One arm of a `switch`: the labels, then the statements up to the next one.
#[derive(Default)]
struct Arm<'t> {
    at: Option<ts::Node<'t>>,
    default: bool,
    patterns: Vec<ts::Node<'t>>,
    body: Vec<ts::Node<'t>>,
}

impl<'t> Arm<'t> {
    fn read(node: ts::Node<'t>) -> Self {
        let value = node.child_by_field_name("value");
        Self {
            at: Some(node),
            default: value.is_none(),
            patterns: value.into_iter().collect(),
            body: named(node)
                .into_iter()
                .filter(|n| Some(*n) != value)
                .collect(),
        }
    }

    fn write(&self, cx: &mut Cx<'_>, role: Role) {
        let Some(start) = self.at.or(self.body.first().copied()) else {
            return;
        };
        let last = self.body.last().unwrap_or(&start);
        let end = last.end_byte().max(start.end_byte());
        let id = cx.b.open(Kind::Case, role, start.start_byte(), end);
        if self.default {
            cx.flag(id, flag::DEFAULT);
        }
        for pattern in &self.patterns {
            visit(cx, *pattern, Role::Pattern);
        }
        let from = self.body.first().map_or(end, |b| b.start_byte());
        cx.b.open(Kind::Block, Role::Body, from, end);
        items(cx, &self.body, Scope::code());
        cx.close();
        cx.close();
    }
}

fn cases(cx: &mut Cx<'_>, list: ts::Node<'_>) {
    let mut arms: Vec<Arm<'_>> = Vec::new();
    let mut queue: Vec<ts::Node<'_>> = named(list).into_iter().rev().collect();
    while let Some(node) = queue.pop() {
        if node.kind() == "case_statement" {
            let next = Arm::read(node);
            match arms.last_mut() {
                // `case 1: case 2:`, or declarations before the first label.
                Some(last) if last.body.is_empty() || last.at.is_none() => {
                    last.at.get_or_insert(node);
                    last.default |= next.default;
                    last.patterns.extend(next.patterns);
                    last.body.extend(next.body);
                }
                _ => arms.push(next),
            }
        } else if node.kind().starts_with("preproc_") && holds_case(node, 0) {
            // Labels under an `#if`: the arms of every branch.
            let skip = [
                node.child_by_field_name("condition"),
                node.child_by_field_name("name"),
            ];
            let inner = named(node)
                .into_iter()
                .filter(|n| !skip.contains(&Some(*n)));
            queue.extend(inner.collect::<Vec<_>>().into_iter().rev());
        } else {
            if arms.is_empty() {
                arms.push(Arm::default());
            }
            if let Some(last) = arms.last_mut() {
                last.body.push(node);
            }
        }
    }
    for arm in arms {
        arm.write(cx, Role::Case);
    }
}

fn holds_case(node: ts::Node<'_>, depth: usize) -> bool {
    depth < 20
        && named(node).into_iter().any(|n| {
            n.kind() == "case_statement"
                || n.kind().starts_with("preproc_") && holds_case(n, depth + 1)
        })
}

fn catch(cx: &mut Cx<'_>, clause: ts::Node<'_>) {
    cx.open(Kind::Catch, Role::Catch, clause);
    let list = clause
        .child_by_field_name("parameters")
        .map_or(Vec::new(), named);
    for parameter in list {
        let bound = types::declared(cx, parameter.child_by_field_name("declarator"), 0);
        let text = types::whole(cx, parameter, 0);
        types::written(
            cx,
            Role::Type,
            parameter,
            &text,
            parameter.child_by_field_name("type"),
            &[],
        );
        if bound.name.is_some() {
            targets(cx, &bound, parameter, Role::Target);
        }
    }
    body(cx, clause.child_by_field_name("body"), clause, Role::Body);
    cx.close();
}

fn conditional(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, scope: Scope<'_>) {
    let id = cx.open(Kind::If, role, node);
    cx.op(id, Op::Preproc);
    let test = node
        .child_by_field_name("condition")
        .or_else(|| node.child_by_field_name("name"));
    match test {
        Some(name) if node.child_by_field_name("condition").is_none() => {
            let not = has_token(node, "#ifndef") || has_token(node, "#elifndef");
            if not {
                let id = cx.open(Kind::Unary, Role::Cond, name);
                cx.op(id, Op::Not);
            }
            let id = cx.open(
                Kind::Unary,
                if not { Role::Value } else { Role::Cond },
                name,
            );
            cx.op(id, Op::Defined);
            visit(cx, name, Role::Value);
            cx.close();
            if not {
                cx.close();
            }
        }
        test => must(cx, test, node, Role::Cond),
    }
    let other = node.child_by_field_name("alternative");
    let inner: Vec<_> = named(node)
        .into_iter()
        .filter(|n| Some(*n) != test && Some(*n) != other)
        .collect();
    let branch = |cx: &mut Cx<'_>, role: Role, nodes: &[ts::Node<'_>], at: ts::Node<'_>| {
        let start = nodes.first().map_or(at.end_byte(), |n| n.start_byte());
        let end = nodes.last().map_or(at.end_byte(), |n| n.end_byte());
        cx.b.open(Kind::Block, role, start, end);
        items(cx, nodes, scope);
        cx.close();
    };
    branch(cx, Role::Then, &inner, test.unwrap_or(node));
    match other {
        Some(other) if other.kind() == "preproc_else" => {
            branch(cx, Role::Else, &named(other), other)
        }
        Some(other) => cx.nested(Role::Else, other, |cx| {
            conditional(cx, other, Role::Else, scope)
        }),
        None => {}
    }
    cx.close();
}

fn include(cx: &mut Cx<'_>, at: ts::Node<'_>, path: Option<ts::Node<'_>>, role: Role) {
    let text = path.map_or(cx.text(at), |p| cx.text(p));
    let text = text.split_once("include").map_or(text, |(_, p)| p).trim();
    let id = cx.open(Kind::Import, role, at);
    cx.name(id, text.trim_matches(['"', '<', '>']));
    cx.close();
}

/// `#pragma omp …`, `#error …`: a call the compiler answers.
fn directive(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let name = node
        .child_by_field_name("directive")
        .map_or("", |d| cx.text(d));
    let name = name.trim_start_matches('#').trim_start();
    let argument = node.child_by_field_name("argument");
    if name.starts_with("include") || name == "import" {
        return include(cx, node, argument, role);
    }
    if matches!(name, "undef" | "line") || argument.is_some_and(|a| cx.text(a).trim() == "once") {
        return;
    }
    let id = cx.open(Kind::Call, role, node);
    cx.flag(id, flag::MACRO);
    cx.leaf(Kind::Name, Role::Callee, node, &format!("#{name}"));
    if let Some(argument) = argument {
        let text = cx.text(argument).trim();
        let id = cx.leaf(Kind::Literal, Role::Arg, argument, text);
        cx.op(id, Op::Symbol);
    }
    cx.close();
}

/// `a.b`, `a->b`, `A::b`; `b` may be a template or a qualified name.
fn reach(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, object: &str, name: &str) {
    let Some(mut target) = node.child_by_field_name(name) else {
        return must(cx, None, node, role);
    };
    if target.kind() == "dependent_name" {
        target = named(target).into_iter().next().unwrap_or(target);
    }
    // `A::(B::c)` and `a.(B::c)`: the outermost name comes last.
    let mut scopes = [node.child_by_field_name(object)];
    let mut names = Vec::new();
    while target.kind() == "qualified_identifier" {
        if let Some(scope) = target.child_by_field_name("scope") {
            names.push(scope);
        }
        match target.child_by_field_name("name") {
            Some(inner) => target = inner,
            None => break,
        }
        if target.kind() == "dependent_name" {
            target = named(target).into_iter().next().unwrap_or(target);
        }
    }
    names.push(target);
    if names.len() > 1 && scopes[0].is_none() {
        // `::A::b`
        scopes[0] = Some(names.remove(0));
    }
    let start = node.start_byte();
    let mut inner = Vec::new();
    for (i, part) in names.iter().enumerate().rev() {
        let role = if i + 1 == names.len() {
            role
        } else {
            Role::Object
        };
        let plain = matches!(
            part.kind(),
            "template_function" | "template_method" | "template_type"
        );
        let id = if plain {
            // `a.f<T>` outside a call.
            let index = cx.b.open(Kind::Index, role, start, part.end_byte());
            inner.push(Some(*part));
            let _ = index;
            cx.b.open(Kind::Member, Role::Object, start, part.end_byte())
        } else {
            inner.push(None);
            cx.b.open(Kind::Member, role, start, part.end_byte())
        };
        let text = types::dotted(cx, *part);
        cx.name(id, &text);
    }
    if let Some(object) = scopes[0] {
        if matches!(object.kind(), "template_type" | "decltype") {
            types::ty(cx, object, Role::Object);
        } else {
            visit(cx, object, Role::Object);
        }
    }
    for generic in inner.into_iter().rev() {
        cx.close();
        if let Some(generic) = generic {
            if let Some(list) = generic.child_by_field_name("arguments") {
                types::arguments(cx, list, Role::Index);
            }
            cx.close();
        }
    }
}

const CASTS: [&str; 6] = [
    "static_cast",
    "dynamic_cast",
    "reinterpret_cast",
    "const_cast",
    "bit_cast",
    "any_cast",
];

fn call(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let callee = node.child_by_field_name("function");
    let list = node.child_by_field_name("arguments");
    let arguments = list.map_or(Vec::new(), named);
    if let Some(callee) = callee {
        if callee.kind() == "primitive_type" {
            return cast(cx, node, role, Some(callee), arguments.first().copied());
        }
        let generic = template(callee);
        let name = generic
            .and_then(|g| g.child_by_field_name("name"))
            .map_or("", |n| cx.text(n));
        if let Some(types) = generic.and_then(|g| g.child_by_field_name("arguments")) {
            if CASTS[..4].contains(&name) && callee == generic.unwrap_or(callee) {
                let kind = named(types).into_iter().next();
                return cast(cx, node, role, kind, arguments.first().copied());
            }
        }
    }
    cx.open(Kind::Call, role, node);
    match callee.map(|c| (c, template(c))) {
        Some((callee, Some(generic))) => {
            // `a::f<T>(x)`: the arguments of the template go to the call.
            match callee == generic {
                true => need(cx, generic, "name", Role::Callee),
                false => {
                    let text = generic
                        .child_by_field_name("name")
                        .map_or(String::new(), |n| types::dotted(cx, n));
                    let id = cx.open(Kind::Member, Role::Callee, callee);
                    cx.name(id, &text);
                    let object = callee
                        .child_by_field_name("argument")
                        .or_else(|| callee.child_by_field_name("scope"));
                    if let Some(object) = object {
                        scope_chain(cx, callee, object, generic);
                    }
                    cx.close();
                }
            }
            if let Some(list) = generic.child_by_field_name("arguments") {
                types::arguments(cx, list, Role::Type);
            }
        }
        Some((callee, None)) => visit(cx, callee, Role::Callee),
        None => must(cx, None, node, Role::Callee),
    }
    for argument in arguments {
        visit(cx, argument, Role::Arg);
    }
    cx.close();
}

/// The object of `a::b::f<T>`: `a::b`.
fn scope_chain(cx: &mut Cx<'_>, callee: ts::Node<'_>, object: ts::Node<'_>, last: ts::Node<'_>) {
    let mut scopes = vec![object];
    let mut now = callee
        .child_by_field_name("name")
        .or_else(|| callee.child_by_field_name("field"));
    while let Some(node) = now.filter(|n| *n != last && n.kind() == "qualified_identifier") {
        scopes.extend(node.child_by_field_name("scope"));
        now = node.child_by_field_name("name");
    }
    let mut roles = Role::Object;
    for scope in scopes[1..].iter().rev() {
        let id =
            cx.b.open(Kind::Member, roles, object.start_byte(), scope.end_byte());
        let text = types::dotted(cx, *scope);
        cx.name(id, &text);
        roles = Role::Object;
    }
    visit(cx, object, roles);
    for _ in 1..scopes.len() {
        cx.close();
    }
}

/// The `f<T>` a callee ends with.
fn template(node: ts::Node<'_>) -> Option<ts::Node<'_>> {
    let mut now = node;
    loop {
        match now.kind() {
            "template_function" | "template_method" => return Some(now),
            "field_expression" => now = now.child_by_field_name("field")?,
            "qualified_identifier" => now = now.child_by_field_name("name")?,
            "dependent_name" => now = named(now).into_iter().next()?,
            _ => return None,
        }
    }
}

fn cast(
    cx: &mut Cx<'_>,
    node: ts::Node<'_>,
    role: Role,
    kind: Option<ts::Node<'_>>,
    value: Option<ts::Node<'_>>,
) {
    cx.open(Kind::Cast, role, node);
    match kind {
        Some(kind) => types::ty(cx, kind, Role::Type),
        None => must(cx, None, node, Role::Type),
    }
    must(cx, value, node, Role::Value);
    cx.close();
}

/// The class a `new` or a declaration constructs, as a `Name` or a `Member`.
pub fn constructed(cx: &mut Cx<'_>, kind: Option<ts::Node<'_>>, at: ts::Node<'_>, role: Role) {
    let Some(kind) = kind else {
        return must(cx, None, at, role);
    };
    if kind.kind() == "qualified_identifier" {
        return visit(cx, kind, role);
    }
    let name = match kind.kind() {
        "template_type" => types::dotted(cx, kind),
        _ => types::base(cx, kind),
    };
    cx.leaf(Kind::Name, role, kind, &name);
    if kind.kind() == "template_type" && role == Role::Callee {
        if let Some(list) = kind.child_by_field_name("arguments") {
            types::arguments(cx, list, Role::Type);
        }
    }
}

/// `T{…}`, `(T){…}`
pub fn composite(
    cx: &mut Cx<'_>,
    at: ts::Node<'_>,
    role: Role,
    kind: Option<ts::Node<'_>>,
    list: Option<ts::Node<'_>>,
) {
    cx.open(Kind::Composite, role, at);
    if let Some(kind) = kind {
        types::ty(cx, kind, Role::Type);
    }
    if let Some(list) = list {
        all(cx, list, Role::Child);
    }
    cx.close();
}

/// `.a.b[1] = v`: one `Entry` per step.
fn pair(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, path: &[ts::Node<'_>]) {
    let Some((step, rest)) = path.split_first() else {
        return must(cx, node.child_by_field_name("value"), node, role);
    };
    let id = cx.open(Kind::Entry, role, node);
    let inner = named(*step);
    match step.kind() {
        "field_designator" | "field_identifier" => {
            let name = inner.first().map_or(cx.text(*step), |n| cx.text(*n));
            cx.name(id, name);
        }
        "subscript_range_designator" => {
            let range = cx.open(Kind::Range, Role::Key, *step);
            cx.flag(range, flag::INCLUSIVE);
            field(cx, *step, "start", Role::Lo);
            field(cx, *step, "end", Role::Hi);
            cx.close();
        }
        _ => {
            if let Some(index) = inner.first() {
                visit(cx, *index, Role::Key);
            }
        }
    }
    if rest.is_empty() {
        need(cx, node, "value", Role::Value);
    } else {
        cx.open(Kind::Composite, Role::Value, node);
        pair(cx, node, Role::Child, rest);
        cx.close();
    }
    cx.close();
}

/// `(… + xs)`, `(xs + …)`, `(a + … + xs)`
fn fold(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let op = node
        .child_by_field_name("operator")
        .map_or(Op::None, |o| operator(cx.text(o)));
    let sides = named(node);
    let side = |cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role| {
        cx.open(Kind::Spread, role, node);
        visit(cx, node, Role::Value);
        cx.close();
    };
    if let [left, right] = sides.as_slice() {
        let id = cx.open(Kind::Binary, role, node);
        cx.op(id, op);
        visit(cx, *left, Role::Left);
        side(cx, *right, Role::Right);
    } else {
        let id = cx.open(Kind::Unary, role, node);
        cx.op(id, op);
        match sides.first() {
            Some(only) => side(cx, *only, Role::Value),
            None => must(cx, None, node, Role::Value),
        }
    }
    cx.close();
}

fn number(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let text = cx.text(node);
    let digits = text.trim_start_matches(['-', '+']);
    let hex = digits.starts_with("0x") || digits.starts_with("0X");
    let float = if hex {
        digits.contains(['p', 'P', '.'])
    } else {
        digits.contains(['.', 'e', 'E', 'f', 'F'])
    };
    let op = if float { Op::Float } else { Op::Int };
    if digits.len() == text.len() {
        cx.literal(role, node, op);
        return;
    }
    // `-1` is one token here.
    let id = cx.open(Kind::Unary, role, node);
    cx.op(
        id,
        if text.starts_with('-') {
            Op::Neg
        } else {
            Op::Pos
        },
    );
    let id = cx.b.leaf(
        Kind::Literal,
        Role::Value,
        node.start_byte() + 1,
        node.end_byte(),
        digits,
    );
    cx.op(id, op);
    cx.close();
}

/// `offsetof`, `_Alignof`, `_Generic`, `asm`: calls the compiler answers.
fn builtin(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Call, role, node);
    cx.flag(id, flag::MACRO);
    if let Some(word) = node.child(0) {
        let asm = node.kind() == "gnu_asm_expression";
        let text = if asm { "asm" } else { cx.text(word) };
        cx.leaf(Kind::Name, Role::Callee, word, text);
    }
    let mut kind = None;
    for part in named(node) {
        match part.kind() {
            "gnu_asm_qualifier" => {}
            "gnu_asm_output_operand_list" | "gnu_asm_input_operand_list" => {
                for operand in fields(part, "operand") {
                    field(cx, operand, "constraint", Role::Arg);
                    field(cx, operand, "value", Role::Arg);
                }
            }
            "gnu_asm_clobber_list" | "gnu_asm_goto_list" => all(cx, part, Role::Arg),
            "type_descriptor" if node.kind() == "generic_expression" => kind = Some(part),
            _ => match kind.take() {
                Some(kind) => {
                    let id = cx.b.open(
                        Kind::NamedArg,
                        Role::Arg,
                        kind.start_byte(),
                        part.end_byte(),
                    );
                    let text = types::whole(cx, kind, 0);
                    cx.name(id, &text);
                    visit(cx, part, Role::Value);
                    cx.close();
                }
                None => visit(cx, part, Role::Arg),
            },
        }
    }
    cx.close();
}

/// An identifier that stands for text the grammar does not read there.
fn covered(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let text = cx.text(node);
    if text.starts_with('#') {
        return include(cx, node, None, role);
    }
    if text.starts_with("operator") {
        let text: String = text.split_whitespace().collect();
        cx.leaf(Kind::Name, role, node, &text);
        return;
    }
    if repair::is_type(text.as_bytes()) {
        let text = types::untagged(text);
        cx.leaf(Kind::Type, role, node, &text);
        return;
    }
    if let Some((low, high)) = text
        .split_once("...")
        .filter(|(l, h)| !l.is_empty() && !h.is_empty())
    {
        let id = cx.open(Kind::Range, role, node);
        cx.flag(id, flag::INCLUSIVE);
        let start = node.start_byte();
        fragment(cx, node, low, start, Role::Lo);
        fragment(cx, node, high, start + low.len() + 3, Role::Hi);
        cx.close();
        return;
    }
    let start = node.start_byte();
    if text.matches('(').count() == text.matches(')').count() + 1 {
        // `FOR_EACH(a, b`: see `Shop::calls`.
        return fragment(cx, node, &format!("{text})"), start, role);
    }
    fragment(cx, node, text, start, role);
}

/// Read `text` as an expression, or say it is a symbol.
fn fragment(cx: &mut Cx<'_>, at: ts::Node<'_>, text: &str, start: usize, role: Role) {
    let cpp = is_cpp(at);
    if let Some(tree) = expression(text, cpp, cx.depth) {
        graft(cx, &tree, start, role);
    } else if let Some(tree) =
        statements(text, cpp, cx.depth).filter(|t| t.children(0).count() == 1)
    {
        graft(cx, &tree, start, role);
    } else {
        let words: Vec<_> = text.split_whitespace().collect();
        let id = cx.b.leaf(
            Kind::Literal,
            role,
            start,
            start + text.len(),
            &words.join(" "),
        );
        cx.op(id, Op::Symbol);
    }
}

pub fn is_cpp(node: ts::Node<'_>) -> bool {
    *node.language() == repair::grammar(true)
}

/// Fragments read inside fragments stop here.
const FRAGMENT: usize = 100;

pub fn expression(text: &str, cpp: bool, depth: usize) -> Option<Tree> {
    if text.starts_with('{') {
        let before = "void f(){return ";
        return parsed(
            &format!("{before}{text}\n;}}"),
            before.len(),
            cpp,
            depth,
            |node| named(node).into_iter().take(1).flat_map(named).collect(),
        );
    }
    let before = "void f(){return (";
    parsed(
        &format!("{before}{text}\n);}}"),
        before.len(),
        cpp,
        depth,
        |node| {
            named(node)
                .into_iter()
                .next()
                .map(|n| {
                    if n.kind() == "return_statement" {
                        vec![n]
                    } else {
                        vec![]
                    }
                })
                .unwrap_or_default()
                .into_iter()
                .flat_map(named)
                .collect()
        },
    )
    .filter(|t| t.children(0).count() == 1)
}

pub fn statements(text: &str, cpp: bool, depth: usize) -> Option<Tree> {
    let before = "void f(){";
    parsed(
        &format!("{before}{text}\n;}}"),
        before.len(),
        cpp,
        depth,
        named,
    )
}

/// The tree of a piece of code put in a function, its offsets those of the piece.
fn parsed(
    source: &str,
    skip: usize,
    cpp: bool,
    depth: usize,
    pick: impl Fn(ts::Node<'_>) -> Vec<ts::Node<'_>>,
) -> Option<Tree> {
    if depth + FRAGMENT > sci_uast::MAX_DEPTH {
        return None;
    }
    let tree = repair::piece(source, cpp)?;
    let function = tree.root_node().named_child(0)?;
    let block = function.child_by_field_name("body")?;
    if tree.root_node().named_child_count() != 1 || block.end_byte() + 1 < source.len() {
        return None;
    }
    let lang = if cpp {
        crate::Cpp.lang()
    } else {
        crate::C.lang()
    };
    let mut cx = Cx {
        b: Builder::new(lang, source),
        source,
        depth: depth + FRAGMENT,
    };
    items(&mut cx, &pick(block), Scope::code());
    let mut out = cx.b.finish();
    for node in &mut out.nodes {
        node.start = node.start.saturating_sub(skip as u32);
        node.end = node.end.saturating_sub(skip as u32);
    }
    Some(out)
}

/// Copy the children of the root of `tree` as `role`, moved to `start`.
pub fn graft(cx: &mut Cx<'_>, tree: &Tree, start: usize, role: Role) {
    let mut ends: Vec<usize> = Vec::new();
    for (i, node) in tree.nodes.iter().enumerate().skip(1) {
        while ends.last().is_some_and(|e| *e <= i) {
            ends.pop();
            cx.close();
        }
        let role = if ends.is_empty() { role } else { node.role };
        let id = cx.b.open(
            node.kind,
            role,
            start + node.start as usize,
            start + node.end as usize,
        );
        cx.op(id, node.op);
        cx.flag(id, node.flags);
        if node.sym != sci_uast::NONE {
            let text = tree.text(node.sym);
            cx.name(id, if text.contains(crate::PASTE) { "" } else { text });
        }
        ends.push(i + node.size as usize);
    }
    for _ in ends {
        cx.close();
    }
}
