//! PHP for the universal tree. HTML around the tags is skipped as text.
use sci_uast::{
    fields, flag, has_token, named, ts, Adapter, Cx, Kind, Lang, NodeId, Op, Role, Tree,
};

pub struct Php;

/// The adapter proper; [`Php`] adds a second try on files the grammar refuses.
struct Reader;

impl Adapter for Reader {
    fn grammar(&self) -> ts::Language {
        tree_sitter_php::LANGUAGE_PHP.into()
    }

    fn lang(&self) -> Lang {
        Lang::Php
    }

    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>) {
        statements(cx, &all(root), root.end_byte());
    }
}

impl Adapter for Php {
    fn grammar(&self) -> ts::Language {
        Reader.grammar()
    }

    fn lang(&self) -> Lang {
        Reader.lang()
    }

    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>) {
        Reader.module(cx, root);
    }

    fn read(&self, source: &str) -> Tree {
        let tree = Reader.read(source);
        if tree.unread.is_empty() {
            return tree;
        }
        let again = Reader.read(&without_foreign_parts(source));
        let bytes = |t: &Tree| (t.coverage().unread_bytes, t.unread.len());
        if bytes(&again) < bytes(&tree) {
            again
        } else {
            tree
        }
    }
}

/// Blank, byte for byte, what PHP does not read but the grammar trips on: the
/// data after `__halt_compiler();` and the `<?` of `<?xml` in the HTML.
fn without_foreign_parts(source: &str) -> String {
    let lower = source.to_ascii_lowercase();
    let mut end = source.len();
    for (at, word) in lower.match_indices("__halt_compiler") {
        let rest = &lower[at + word.len()..];
        let mut call = rest.trim_start().strip_prefix('(').map(str::trim_start);
        call = call.and_then(|r| r.strip_prefix(')')).map(str::trim_start);
        let stop = call.and_then(|r| r.strip_prefix(';').or_else(|| r.strip_prefix("?>")));
        if let Some(data) = stop {
            end = source.len() - data.len();
            break;
        }
    }
    let mut out = source[..end].to_owned();
    let mut at = 0;
    while let Some(open) = lower[at..end].find("<?") {
        at += open;
        if lower[at..end].starts_with("<?xml") {
            out.replace_range(at..at + 2, "  ");
            at += 2;
        } else {
            match lower[at..end].find("?>") {
                Some(close) => at += close,
                None => break,
            }
        }
    }
    out.push_str(&" ".repeat(source.len() - end));
    out
}

/// Named children, without comments, HTML and tags: those may sit anywhere.
fn all<'t>(node: ts::Node<'t>) -> Vec<ts::Node<'t>> {
    let mut out = named(node);
    out.retain(|n| {
        !matches!(
            n.kind(),
            "text" | "text_interpolation" | "php_tag" | "php_end_tag"
        )
    });
    out
}

/// The same without what the grammar could not read, to count children.
fn kids<'t>(node: ts::Node<'t>) -> Vec<ts::Node<'t>> {
    let mut out = all(node);
    out.retain(|n| !n.is_error());
    out
}

/// `namespace N;` holds everything up to the next one, like `namespace N { }`.
fn statements(cx: &mut Cx<'_>, nodes: &[ts::Node<'_>], end: usize) {
    let bare = |n: &ts::Node<'_>| {
        n.kind() == "namespace_definition" && n.child_by_field_name("body").is_none()
    };
    let mut rest = nodes;
    while let Some((first, tail)) = rest.split_first() {
        rest = tail;
        if !bare(first) {
            visit(cx, *first, Role::Child);
            continue;
        }
        let (inside, after) = tail.split_at(tail.iter().position(bare).unwrap_or(tail.len()));
        let end = after.first().map_or(end, |n| n.start_byte());
        namespace(cx, *first, Role::Child, end, |cx| {
            let start = first.end_byte();
            cx.b.open(Kind::Block, Role::Body, start, end.max(start));
            for child in inside {
                visit(cx, *child, Role::Child);
            }
            cx.close();
        });
        rest = after;
    }
}

fn namespace(
    cx: &mut Cx<'_>,
    node: ts::Node<'_>,
    role: Role,
    end: usize,
    body: impl FnOnce(&mut Cx<'_>),
) {
    let start = node.start_byte();
    let id =
        cx.b.open(Kind::Class, role, start, end.max(node.end_byte()));
    cx.op(id, Op::Namespace);
    let name = node.child_by_field_name("name");
    let name = name.map_or_else(String::new, |n| package(cx, n));
    cx.name(id, &name);
    body(cx);
    cx.close();
}

/// `A\B` as `A.B`.
fn package(cx: &Cx<'_>, node: ts::Node<'_>) -> String {
    let path = cx.spelled(node);
    path.trim_matches('\\').replace('\\', ".")
}

/// Any statement as a `Block`.
fn block(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.open(Kind::Block, role, node);
    if matches!(node.kind(), "compound_statement" | "colon_block") {
        statements(cx, &all(node), node.end_byte());
    } else {
        visit(cx, node, Role::Child);
    }
    cx.close();
}

/// The body of a loop: a statement, `: … end`, or nothing before a `;`.
fn body(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    match fields(node, "body").as_slice() {
        [only] => block(cx, *only, Role::Body),
        many => {
            let end = node.end_byte();
            let start = many.first().map_or(end, |n| n.start_byte());
            cx.b.open(Kind::Block, Role::Body, start, end);
            for child in many {
                visit(cx, *child, Role::Child);
            }
            cx.close();
        }
    }
}

fn field(cx: &mut Cx<'_>, node: ts::Node<'_>, name: &str, role: Role) {
    if let Some(child) = node.child_by_field_name(name) {
        visit(cx, child, role);
    }
}

/// A child the contract requires: `Unread` when the source lacks it.
fn need(cx: &mut Cx<'_>, node: ts::Node<'_>, child: Option<ts::Node<'_>>, role: Role) {
    match child {
        Some(child) => visit(cx, child, role),
        None => {
            cx.b.open(Kind::Unread, role, node.end_byte(), node.end_byte());
            cx.close();
        }
    }
}

fn need_field(cx: &mut Cx<'_>, node: ts::Node<'_>, name: &str, role: Role) {
    need(cx, node, node.child_by_field_name(name), role);
}

fn operator(text: &str) -> Op {
    match text.to_ascii_lowercase().as_str() {
        "+" | "+=" => Op::Add,
        "-" | "-=" => Op::Sub,
        "*" | "*=" => Op::Mul,
        "/" | "/=" => Op::Div,
        "%" | "%=" => Op::Mod,
        "**" | "**=" => Op::Pow,
        "." | ".=" => Op::Concat,
        "<<" | "<<=" => Op::Shl,
        ">>" | ">>=" => Op::Shr,
        "&" | "&=" => Op::BitAnd,
        "|" | "|=" => Op::BitOr,
        "^" | "^=" => Op::BitXor,
        "??" | "??=" => Op::Nullish,
        "==" => Op::Eq,
        "!=" | "<>" => Op::Ne,
        "===" => Op::Is,
        "!==" => Op::IsNot,
        "<" => Op::Lt,
        "<=" => Op::Le,
        ">" => Op::Gt,
        ">=" => Op::Ge,
        "<=>" => Op::Cmp,
        "&&" | "and" => Op::And,
        "||" | "or" => Op::Or,
        "xor" => Op::Xor,
        "|>" => Op::Pipe,
        "instanceof" => Op::InstanceOf,
        _ => Op::None,
    }
}

fn visit(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.nested(role, node, |cx| dispatch(cx, node, role));
}

fn dispatch(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let one = |kind: Kind, cx: &mut Cx<'_>, each: Role| {
        let id = cx.open(kind, role, node);
        for child in kids(node) {
            visit(cx, child, each);
        }
        cx.close();
        id
    };
    let unary = |op: Op, cx: &mut Cx<'_>| {
        let id = cx.open(Kind::Unary, role, node);
        cx.op(id, op);
        need(cx, node, kids(node).last().copied(), Role::Value);
        cx.close();
        id
    };
    match node.kind() {
        // Transparent wrappers.
        "expression_statement" => match kids(node).first() {
            Some(inner) if opened_by_echo(cx, node) => call(cx, node, role, "echo", &[*inner]),
            Some(inner) if is_assignment(*inner) => {
                cx.nested(role, *inner, |cx| assignment(cx, *inner, role, false));
            }
            Some(inner) => visit(cx, *inner, role),
            None => {}
        },
        "parenthesized_expression" | "argument" => argument(cx, node, role),
        "empty_statement" => {}
        "compound_statement" | "colon_block" => block(cx, node, role),

        // Declarations.
        "namespace_definition" => namespace(cx, node, role, node.end_byte(), |cx| {
            if let Some(body) = node.child_by_field_name("body") {
                block(cx, body, Role::Body);
            }
        }),
        "namespace_use_declaration" => uses(cx, node, role),
        "function_definition" | "method_declaration" | "anonymous_function" | "arrow_function" => {
            function(cx, node, role)
        }
        "class_declaration" => class(cx, node, role, Op::Struct),
        "anonymous_class" => class(cx, node, role, Op::Struct),
        "interface_declaration" => class(cx, node, role, Op::Interface),
        "trait_declaration" => class(cx, node, role, Op::Trait),
        "enum_declaration" => class(cx, node, role, Op::Enum),
        "property_declaration" => property(cx, node, role),
        "const_declaration" => {
            let member = node
                .parent()
                .is_some_and(|p| p.kind().ends_with("declaration_list"));
            let flags = modifiers(cx, node) | flag::VALUED;
            let flags = flags | if member { flag::STATIC } else { 0 };
            let elements = kids(node)
                .into_iter()
                .filter(|n| n.kind() == "const_element");
            for (i, element) in elements.enumerate() {
                let parts = kids(element);
                let (name, value) = (parts.first().copied(), parts.get(1).copied());
                declare(cx, node, element, role, flags, i == 0, name, value);
            }
        }
        "enum_case" => {
            let name = node.child_by_field_name("name");
            let value = node.child_by_field_name("value");
            let flags = flag::STATIC | flag::VALUED;
            declare(cx, node, node, role, flags, true, name, value);
        }
        "use_declaration" => {
            // The traits themselves are bases of the class.
            for list in kids(node).into_iter().filter(|n| n.kind() == "use_list") {
                for clause in kids(list) {
                    visit(cx, clause, role);
                }
            }
        }
        // `A::x insteadof B`: `x` is the one of `A`, the one of `B` is dropped.
        "use_instead_of_clause" => {
            if let [kept, dropped] = kids(node).as_slice() {
                let name = kids(*kept).last().copied().unwrap_or(*kept);
                cx.open(Kind::Let, role, node);
                visit(cx, name, Role::Target);
                visit(cx, *kept, Role::Value);
                cx.close();
                cx.open(Kind::Delete, role, *dropped);
                let id = cx.open(Kind::Member, Role::Value, *dropped);
                let text = cx.text(name);
                cx.name(id, text);
                visit(cx, *dropped, Role::Object);
                cx.close();
                cx.close();
            }
        }
        // `A::x as private y`: a second name, or a new visibility.
        "use_as_clause" => {
            let id = cx.open(Kind::Let, role, node);
            let flags = modifiers(cx, node);
            cx.flag(id, flags);
            let names: Vec<_> = kids(node)
                .into_iter()
                .filter(|n| n.kind() != "visibility_modifier")
                .collect();
            let first = names.first().copied();
            let same = first.map(|n| kids(n).last().copied().unwrap_or(n));
            need(cx, node, names.get(1).copied().or(same), Role::Target);
            need(cx, node, first, Role::Value);
            cx.close();
        }
        "global_declaration" => {
            one(Kind::ScopeDecl, cx, Role::Child);
        }
        "function_static_declaration" => {
            for child in kids(node) {
                visit(cx, child, role);
            }
        }
        "static_variable_declaration" => {
            let id = cx.open(Kind::Let, role, node);
            cx.flag(id, flag::STATIC);
            need_field(cx, node, "name", Role::Target);
            field(cx, node, "value", Role::Value);
            cx.close();
        }
        "declare_statement" => {
            let parts = kids(node);
            let Some((directive, inner)) = parts.split_first() else {
                return;
            };
            if inner.iter().all(|n| n.kind() == "empty_statement") {
                return visit(cx, *directive, role);
            }
            cx.open(Kind::With, role, node);
            cx.open(Kind::Item, Role::Item, *directive);
            visit(cx, *directive, Role::Value);
            cx.close();
            match inner {
                [only] if !has_token(node, ":") => block(cx, *only, Role::Body),
                _ => {
                    let (start, end) = (inner[0].start_byte(), node.end_byte());
                    cx.b.open(Kind::Block, Role::Body, start, end);
                    statements(cx, inner, end);
                    cx.close();
                }
            }
            cx.close();
        }
        "declare_directive" => {
            cx.open(Kind::Call, role, node);
            cx.leaf(Kind::Name, Role::Callee, node, "declare");
            let id = cx.open(Kind::NamedArg, Role::Arg, node);
            let name = cx.text(node).split('=').next().unwrap_or("").trim();
            cx.name(id, name);
            need(cx, node, kids(node).first().copied(), Role::Value);
            cx.close();
            cx.close();
        }

        // Assignments.
        "assignment_expression"
        | "reference_assignment_expression"
        | "augmented_assignment_expression"
        | "update_expression" => {
            assignment(cx, node, role, !matches!(role, Role::Init | Role::Step))
        }

        // Control.
        "if_statement" => {
            cx.open(Kind::If, role, node);
            branches(cx, node, &fields(node, "alternative"));
            cx.close();
        }
        "conditional_expression" => {
            if node.child_by_field_name("body").is_none() {
                // `a ?: b` is the `a or b` of other languages.
                let id = cx.open(Kind::Binary, role, node);
                cx.op(id, Op::Or);
                cx.flag(id, flag::VALUED);
                need_field(cx, node, "condition", Role::Left);
                need_field(cx, node, "alternative", Role::Right);
            } else {
                let id = cx.open(Kind::If, role, node);
                cx.flag(id, flag::VALUED);
                need_field(cx, node, "condition", Role::Cond);
                need_field(cx, node, "body", Role::Then);
                field(cx, node, "alternative", Role::Else);
            }
            cx.close();
        }
        "while_statement" | "do_statement" => {
            let id = cx.open(Kind::Loop, role, node);
            let while_ = node.kind() == "while_statement";
            cx.op(id, if while_ { Op::While } else { Op::DoWhile });
            field(cx, node, "condition", Role::Cond);
            body(cx, node);
            cx.close();
        }
        "for_statement" => {
            let id = cx.open(Kind::Loop, role, node);
            cx.op(id, Op::ForC);
            for init in fields(node, "initialize") {
                sequence(init)
                    .into_iter()
                    .for_each(|n| visit(cx, n, Role::Init));
            }
            field(cx, node, "condition", Role::Cond);
            for step in fields(node, "update") {
                sequence(step)
                    .into_iter()
                    .for_each(|n| visit(cx, n, Role::Step));
            }
            body(cx, node);
            cx.close();
        }
        "foreach_statement" => {
            let id = cx.open(Kind::Loop, role, node);
            cx.op(id, Op::ForEach);
            let parts = kids(node);
            match parts.get(1) {
                Some(pair) if pair.kind() == "pair" => {
                    for target in kids(*pair) {
                        visit(cx, target, Role::Target);
                    }
                }
                Some(target) => visit(cx, *target, Role::Target),
                None => {}
            }
            if let Some(iter) = parts.first() {
                visit(cx, *iter, Role::Iter);
            }
            body(cx, node);
            cx.close();
        }
        "switch_statement" => switch(cx, node, role),
        "match_expression" => {
            let id = cx.open(Kind::Switch, role, node);
            cx.flag(id, flag::VALUED);
            field(cx, node, "condition", Role::Subject);
            for arm in fields(node, "body").into_iter().flat_map(kids) {
                let id = cx.open(Kind::Case, Role::Case, arm);
                match arm.child_by_field_name("conditional_expressions") {
                    Some(list) => {
                        for pattern in kids(list) {
                            visit(cx, pattern, Role::Pattern);
                        }
                    }
                    None => cx.flag(id, flag::DEFAULT),
                }
                need_field(cx, arm, "return_expression", Role::Body);
                cx.close();
            }
            cx.close();
        }
        "break_statement" => {
            one(Kind::Break, cx, Role::Value);
        }
        "continue_statement" => {
            one(Kind::Continue, cx, Role::Value);
        }
        "return_statement" => {
            one(Kind::Return, cx, Role::Value);
        }
        "throw_expression" => {
            one(Kind::Throw, cx, Role::Value);
        }
        "yield_expression" => {
            let from = has_token(node, "yield from");
            one(
                if from { Kind::YieldFrom } else { Kind::Yield },
                cx,
                Role::Value,
            );
        }
        "goto_statement" | "named_label_statement" => {
            let goto = node.kind() == "goto_statement";
            let name = kids(node).first().map_or("", |n| cx.text(*n));
            let kind = if goto { Kind::Goto } else { Kind::Label };
            cx.leaf(kind, role, node, name);
        }
        "try_statement" => {
            cx.open(Kind::Try, role, node);
            body(cx, node);
            for clause in kids(node) {
                match clause.kind() {
                    "catch_clause" => {
                        cx.open(Kind::Catch, Role::Catch, clause);
                        for list in fields(clause, "type") {
                            kids(list)
                                .into_iter()
                                .for_each(|n| visit(cx, n, Role::Type));
                        }
                        field(cx, clause, "name", Role::Target);
                        body(cx, clause);
                        cx.close();
                    }
                    "finally_clause" => {
                        if let Some(body) = clause.child_by_field_name("body") {
                            block(cx, body, Role::Finally);
                        }
                    }
                    _ => {}
                }
            }
            cx.close();
        }
        "unset_statement" => {
            one(Kind::Delete, cx, Role::Value);
        }

        // Constructs that read like calls.
        "echo_statement" => {
            let args: Vec<_> = kids(node).into_iter().flat_map(sequence).collect();
            call(cx, node, role, "echo", &args);
        }
        "print_intrinsic" => call(cx, node, role, "print", &kids(node)),
        "exit_statement" => call(cx, node, role, "exit", &kids(node)),
        "clone_expression" => match node.child_by_field_name("arguments") {
            Some(list) => call(cx, node, role, "clone", &kids(list)),
            None => call(cx, node, role, "clone", &kids(node)),
        },
        "shell_command_expression" => {
            // `` `ls` `` is documented as `shell_exec("ls")`.
            cx.open(Kind::Call, role, node);
            cx.leaf(Kind::Name, Role::Callee, node, "shell_exec");
            string(cx, node, Role::Arg);
            cx.close();
        }
        "include_expression"
        | "include_once_expression"
        | "require_expression"
        | "require_once_expression" => {
            let id = cx.open(Kind::Import, role, node);
            if let Some(target) = kids(node).first() {
                let path = path(cx, *target, 0);
                cx.name(id, path.as_deref().unwrap_or(""));
                if path.is_none() || !matches!(target.kind(), "string" | "encapsed_string") {
                    visit(cx, *target, Role::Child);
                }
            } else {
                cx.name(id, "");
            }
            cx.close();
        }

        // Names and access.
        "variable_name" => {
            let text = cx.text(node).trim_start_matches('$').trim_start();
            if text == "this" {
                cx.open(Kind::This, role, node);
                cx.close();
            } else {
                cx.leaf(Kind::Name, role, node, text);
            }
        }
        // `$$name` reads the variable `$name` points at.
        "dynamic_variable_name" => {
            unary(Op::Deref, cx);
        }
        "name" => {
            let text = cx.text(node);
            if let [inner] = kids(node).as_slice() {
                visit(cx, *inner, role);
            } else if ["self", "static", "parent"].iter().any(|w| text.eq_ignore_ascii_case(w)) {
                scope_word(cx, node, role);
            } else if role != Role::Callee && is_exit(text) {
                call(cx, node, role, text, &[]);
            } else {
                cx.leaf(Kind::Name, role, node, text);
            }
        }
        "qualified_name" | "relative_name" | "namespace_name" => qualified(cx, node, role),
        "relative_scope" => scope_word(cx, node, role),
        "member_access_expression"
        | "nullsafe_member_access_expression"
        | "scoped_property_access_expression"
        | "class_constant_access_expression" => member(cx, node, role, node.end_byte()),
        "subscript_expression" => {
            cx.open(Kind::Index, role, node);
            let parts = kids(node);
            need(cx, node, parts.first().copied(), Role::Object);
            for index in parts.iter().skip(1) {
                visit(cx, *index, Role::Index);
            }
            cx.close();
        }

        // Calls.
        "function_call_expression"
        | "member_call_expression"
        | "nullsafe_member_call_expression"
        | "scoped_call_expression" => {
            if named_list(cx, node) {
                // `list($a)` nested in a `[…]` pattern.
                cx.open(Kind::List, role, node);
                let list = node.child_by_field_name("arguments");
                for item in list.into_iter().flat_map(kids) {
                    visit(cx, item, Role::Child);
                }
                return cx.close();
            }
            let list = node.child_by_field_name("arguments");
            // `f(...)` is `f` as a value.
            let value = list.is_some_and(
                |l| matches!(kids(l).as_slice(), [only] if only.kind() == "variadic_placeholder"),
            );
            let role = if value {
                role
            } else {
                cx.open(Kind::Call, role, node);
                Role::Callee
            };
            if node.kind() == "function_call_expression" {
                need_field(cx, node, "function", role);
            } else {
                let end = list.map_or(node.end_byte(), |l| l.start_byte());
                member(cx, node, role, end);
            }
            if !value {
                arguments(cx, list);
                cx.close();
            }
        }
        "object_creation_expression" => {
            let id = cx.open(Kind::Call, role, node);
            cx.flag(id, flag::NEW);
            let parts = kids(node);
            need(cx, node, parts.first().copied(), Role::Callee);
            let holder = match parts.first() {
                Some(class) if class.kind() == "anonymous_class" => kids(*class),
                _ => parts,
            };
            arguments(cx, holder.into_iter().find(|n| n.kind() == "arguments"));
            cx.close();
        }
        "variadic_unpacking" => {
            one(Kind::Spread, cx, Role::Value);
        }
        "variadic_placeholder" | "argument_placeholder" => {
            cx.literal(role, node, Op::Symbol);
        }

        // Operators.
        "binary_expression" => {
            let id = cx.open(Kind::Binary, role, node);
            if let Some(op) = node.child_by_field_name("operator") {
                let op = operator(cx.text(op));
                cx.op(id, op);
            }
            need_field(cx, node, "left", Role::Left);
            need_field(cx, node, "right", Role::Right);
            cx.close();
        }
        "sequence_expression" => {
            let id = cx.open(Kind::Binary, role, node);
            cx.op(id, Op::Comma);
            let parts = kids(node);
            need(cx, node, parts.first().copied(), Role::Left);
            need(cx, node, parts.get(1).copied(), Role::Right);
            cx.close();
        }
        "unary_op_expression" => {
            let op = match cx.text(node).as_bytes().first() {
                Some(b'-') => Op::Neg,
                Some(b'~') => Op::BitNot,
                Some(b'!') => Op::Not,
                _ => Op::Pos,
            };
            unary(op, cx);
        }
        // No shared word silences errors: the operator is kept as written.
        "error_suppression_expression" => {
            let id = unary(Op::None, cx);
            cx.name(id, "@");
        }
        "by_ref" => {
            unary(Op::Ref, cx);
        }
        "cast_expression" => {
            cx.open(Kind::Cast, role, node);
            need_field(cx, node, "type", Role::Type);
            need_field(cx, node, "value", Role::Value);
            cx.close();
        }

        // Containers.
        "array_creation_expression" => {
            let elements = kids(node);
            let keyed = elements.iter().any(|n| has_token(*n, "=>"));
            cx.open(if keyed { Kind::Map } else { Kind::List }, role, node);
            for item in elements {
                element(cx, item, Role::Child, keyed);
            }
            cx.close();
        }
        "array_element_initializer" => element(cx, node, role, has_token(node, "=>")),
        "list_literal" => destructured(cx, node, role),

        // Literals.
        "integer" => {
            cx.literal(role, node, Op::Int);
        }
        "float" => {
            cx.literal(role, node, Op::Float);
        }
        "boolean" => {
            cx.literal(role, node, Op::Bool);
        }
        "null" => {
            cx.literal(role, node, Op::Null);
        }
        "string" | "encapsed_string" | "heredoc" | "nowdoc" => string(cx, node, role),

        // Types.
        "optional_type"
        | "named_type"
        | "primitive_type"
        | "union_type"
        | "intersection_type"
        | "disjunctive_normal_form_type"
        | "bottom_type"
        | "cast_type" => {
            let text = cx.spelled(node);
            cx.leaf(Kind::Type, role, node, &text);
        }

        // Pieces met alone in a declaration the grammar gave up on.
        "formal_parameters"
        | "simple_parameter"
        | "variadic_parameter"
        | "property_promotion_parameter"
        | "attribute_list"
        | "attribute_group" => {
            for child in all(node) {
                visit(cx, child, role);
            }
        }
        "attribute" => decorator(cx, node, role),
        "reference_modifier" => {}

        _ => {
            // Debris of a statement the grammar gave up on: keep what it holds.
            if role == Role::Child && node.parent().is_some_and(|p| p.is_error()) {
                for child in all(node) {
                    visit(cx, child, role);
                }
                return;
            }
            cx.opaque(role, node, |cx| {
                for child in all(node) {
                    visit(cx, child, Role::Child);
                }
            })
        }
    }
}

/// `self`, `static`, `parent`: also after `new` and `instanceof`.
fn scope_word(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let parent = cx.text(node).eq_ignore_ascii_case("parent");
    let id = cx.open(if parent { Kind::Super } else { Kind::This }, role, node);
    cx.flag(id, flag::STATIC);
    cx.close();
}

/// `<?= x ?>`: the tag itself is an `echo`.
fn opened_by_echo(cx: &Cx<'_>, node: ts::Node<'_>) -> bool {
    let before = cx.source.get(..node.start_byte()).unwrap_or("");
    before.trim_end().ends_with("<?=")
}

fn named_list(cx: &Cx<'_>, node: ts::Node<'_>) -> bool {
    let callee = node.child_by_field_name("function");
    callee.is_some_and(|n| cx.text(n).eq_ignore_ascii_case("list"))
}

fn is_exit(name: &str) -> bool {
    name.eq_ignore_ascii_case("exit") || name.eq_ignore_ascii_case("die")
}

fn is_assignment(node: ts::Node<'_>) -> bool {
    node.kind().ends_with("assignment_expression") || node.kind() == "update_expression"
}

/// `a, b, c`, nested to the right by the grammar.
fn sequence(node: ts::Node<'_>) -> Vec<ts::Node<'_>> {
    let (mut out, mut next) = (Vec::new(), Some(node));
    while let Some(node) = next.take() {
        if node.kind() == "sequence_expression" {
            let parts = kids(node);
            out.extend(parts.first());
            next = parts.get(1).copied();
        } else {
            out.push(node);
        }
    }
    out
}

fn call(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, name: &str, args: &[ts::Node<'_>]) {
    cx.open(Kind::Call, role, node);
    cx.leaf(Kind::Name, Role::Callee, node, name);
    for arg in args {
        visit(cx, *arg, Role::Arg);
    }
    cx.close();
}

fn arguments(cx: &mut Cx<'_>, list: Option<ts::Node<'_>>) {
    for arg in list.into_iter().flat_map(kids) {
        visit(cx, arg, Role::Arg);
    }
}

fn argument(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let name = node.child_by_field_name("name");
    if let Some(name) = name {
        let id = cx.open(Kind::NamedArg, role, node);
        let text = cx.text(name);
        cx.name(id, text);
    }
    let role = if name.is_some() { Role::Value } else { role };
    let by_ref = node.child_by_field_name("reference_modifier").is_some();
    if by_ref {
        let id = cx.open(Kind::Unary, role, node);
        cx.op(id, Op::Ref);
    }
    let value = kids(node).last().copied();
    let value = value.filter(|v| Some(*v) != name && v.kind() != "reference_modifier");
    need(cx, node, value, if by_ref { Role::Value } else { role });
    if by_ref {
        cx.close();
    }
    if name.is_some() {
        cx.close();
    }
}

/// `o->m`, `T::m`, `T::$p`; a computed name (`o->$m`, `o->{e}`) is an index.
fn member(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, end: usize) {
    let parts = kids(node);
    let object = node.child_by_field_name("object");
    let object = object.or_else(|| node.child_by_field_name("scope"));
    let object = object.or(parts.first().copied());
    let name = node.child_by_field_name("name");
    let name = name.or(parts.get(1).copied());
    let property = node.kind() == "scoped_property_access_expression";
    let plain = name.filter(|n| {
        let kind = if property { "variable_name" } else { "name" };
        n.kind() == kind && !has_token(node, "{")
    });
    let kind = if plain.is_some() {
        Kind::Member
    } else {
        Kind::Index
    };
    let id = cx.b.open(kind, role, node.start_byte(), end);
    if has_token(node, "?->") {
        cx.flag(id, flag::OPTIONAL);
    }
    if let Some(name) = plain {
        let text = cx.text(name).trim_start_matches('$');
        cx.name(id, text);
    }
    need(cx, node, object, Role::Object);
    if plain.is_none() {
        need(cx, node, name, Role::Index);
    }
    cx.close();
}

/// `A\B\c` is the member `c` of `A\B`; a leading `\` only shows in the span.
fn qualified(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let (start, text) = (node.start_byte(), cx.text(node));
    let mut parts = Vec::new();
    let mut at = start;
    for part in text.split('\\') {
        if !part.trim().is_empty() {
            parts.push((part.trim(), at + part.len()));
        }
        at += part.len() + 1;
    }
    let Some(((first, end), rest)) = parts.split_first() else {
        cx.leaf(Kind::Name, role, node, text);
        return;
    };
    let mut role = role;
    for (name, end) in rest.iter().rev() {
        let id = cx.b.open(Kind::Member, role, start, *end);
        cx.name(id, name);
        role = Role::Object;
    }
    cx.b.leaf(Kind::Name, role, start, *end, first);
    for _ in rest {
        cx.close();
    }
}

/// `use A\B, C\{D, E as F};`
fn uses(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let group = node.child_by_field_name("body");
    let prefix = kids(node)
        .into_iter()
        .find(|n| n.kind() == "namespace_name")
        .map_or_else(String::new, |n| package(cx, n));
    let clauses: Vec<_> = kids(group.unwrap_or(node))
        .into_iter()
        .filter(|n| n.kind() == "namespace_use_clause")
        .filter_map(|clause| {
            let path = package(cx, *kids(clause).first()?);
            let (module, name) = path.rsplit_once('.').unwrap_or(("", &path));
            Some((clause, module.to_owned(), name.to_owned()))
        })
        .collect();
    let imported = |cx: &mut Cx<'_>, clause: ts::Node<'_>, name: &str| {
        let id = cx.open(Kind::ImportName, Role::Child, clause);
        cx.name(id, name);
        field(cx, clause, "alias", Role::Target);
        cx.close();
    };
    if group.is_none() {
        for (clause, module, name) in clauses {
            let id = cx.open(Kind::Import, role, clause);
            if !module.is_empty() {
                cx.name(id, &module);
                imported(cx, clause, &name);
            } else {
                // A global name is its own module.
                cx.name(id, &name);
                if clause.child_by_field_name("alias").is_some() {
                    imported(cx, clause, "");
                }
            }
            cx.close();
        }
        return;
    }
    // One import per module: `A\{B, C\D}` is `A\B` and `A\C\D`.
    let mut modules: Vec<&str> = Vec::new();
    for (_, module, _) in &clauses {
        if !modules.contains(&module.as_str()) {
            modules.push(module);
        }
    }
    for module in modules {
        let id = cx.open(Kind::Import, role, node);
        let path = [prefix.as_str(), module].join(".");
        cx.name(id, path.trim_matches('.'));
        for (clause, _, name) in clauses.iter().filter(|c| c.1 == module) {
            imported(cx, *clause, name);
        }
        cx.close();
    }
}

/// The file an `include` names, when the source alone tells it.
fn path(cx: &Cx<'_>, node: ts::Node<'_>, depth: usize) -> Option<String> {
    if depth > 16 {
        return None;
    }
    let go = |n: ts::Node<'_>| path(cx, n, depth + 1);
    match node.kind() {
        "string" => Some(cx.text(node).trim_matches('\'').to_owned()),
        "encapsed_string" if holes(node).is_empty() => {
            Some(cx.text(node).trim_matches('"').to_owned())
        }
        "parenthesized_expression" => go(*kids(node).first()?),
        "binary_expression" if has_token(node, ".") => {
            let left = go(node.child_by_field_name("left")?)?;
            Some(left + &go(node.child_by_field_name("right")?)?)
        }
        "name" | "function_call_expression" => match cx.spelled(node).as_str() {
            "__DIR__" | "dirname(__FILE__)" => Some(".".into()),
            "dirname(__DIR__)" | "dirname(dirname(__FILE__))" => Some("..".into()),
            _ => None,
        },
        _ => None,
    }
}

/// Flags of the modifiers of a declaration.
fn modifiers(cx: &Cx<'_>, node: ts::Node<'_>) -> u16 {
    let mut flags = 0;
    for child in kids(node) {
        flags |= match child.kind() {
            // Not `private(set)`, which everybody may read.
            "visibility_modifier" if cx.text(child).eq_ignore_ascii_case("private") => {
                flag::PRIVATE
            }
            "static_modifier" => flag::STATIC,
            _ => 0,
        };
    }
    flags
}

fn decorators(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let groups = fields(node, "attributes").into_iter().flat_map(kids);
    for attribute in groups.flat_map(kids) {
        decorator(cx, attribute, Role::Decorator);
    }
}

fn decorator(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Decorator, role, node);
    let name = kids(node).first().copied();
    let text = name.map_or_else(String::new, |n| package(cx, n));
    cx.name(id, &text);
    need(cx, node, name, Role::Callee);
    arguments(cx, node.child_by_field_name("parameters"));
    cx.close();
}

/// One `Let` per name declared; `first` carries what is written once.
#[allow(clippy::too_many_arguments)]
fn declare(
    cx: &mut Cx<'_>,
    node: ts::Node<'_>,
    element: ts::Node<'_>,
    role: Role,
    flags: u16,
    first: bool,
    name: Option<ts::Node<'_>>,
    value: Option<ts::Node<'_>>,
) {
    let start = if first { node } else { element }.start_byte();
    let id = cx.b.open(Kind::Let, role, start, element.end_byte());
    cx.flag(id, flags);
    if first {
        decorators(cx, node);
    }
    need(cx, element, name, Role::Target);
    field(cx, node, "type", Role::Type);
    if let Some(value) = value {
        visit(cx, value, Role::Value);
    }
    cx.close();
}

fn property(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let readonly = kids(node).iter().any(|n| n.kind() == "readonly_modifier");
    let flags = modifiers(cx, node) | if readonly { flag::VALUED } else { 0 };
    let mut last = None;
    let elements = kids(node)
        .into_iter()
        .filter(|n| n.kind() == "property_element");
    for (i, element) in elements.enumerate() {
        let name = element.child_by_field_name("name");
        let value = element.child_by_field_name("default_value");
        declare(cx, node, element, role, flags, i == 0, name, value);
        last = name;
    }
    hooks(cx, node, last, role);
}

/// `{ get => …; set { … } }`: accessors named after their property.
fn hooks(cx: &mut Cx<'_>, node: ts::Node<'_>, name: Option<ts::Node<'_>>, role: Role) {
    let name = name.map_or("", |n| cx.text(n).trim_start_matches(['&', ' ', '$']));
    let lists = kids(node)
        .into_iter()
        .filter(|n| n.kind() == "property_hook_list");
    for hook in lists.flat_map(kids) {
        let id = cx.open(Kind::Function, role, hook);
        cx.name(id, name);
        cx.flag(id, flag::METHOD | flag::ACCESSOR);
        decorators(cx, hook);
        match hook.child_by_field_name("parameters") {
            Some(list) => parameters(cx, list),
            None => {
                let kind = kids(hook).into_iter().find(|n| n.kind() == "name");
                if let Some(set) = kind.filter(|n| cx.text(*n).eq_ignore_ascii_case("set")) {
                    // The parameter the language provides.
                    cx.leaf(Kind::Param, Role::Param, set, "value");
                }
            }
        }
        function_body(cx, hook, id);
        cx.close();
    }
}

fn function_body(cx: &mut Cx<'_>, node: ts::Node<'_>, id: NodeId) {
    let Some(body) = node.child_by_field_name("body") else {
        return cx.flag(id, flag::DECLARATION);
    };
    let captured = kids(node)
        .into_iter()
        .find(|n| n.kind() == "anonymous_function_use_clause");
    cx.open(Kind::Block, Role::Body, body);
    if let Some(clause) = captured {
        let scope = cx.open(Kind::ScopeDecl, Role::Child, clause);
        cx.op(scope, Op::Using);
        for name in kids(clause) {
            visit(cx, name, Role::Child);
        }
        cx.close();
    }
    if body.kind() == "compound_statement" {
        statements(cx, &all(body), body.end_byte());
    } else {
        cx.open(Kind::Return, Role::Child, body);
        visit(cx, body, Role::Value);
        cx.close();
    }
    cx.close();
}

fn function(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Function, role, node);
    let mut flags = modifiers(cx, node);
    match node.child_by_field_name("name") {
        Some(name) => {
            let text = cx.text(name);
            cx.name(id, text);
            if text.eq_ignore_ascii_case("__construct") {
                flags |= flag::CONSTRUCTOR;
            }
        }
        None => flags |= flag::LAMBDA,
    }
    if node.kind() == "method_declaration" {
        flags |= flag::METHOD;
    }
    cx.flag(id, flags);
    decorators(cx, node);
    let list = node.child_by_field_name("parameters");
    if let Some(list) = list {
        parameters(cx, list);
    }
    field(cx, node, "return_type", Role::Type);
    function_body(cx, node, id);
    cx.close();
    // Hooks of promoted properties belong to the class, next to it.
    for param in list.into_iter().flat_map(kids) {
        hooks(cx, param, param.child_by_field_name("name"), role);
    }
}

fn parameters(cx: &mut Cx<'_>, list: ts::Node<'_>) {
    for node in kids(list) {
        let id = cx.open(Kind::Param, Role::Param, node);
        let flags = modifiers(cx, node);
        cx.flag(id, flags);
        if node.kind() == "variadic_parameter" {
            cx.flag(id, flag::VARIADIC);
        }
        if node.kind() == "property_promotion_parameter" {
            cx.flag(id, flag::HELD);
        }
        if let Some(name) = node.child_by_field_name("name") {
            let text = cx.text(name).trim_start_matches(['&', ' ', '$']);
            cx.name(id, text);
            let modifier = node.child_by_field_name("reference_modifier");
            if modifier.is_some() || name.kind() == "by_ref" {
                cx.op(id, Op::Ref);
            }
        }
        decorators(cx, node);
        field(cx, node, "type", Role::Type);
        field(cx, node, "default_value", Role::Default);
        cx.close();
    }
}

fn class(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, op: Op) {
    let id = cx.open(Kind::Class, role, node);
    cx.op(id, op);
    let name = node.child_by_field_name("name").map_or("", |n| cx.text(n));
    cx.name(id, name);
    decorators(cx, node);
    let body = node.child_by_field_name("body");
    let traits = body
        .into_iter()
        .flat_map(kids)
        .filter(|n| n.kind() == "use_declaration");
    // Traits first: their methods stand before those of the parent.
    for clause in traits.chain(kids(node)) {
        match clause.kind() {
            "base_clause" | "class_interface_clause" | "use_declaration" => {
                for base in kids(clause).into_iter().filter(|n| n.kind() != "use_list") {
                    visit(cx, base, Role::Base);
                }
            }
            "primitive_type" => visit(cx, clause, Role::Type),
            _ => {}
        }
    }
    if let Some(body) = body {
        cx.open(Kind::Block, Role::Body, body);
        for member in all(body) {
            visit(cx, member, Role::Child);
        }
        cx.close();
    }
    cx.close();
}

fn assignment(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, valued: bool) {
    let id = cx.open(Kind::Assign, role, node);
    if valued {
        cx.flag(id, flag::VALUED);
    }
    let op = node.child_by_field_name("operator");
    if node.kind() == "update_expression" {
        let op = op.unwrap_or(node);
        let sign = if cx.text(op) == "--" {
            Op::Sub
        } else {
            Op::Add
        };
        cx.op(id, sign);
        need_field(cx, node, "argument", Role::Target);
        let one = cx.leaf(Kind::Literal, Role::Value, op, "1");
        cx.op(one, Op::Int);
        return cx.close();
    }
    if let Some(op) = op {
        let op = operator(cx.text(op));
        cx.op(id, op);
    }
    match node.child_by_field_name("left") {
        // `[$a, $b] = f()`: one target each, like `a, b = f()`.
        Some(list)
            if list.kind() == "list_literal" && slots(list).len() > 1 && !has_token(list, "=>") =>
        {
            for slot in slots(list) {
                unpacked(cx, list, slot, Role::Target);
            }
        }
        target => need(cx, node, target, Role::Target),
    }
    let right = node.child_by_field_name("right");
    if node.kind() == "reference_assignment_expression" {
        let id = cx.open(Kind::Unary, Role::Value, right.unwrap_or(node));
        cx.op(id, Op::Ref);
        need(cx, node, right, Role::Value);
        cx.close();
    } else {
        need(cx, node, right, Role::Value);
    }
    cx.close();
}

/// What stands between the commas of `[, $a, 'k' => $b]`: `[]`, `[$a]`, `['k', $b]`.
fn slots<'t>(node: ts::Node<'t>) -> Vec<Vec<ts::Node<'t>>> {
    let mut out = vec![Vec::new()];
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "," {
            out.push(Vec::new());
        } else if child.is_named() && !child.is_extra() && !child.is_error() {
            out.last_mut().expect("never empty").push(child);
        }
    }
    if out.last().is_some_and(Vec::is_empty) {
        out.pop();
    }
    out
}

fn unpacked(cx: &mut Cx<'_>, list: ts::Node<'_>, slot: Vec<ts::Node<'_>>, role: Role) {
    match slot.as_slice() {
        [] => {
            cx.leaf(Kind::Name, role, list, "_");
        }
        [only] => visit(cx, *only, role),
        [key, .., value] => {
            let (start, end) = (key.start_byte(), value.end_byte());
            cx.b.open(Kind::Entry, role, start, end);
            visit(cx, *key, Role::Key);
            visit(cx, *value, Role::Value);
            cx.close();
        }
    }
}

fn destructured(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let keyed = has_token(node, "=>");
    cx.open(if keyed { Kind::Map } else { Kind::List }, role, node);
    for slot in slots(node) {
        unpacked(cx, node, slot, Role::Child);
    }
    cx.close();
}

/// One element of an array; in a `Map` a value without a key is still an entry.
fn element(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, keyed: bool) {
    let parts = kids(node);
    match parts.as_slice() {
        [only] if !keyed || only.kind() == "variadic_unpacking" => visit(cx, *only, role),
        _ if keyed => {
            cx.open(Kind::Entry, role, node);
            if parts.len() > 1 {
                visit(cx, parts[0], Role::Key);
            }
            need(cx, node, parts.last().copied(), Role::Value);
            cx.close();
        }
        many => many.iter().for_each(|n| visit(cx, *n, role)),
    }
}

/// `elseif` and `else if` nest: `else: if …`.
fn branches(cx: &mut Cx<'_>, node: ts::Node<'_>, rest: &[ts::Node<'_>]) {
    need_field(cx, node, "condition", Role::Cond);
    match node.child_by_field_name("body") {
        Some(body) => block(cx, body, Role::Then),
        None => need(cx, node, None, Role::Then),
    }
    let Some((first, rest)) = rest.split_first() else {
        return;
    };
    if first.kind() == "else_if_clause" {
        let end = rest.last().unwrap_or(first).end_byte();
        cx.nested(Role::Else, *first, |cx| {
            cx.b.open(Kind::If, Role::Else, first.start_byte(), end);
            branches(cx, *first, rest);
            cx.close();
        });
    } else if let Some(body) = first.child_by_field_name("body") {
        if body.kind() == "if_statement" {
            visit(cx, body, Role::Else);
        } else {
            block(cx, body, Role::Else);
        }
    }
}

fn switch(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.open(Kind::Switch, role, node);
    field(cx, node, "condition", Role::Subject);
    let arms = fields(node, "body").into_iter().flat_map(kids);
    // `case 1: case 2: f();` is one case with two patterns.
    let mut labels: Vec<ts::Node<'_>> = Vec::new();
    let mut arms = arms.peekable();
    while let Some(arm) = arms.next() {
        labels.push(arm);
        let value = arm.child_by_field_name("value");
        let mut inside = all(arm);
        inside.retain(|n| Some(*n) != value);
        if inside.is_empty() && arms.peek().is_some() {
            continue;
        }
        let (start, end) = (labels[0].start_byte(), arm.end_byte());
        let id = cx.b.open(Kind::Case, Role::Case, start, end);
        for label in labels.drain(..) {
            match label.child_by_field_name("value") {
                Some(value) => visit(cx, value, Role::Pattern),
                None => cx.flag(id, flag::DEFAULT),
            }
        }
        let start = inside.first().map_or(end, |n| n.start_byte());
        cx.b.open(Kind::Block, Role::Body, start, end);
        statements(cx, &inside, end);
        cx.close();
        cx.close();
    }
    cx.close();
}

/// The expressions inside a string.
fn holes<'t>(node: ts::Node<'t>) -> Vec<ts::Node<'t>> {
    let mut out = Vec::new();
    for child in all(node) {
        match child.kind() {
            "heredoc_body" => out.extend(holes(child)),
            "string_content" | "escape_sequence" | "heredoc_start" | "heredoc_end"
            | "nowdoc_body" => {}
            _ => out.push(child),
        }
    }
    out
}

fn string(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let holes = holes(node);
    if holes.is_empty() {
        cx.literal(role, node, Op::Str);
        return;
    }
    let id = cx.open(Kind::Template, role, node);
    let text = cx.text(node);
    cx.name(id, text);
    for hole in holes {
        let before = hole.start_byte().wrapping_sub(1);
        // `{$a[KEY]}` is plain PHP, `$a[key]` and `${a}` have rules of their own.
        if cx.source.as_bytes().get(before) == Some(&b'{') {
            visit(cx, hole, Role::Part);
        } else {
            simple_hole(cx, hole);
        }
    }
    cx.close();
}

fn simple_hole(cx: &mut Cx<'_>, hole: ts::Node<'_>) {
    let inner = kids(hole);
    match (hole.kind(), inner.as_slice()) {
        // `${name}`, `${name[0]}`
        ("dynamic_variable_name", [only])
            if matches!(only.kind(), "name" | "subscript_expression") =>
        {
            visit(cx, *only, Role::Part)
        }
        ("subscript_expression", [object, index]) if index.kind() == "name" => {
            cx.open(Kind::Index, Role::Part, hole);
            visit(cx, *object, Role::Object);
            cx.literal(Role::Index, *index, Op::Str);
            cx.close();
        }
        _ => visit(cx, hole, Role::Part),
    }
}
