//! Python for the universal tree. The reference adapter: read it first when
//! writing another one.
use sci_uast::{fields, flag, has_token, named, ts, Adapter, Cx, Kind, Lang, Op, Role, Tree};

pub struct Python;

impl Adapter for Python {
    fn grammar(&self) -> ts::Language {
        tree_sitter_python::LANGUAGE.into()
    }

    fn lang(&self) -> Lang {
        Lang::Python
    }

    fn read(&self, source: &str) -> Tree {
        self.read_as(source, &without_comments(source))
    }

    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>) {
        statements(cx, root);
    }
}

/// The code without its comments, byte for byte as long: the grammar's scanner
/// goes over a tail of comments again for every token after them, which is
/// square in their number. A `#` in a text stays.
fn without_comments(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = bytes.to_vec();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'#' => {
                let start = at;
                while at < bytes.len() && bytes[at] != b'\n' {
                    at += 1;
                }
                out[start..at].fill(b' ');
            }
            b'"' | b'\'' => {
                let quote = bytes[at];
                let triple = bytes.get(at + 1) == Some(&quote) && bytes.get(at + 2) == Some(&quote);
                at += if triple { 3 } else { 1 };
                while at < bytes.len() {
                    if bytes[at] == b'\\' {
                        at += 2;
                    } else if triple && bytes[at] == quote && bytes.get(at + 1) == Some(&quote) && bytes.get(at + 2) == Some(&quote) {
                        at += 3;
                        break;
                    } else if !triple && bytes[at] == quote {
                        at += 1;
                        break;
                    } else if !triple && bytes[at] == b'\n' {
                        break;
                    } else {
                        at += 1;
                    }
                }
            }
            _ => at += 1,
        }
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn statements(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    for child in named(node) {
        visit(cx, child, Role::Child);
    }
}

fn block(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.open(Kind::Block, role, node);
    statements(cx, node);
    // `def g(x):` and nothing below: the grammar takes it, Python does not.
    if !node.has_error() && node.start_byte() > 0 && named(node).is_empty() {
        cx.b.unread(node.start_byte(), node.end_byte());
    }
    cx.close();
}

fn field(cx: &mut Cx<'_>, node: ts::Node<'_>, name: &str, role: Role) {
    if let Some(child) = node.child_by_field_name(name) {
        visit(cx, child, role);
    }
}

/// `node` as `role`, a `a, b` pattern giving one target each.
fn targets(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    if matches!(node.kind(), "pattern_list" | "expression_list") {
        for child in named(node) {
            visit(cx, child, Role::Target);
        }
    } else {
        visit(cx, node, Role::Target);
    }
}

fn operator(text: &str) -> Option<Op> {
    Some(match text.trim_end_matches('=') {
        "+" => Op::Add,
        "-" => Op::Sub,
        "*" => Op::Mul,
        "/" => Op::Div,
        "//" => Op::IntDiv,
        "%" => Op::Mod,
        "**" => Op::Pow,
        "@" => Op::MatMul,
        "<<" => Op::Shl,
        ">>" => Op::Shr,
        "&" => Op::BitAnd,
        "|" => Op::BitOr,
        "^" => Op::BitXor,
        _ => return None,
    })
}

fn comparison(text: &str) -> Op {
    match text.split_whitespace().collect::<Vec<_>>().as_slice() {
        ["=="] => Op::Eq,
        ["!="] | ["<>"] => Op::Ne,
        ["<"] => Op::Lt,
        ["<="] => Op::Le,
        [">"] => Op::Gt,
        [">="] => Op::Ge,
        ["is"] => Op::Is,
        ["is", "not"] => Op::IsNot,
        ["in"] => Op::In,
        ["not", "in"] => Op::NotIn,
        _ => Op::Cmp,
    }
}

fn visit(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.nested(role, node, |cx| dispatch(cx, node, role));
}

fn dispatch(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let kids = || named(node);
    let one = |kind: Kind, cx: &mut Cx<'_>, each: Role| {
        let id = cx.open(kind, role, node);
        for child in named(node) {
            visit(cx, child, each);
        }
        cx.close();
        id
    };
    match node.kind() {
        // Transparent wrappers.
        "expression_statement" | "parenthesized_expression" => {
            let inner = kids();
            if let [only] = inner.as_slice() {
                visit(cx, *only, role);
            } else {
                one(Kind::Tuple, cx, Role::Child);
            }
        }
        "pass_statement" | "line_continuation" => {}
        "block" => block(cx, node, role),

        // Declarations.
        "decorated_definition" => {
            if let Some(definition) = node.child_by_field_name("definition") {
                define(cx, definition, node, role);
            }
        }
        "function_definition" | "class_definition" => define(cx, node, node, role),
        "lambda" => {
            let id = cx.open(Kind::Function, role, node);
            cx.flag(id, flag::LAMBDA);
            if let Some(list) = node.child_by_field_name("parameters") {
                parameters(cx, list);
            }
            if let Some(body) = node.child_by_field_name("body") {
                cx.open(Kind::Block, Role::Body, body);
                cx.open(Kind::Return, Role::Child, body);
                visit(cx, body, Role::Value);
                cx.close();
                cx.close();
            }
            cx.close();
        }
        "import_statement" => {
            for name in fields(node, "name") {
                import(cx, node, name, role);
            }
        }
        "import_from_statement" | "future_import_statement" => {
            let module = node.child_by_field_name("module_name");
            let module = module.map_or_else(|| "__future__".into(), |m| cx.spelled(m));
            let id = cx.open(Kind::Import, role, node);
            cx.name(id, &module);
            for name in fields(node, "name") {
                imported(cx, name);
            }
            if let Some(star) = kids().into_iter().find(|n| n.kind() == "wildcard_import") {
                cx.leaf(Kind::ImportName, Role::Child, star, "*");
            }
            cx.close();
        }
        "global_statement" | "nonlocal_statement" => {
            one(Kind::ScopeDecl, cx, Role::Child);
        }
        "type_alias_statement" => {
            cx.open(Kind::Let, role, node);
            // `type Pair[T] = tuple[T, T]` and `type Pair = ...`: the name
            // stands in a `type` node, the parameters in a `generic_type`.
            if let Some(left) = node.child_by_field_name("left") {
                let inner = if left.kind() == "type" {
                    left.named_child(0).unwrap_or(left)
                } else {
                    left
                };
                if inner.kind() == "generic_type" {
                    let parts = named(inner);
                    if let Some((name, params)) = parts.split_first() {
                        visit(cx, *name, Role::Target);
                        for list in params {
                            type_params(cx, *list);
                        }
                    }
                } else if inner.kind() == "identifier" {
                    visit(cx, inner, Role::Target);
                } else {
                    visit(cx, left, Role::Target);
                }
            }
            field(cx, node, "right", Role::Value);
            cx.close();
        }

        // Assignments.
        "assignment" => {
            let id = cx.open(Kind::Assign, role, node);
            if let Some(annotation) = node.child_by_field_name("type") {
                cx.b.edit(id).kind = Kind::Let;
                field(cx, node, "left", Role::Target);
                visit(cx, annotation, Role::Type);
            } else if let Some(left) = node.child_by_field_name("left") {
                targets(cx, left);
            }
            // `a = b = 1` nests: two targets would mean unpacking.
            if let Some(value) = node.child_by_field_name("right") {
                visit(cx, value, Role::Value);
            }
            if role == Role::Value {
                cx.flag(id, flag::VALUED);
            }
            cx.close();
        }
        "augmented_assignment" => {
            let id = cx.open(Kind::Assign, role, node);
            if let Some(op) = node.child_by_field_name("operator") {
                let op = operator(cx.text(op)).unwrap_or(Op::Add);
                cx.op(id, op);
            }
            field(cx, node, "left", Role::Target);
            field(cx, node, "right", Role::Value);
            cx.close();
        }
        "named_expression" => {
            let id = cx.open(Kind::Assign, role, node);
            cx.flag(id, flag::VALUED);
            field(cx, node, "name", Role::Target);
            field(cx, node, "value", Role::Value);
            cx.close();
        }

        // Control.
        "if_statement" => {
            cx.open(Kind::If, role, node);
            field(cx, node, "condition", Role::Cond);
            field(cx, node, "consequence", Role::Then);
            alternatives(cx, &fields(node, "alternative"));
            cx.close();
        }
        "conditional_expression" => {
            let id = cx.open(Kind::If, role, node);
            cx.flag(id, flag::VALUED);
            if let [then, cond, other] = kids().as_slice() {
                visit(cx, *cond, Role::Cond);
                visit(cx, *then, Role::Then);
                visit(cx, *other, Role::Else);
            }
            cx.close();
        }
        "for_statement" | "while_statement" => {
            let id = cx.open(Kind::Loop, role, node);
            if node.kind() == "while_statement" {
                cx.op(id, Op::While);
                field(cx, node, "condition", Role::Cond);
            } else {
                cx.op(id, Op::ForEach);
                if has_token(node, "async") {
                    cx.flag(id, flag::ASYNC);
                }
                if let Some(left) = node.child_by_field_name("left") {
                    targets(cx, left);
                }
                field(cx, node, "right", Role::Iter);
            }
            field(cx, node, "body", Role::Body);
            for clause in fields(node, "alternative") {
                field(cx, clause, "body", Role::Else);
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
        "raise_statement" => {
            one(Kind::Throw, cx, Role::Value);
        }
        "yield" => {
            let from = has_token(node, "from");
            one(
                if from { Kind::YieldFrom } else { Kind::Yield },
                cx,
                Role::Value,
            );
        }
        "assert_statement" => {
            cx.open(Kind::Assert, role, node);
            for (i, child) in kids().into_iter().enumerate() {
                visit(cx, child, if i == 0 { Role::Cond } else { Role::Value });
            }
            cx.close();
        }
        "delete_statement" => {
            cx.open(Kind::Delete, role, node);
            for child in kids() {
                if child.kind() == "expression_list" {
                    named(child)
                        .into_iter()
                        .for_each(|c| visit(cx, c, Role::Value));
                } else {
                    visit(cx, child, Role::Value);
                }
            }
            cx.close();
        }
        "try_statement" => {
            cx.open(Kind::Try, role, node);
            field(cx, node, "body", Role::Body);
            for clause in kids() {
                match clause.kind() {
                    "except_clause" | "except_group_clause" => catch(cx, clause),
                    "else_clause" => field(cx, clause, "body", Role::Else),
                    "finally_clause" => {
                        if let Some(body) = named(clause).into_iter().find(|n| n.kind() == "block")
                        {
                            block(cx, body, Role::Finally);
                        }
                    }
                    _ => {}
                }
            }
            cx.close();
        }
        "with_statement" => {
            let id = cx.open(Kind::With, role, node);
            cx.op(id, Op::Using);
            if has_token(node, "async") {
                cx.flag(id, flag::ASYNC);
            }
            for clause in kids().into_iter().filter(|n| n.kind() == "with_clause") {
                for item in named(clause) {
                    let value = item.child_by_field_name("value").unwrap_or(item);
                    cx.open(Kind::Item, Role::Item, item);
                    if value.kind() == "as_pattern" {
                        aliased(cx, value);
                    } else {
                        visit(cx, value, Role::Value);
                    }
                    cx.close();
                }
            }
            field(cx, node, "body", Role::Body);
            cx.close();
        }
        "match_statement" => {
            cx.open(Kind::Switch, role, node);
            for subject in fields(node, "subject") {
                visit(cx, subject, Role::Subject);
            }
            if let Some(body) = node.child_by_field_name("body") {
                for arm in named(body) {
                    let id = cx.open(Kind::Case, Role::Case, arm);
                    let patterns: Vec<_> = named(arm)
                        .into_iter()
                        .filter(|n| n.kind() == "case_pattern")
                        .collect();
                    if patterns.iter().any(|p| cx.text(*p) == "_") {
                        cx.flag(id, flag::DEFAULT);
                    }
                    for pattern in patterns {
                        visit(cx, pattern, Role::Pattern);
                    }
                    if let Some(guard) = arm.child_by_field_name("guard") {
                        for test in named(guard) {
                            visit(cx, test, Role::Guard);
                        }
                    }
                    field(cx, arm, "consequence", Role::Body);
                    cx.close();
                }
            }
            cx.close();
        }
        "print_statement" | "exec_statement" => {
            // Python 2.
            cx.open(Kind::Call, role, node);
            let callee = node.kind().trim_end_matches("_statement");
            cx.leaf(Kind::Name, Role::Callee, node, callee);
            for child in kids() {
                visit(cx, child, Role::Arg);
            }
            cx.close();
        }

        // Names and access.
        "identifier" | "keyword_identifier" => {
            let text = cx.text(node);
            cx.leaf(Kind::Name, role, node, text);
        }
        "attribute" => {
            let id = cx.open(Kind::Member, role, node);
            if let Some(name) = node.child_by_field_name("attribute") {
                let text = cx.text(name);
                cx.name(id, text);
            }
            field(cx, node, "object", Role::Object);
            cx.close();
        }
        "subscript" => {
            cx.open(Kind::Index, role, node);
            field(cx, node, "value", Role::Object);
            for index in fields(node, "subscript") {
                visit(cx, index, Role::Index);
            }
            cx.close();
        }
        "slice" => {
            cx.open(Kind::Slice, role, node);
            let mut slot = 0;
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if child.kind() == ":" {
                    slot += 1;
                } else if child.is_named() {
                    visit(cx, child, [Role::Lo, Role::Hi, Role::Step][slot.min(2)]);
                }
            }
            cx.close();
        }

        // Calls.
        "call" => {
            cx.open(Kind::Call, role, node);
            field(cx, node, "function", Role::Callee);
            if let Some(arguments) = node.child_by_field_name("arguments") {
                if arguments.kind() == "generator_expression" {
                    visit(cx, arguments, Role::Arg);
                } else {
                    for argument in named(arguments) {
                        visit(cx, argument, Role::Arg);
                    }
                }
            }
            cx.close();
        }
        "keyword_argument" => {
            let id = cx.open(Kind::NamedArg, role, node);
            if let Some(name) = node.child_by_field_name("name") {
                let text = cx.text(name);
                cx.name(id, text);
            }
            field(cx, node, "value", Role::Value);
            cx.close();
        }
        "list_splat" | "list_splat_pattern" => {
            one(Kind::Spread, cx, Role::Value);
        }
        "dictionary_splat" | "dictionary_splat_pattern" => {
            let id = one(Kind::Spread, cx, Role::Value);
            cx.op(id, Op::MapOf);
        }

        // Operators.
        "binary_operator" => {
            let id = cx.open(Kind::Binary, role, node);
            if let Some(op) = node.child_by_field_name("operator") {
                let op = operator(cx.text(op)).unwrap_or(Op::None);
                cx.op(id, op);
            }
            field(cx, node, "left", Role::Left);
            field(cx, node, "right", Role::Right);
            cx.close();
        }
        "boolean_operator" => {
            let id = cx.open(Kind::Binary, role, node);
            cx.op(id, if has_token(node, "or") { Op::Or } else { Op::And });
            field(cx, node, "left", Role::Left);
            field(cx, node, "right", Role::Right);
            cx.close();
        }
        "not_operator" => {
            let id = one(Kind::Unary, cx, Role::Value);
            cx.op(id, Op::Not);
        }
        "unary_operator" => {
            let id = one(Kind::Unary, cx, Role::Value);
            let op = match node.child_by_field_name("operator").map(|o| cx.text(o)) {
                Some("-") => Op::Neg,
                Some("~") => Op::BitNot,
                _ => Op::Pos,
            };
            cx.op(id, op);
        }
        "await" => {
            let id = one(Kind::Unary, cx, Role::Value);
            cx.op(id, Op::Await);
        }
        "comparison_operator" => compare(cx, node, role),

        // Containers.
        "list" | "list_pattern" => {
            one(Kind::List, cx, Role::Child);
        }
        "tuple" | "tuple_pattern" | "expression_list" | "pattern_list" => {
            one(Kind::Tuple, cx, Role::Child);
        }
        "set" => {
            one(Kind::Set, cx, Role::Child);
        }
        "dictionary" => {
            one(Kind::Map, cx, Role::Child);
        }
        "pair" => {
            cx.open(Kind::Entry, role, node);
            field(cx, node, "key", Role::Key);
            field(cx, node, "value", Role::Value);
            cx.close();
        }
        "list_comprehension"
        | "set_comprehension"
        | "dictionary_comprehension"
        | "generator_expression" => comprehension(cx, node, role),

        // Literals.
        "integer" => {
            cx.literal(role, node, Op::Int);
        }
        "float" => {
            cx.literal(role, node, Op::Float);
        }
        "true" | "false" => {
            cx.literal(role, node, Op::Bool);
        }
        "none" => {
            cx.literal(role, node, Op::Null);
        }
        "ellipsis" => {
            cx.literal(role, node, Op::Symbol);
        }
        "string" | "concatenated_string" => string(cx, node, role),

        // Types.
        "type" => {
            let id = cx.open(Kind::Type, role, node);
            let text = cx.spelled(node);
            cx.name(id, text.trim_matches(['"', '\'']));
            cx.close();
        }

        // Patterns of `match`.
        "case_pattern" => {
            let inner = kids();
            match inner.as_slice() {
                [] => {
                    let text = cx.text(node);
                    cx.leaf(Kind::Name, role, node, text);
                }
                [only] => visit(cx, *only, role),
                _ => {
                    one(Kind::Tuple, cx, Role::Child);
                }
            }
        }
        "dotted_name" => dotted(cx, node, role),
        "union_pattern" => {
            one(Kind::Set, cx, Role::Child);
        }
        "dict_pattern" => {
            cx.open(Kind::Map, role, node);
            let keys = fields(node, "key");
            let values = fields(node, "value");
            for (key, value) in keys.iter().zip(&values) {
                cx.b.open(
                    Kind::Entry,
                    Role::Child,
                    key.start_byte(),
                    value.end_byte().max(key.start_byte()),
                );
                visit(cx, *key, Role::Key);
                visit(cx, *value, Role::Value);
                cx.close();
            }
            // `**rest` binds the rest, with no key of its own.
            for splat in named(node).into_iter().filter(|n| n.kind() == "splat_pattern") {
                visit(cx, splat, Role::Child);
            }
            cx.close();
        }
        "splat_pattern" => {
            cx.open(Kind::Spread, role, node);
            match kids().first() {
                Some(name) => visit(cx, *name, Role::Value),
                None => {
                    cx.leaf(Kind::Name, Role::Value, node, "_");
                }
            }
            cx.close();
        }
        "class_pattern" => {
            cx.open(Kind::Composite, role, node);
            for (i, child) in kids().into_iter().enumerate() {
                if i == 0 {
                    let text = cx.spelled(child);
                    cx.leaf(Kind::Type, Role::Type, child, &text);
                } else {
                    visit(cx, child, Role::Child);
                }
            }
            cx.close();
        }
        "keyword_pattern" => {
            let id = cx.open(Kind::Entry, role, node);
            for (i, child) in kids().into_iter().enumerate() {
                if i == 0 {
                    let text = cx.text(child);
                    cx.name(id, text);
                } else {
                    visit(cx, child, Role::Value);
                }
            }
            cx.close();
        }
        "as_pattern" => {
            cx.open(Kind::Item, role, node);
            aliased(cx, node);
            cx.close();
        }
        "complex_pattern" => {
            cx.literal(role, node, Op::Float);
        }

        _ => cx.opaque(role, node, |cx| {
            for child in named(node) {
                visit(cx, child, Role::Child);
            }
        }),
    }
}

/// `value as name`, for `with` items and patterns: the value comes first.
fn aliased(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    for (i, child) in named(node).into_iter().enumerate() {
        let role = if i == 0 { Role::Value } else { Role::Target };
        if child.kind() == "as_pattern_target" {
            for name in named(child) {
                visit(cx, name, Role::Target);
            }
        } else {
            visit(cx, child, role);
        }
    }
}

fn define(cx: &mut Cx<'_>, node: ts::Node<'_>, whole: ts::Node<'_>, role: Role) {
    let class = node.kind() == "class_definition";
    let id = cx.open(
        if class { Kind::Class } else { Kind::Function },
        role,
        whole,
    );
    let name = node.child_by_field_name("name").map_or("", |n| cx.text(n));
    cx.name(id, name);
    if name.starts_with('_') && !name.ends_with("__") {
        cx.flag(id, flag::PRIVATE);
    }
    if has_token(node, "async") {
        cx.flag(id, flag::ASYNC);
    }
    if name == "__init__" {
        cx.flag(id, flag::CONSTRUCTOR);
    }
    if whole != node {
        for decorator in named(whole)
            .into_iter()
            .filter(|n| n.kind() == "decorator")
        {
            let Some(target) = named(decorator).into_iter().next() else {
                continue;
            };
            let d = cx.open(Kind::Decorator, Role::Decorator, decorator);
            let spelled = cx.spelled(target.child_by_field_name("function").unwrap_or(target));
            cx.name(d, &spelled);
            match spelled.as_str() {
                "staticmethod" | "classmethod" => cx.flag(id, flag::STATIC),
                "property" | "cached_property" | "functools.cached_property" => {
                    cx.flag(id, flag::ACCESSOR)
                }
                "abstractmethod" | "abc.abstractmethod" | "overload" | "typing.overload" => {
                    cx.flag(id, flag::DECLARATION)
                }
                _ => {}
            }
            if target.kind() == "call" {
                field(cx, target, "function", Role::Callee);
                if let Some(arguments) = target.child_by_field_name("arguments") {
                    for argument in named(arguments) {
                        visit(cx, argument, Role::Arg);
                    }
                }
            } else {
                visit(cx, target, Role::Callee);
            }
            cx.close();
        }
    }
    if let Some(list) = node.child_by_field_name("type_parameters") {
        type_params(cx, list);
    }
    if class {
        cx.op(id, Op::Struct);
        if let Some(bases) = node.child_by_field_name("superclasses") {
            for base in named(bases) {
                visit(cx, base, Role::Base);
            }
        }
    } else {
        if let Some(list) = node.child_by_field_name("parameters") {
            parameters(cx, list);
        }
        field(cx, node, "return_type", Role::Type);
    }
    field(cx, node, "body", Role::Body);
    cx.close();
}

fn type_params(cx: &mut Cx<'_>, list: ts::Node<'_>) {
    for one in named(list) {
        // `T`, `T: Bound`, `*Ts`, `**P`
        let text = cx.spelled(one);
        let (name, bound) = text.split_once(':').unwrap_or((&text, ""));
        let t = cx.open(Kind::Type, Role::TypeParam, one);
        cx.name(t, name.trim_start_matches('*'));
        if !bound.is_empty() {
            cx.leaf(Kind::Type, Role::Child, one, bound);
        }
        cx.close();
    }
}

fn parameters(cx: &mut Cx<'_>, list: ts::Node<'_>) {
    for node in named(list) {
        let mut inner = node;
        let id = cx.open(Kind::Param, Role::Param, node);
        // `*args: int`, `x: int = 3`: peel to the name.
        if matches!(node.kind(), "typed_parameter") {
            if let Some(first) = named(node).into_iter().next() {
                inner = first;
            }
        } else if let Some(name) = node.child_by_field_name("name") {
            inner = name;
        }
        match inner.kind() {
            "identifier" => {
                let text = cx.text(inner);
                cx.name(id, text);
            }
            "list_splat_pattern" | "dictionary_splat_pattern" => {
                cx.flag(id, flag::VARIADIC);
                if inner.kind() == "dictionary_splat_pattern" {
                    cx.op(id, Op::MapOf);
                }
                let text = cx.text(inner).trim_start_matches('*');
                cx.name(id, text);
            }
            "tuple_pattern" => visit(cx, inner, Role::Pattern),
            // Bare `*` and `/`.
            _ => {
                let text = cx.text(inner);
                cx.name(id, text);
            }
        }
        field(cx, node, "type", Role::Type);
        field(cx, node, "value", Role::Default);
        cx.close();
    }
}

fn import(cx: &mut Cx<'_>, node: ts::Node<'_>, name: ts::Node<'_>, role: Role) {
    let path = name.child_by_field_name("name").unwrap_or(name);
    let module = cx.spelled(path);
    let id = cx.open(Kind::Import, role, node);
    cx.name(id, &module);
    // `import a.b as c` binds `c` to the module; `import a.b` binds `a`.
    if let Some(alias) = name.child_by_field_name("alias") {
        let i = cx.open(Kind::ImportName, Role::Child, name);
        cx.name(i, "");
        visit(cx, alias, Role::Target);
        cx.close();
    }
    cx.close();
}

fn imported(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let id = cx.open(Kind::ImportName, Role::Child, node);
    let path = node.child_by_field_name("name").unwrap_or(node);
    let text = cx.spelled(path);
    cx.name(id, &text);
    if let Some(alias) = node.child_by_field_name("alias") {
        visit(cx, alias, Role::Target);
    }
    cx.close();
}

/// `elif` chains nest: `else: if …`.
fn alternatives(cx: &mut Cx<'_>, clauses: &[ts::Node<'_>]) {
    let Some((first, rest)) = clauses.split_first() else {
        return;
    };
    if first.kind() == "elif_clause" {
        let end = rest.last().unwrap_or(first).end_byte();
        cx.b.open(Kind::If, Role::Else, first.start_byte(), end);
        field(cx, *first, "condition", Role::Cond);
        field(cx, *first, "consequence", Role::Then);
        if !rest.is_empty() {
            cx.nested(Role::Else, rest[0], |cx| alternatives(cx, rest));
        }
        cx.close();
    } else {
        field(cx, *first, "body", Role::Else);
    }
}

fn catch(cx: &mut Cx<'_>, clause: ts::Node<'_>) {
    cx.open(Kind::Catch, Role::Catch, clause);
    for child in named(clause) {
        match child.kind() {
            "block" => block(cx, child, Role::Body),
            "as_pattern" => {
                for part in named(child) {
                    if part.kind() == "as_pattern_target" {
                        for name in named(part) {
                            visit(cx, name, Role::Target);
                        }
                    } else {
                        caught(cx, part);
                    }
                }
            }
            _ => caught(cx, child),
        }
    }
    cx.close();
}

/// `except (A, B)`: one type each.
fn caught(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    if node.kind() == "tuple" {
        for part in named(node) {
            caught(cx, part);
        }
    } else {
        let text = cx.spelled(node);
        cx.leaf(Kind::Type, Role::Type, node, &text);
    }
}

/// `a < b < c` is `a < b and b < c`.
fn compare(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let terms = named(node);
    let ops: Vec<Op> = fields_any(node, "operators")
        .into_iter()
        .map(|n| comparison(cx.text(n)))
        .collect();
    fn chain(cx: &mut Cx<'_>, role: Role, terms: &[ts::Node<'_>], ops: &[Op]) {
        let [.., left, right] = terms else { return };
        let (Some(op), start, end) = (ops.last(), terms[0].start_byte(), right.end_byte()) else {
            return;
        };
        if terms.len() > 2 {
            let id = cx.b.open(Kind::Binary, role, start, end);
            cx.op(id, Op::And);
            let (before, ops) = (&terms[..terms.len() - 1], &ops[..ops.len() - 1]);
            cx.nested(Role::Left, terms[0], |cx| chain(cx, Role::Left, before, ops));
            chain(cx, Role::Right, &terms[terms.len() - 2..], &[*op]);
            cx.close();
        } else {
            let id = cx.b.open(Kind::Binary, role, start, end);
            cx.op(id, *op);
            visit(cx, *left, Role::Left);
            visit(cx, *right, Role::Right);
            cx.close();
        }
    }
    chain(cx, role, &terms, &ops);
}

fn fields_any<'t>(node: ts::Node<'t>, field: &str) -> Vec<ts::Node<'t>> {
    let mut cursor = node.walk();
    node.children_by_field_name(field, &mut cursor).collect()
}

fn comprehension(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Comp, role, node);
    cx.op(
        id,
        match node.kind() {
            "list_comprehension" => Op::ListOf,
            "set_comprehension" => Op::SetOf,
            "dictionary_comprehension" => Op::MapOf,
            _ => Op::Generator,
        },
    );
    let clauses: Vec<_> = named(node)
        .into_iter()
        .filter(|n| matches!(n.kind(), "for_in_clause" | "if_clause"))
        .collect();
    // Clauses first: they bind the names the value uses.
    let mut open = false;
    for clause in clauses {
        if clause.kind() == "for_in_clause" {
            if open {
                cx.close();
            }
            let c = cx.open(Kind::Clause, Role::Child, clause);
            open = true;
            if has_token(clause, "async") {
                cx.flag(c, flag::ASYNC);
            }
            if let Some(left) = clause.child_by_field_name("left") {
                targets(cx, left);
            }
            field(cx, clause, "right", Role::Iter);
        } else {
            for test in named(clause) {
                visit(cx, test, Role::Guard);
            }
        }
    }
    if open {
        cx.close();
    }
    match node.child_by_field_name("body") {
        Some(body) if body.kind() == "pair" => {
            field(cx, body, "key", Role::Key);
            field(cx, body, "value", Role::Value);
        }
        Some(body) => visit(cx, body, Role::Value),
        None => {}
    }
    cx.close();
}

fn string(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let mut holes = Vec::new();
    let mut stack = vec![node];
    while let Some(next) = stack.pop() {
        for child in named(next).into_iter().rev() {
            if child.kind() == "interpolation" {
                holes.push(child);
            } else if matches!(child.kind(), "string" | "format_specifier") {
                stack.push(child);
            }
        }
    }
    if holes.is_empty() {
        let text = cx.text(node);
        let prefix = &text[..text.find(['"', '\'']).unwrap_or(0)];
        let bytes = prefix.contains(['b', 'B']);
        cx.literal(role, node, if bytes { Op::Bytes } else { Op::Str });
        return;
    }
    holes.sort_by_key(|n| n.start_byte());
    let id = cx.open(Kind::Template, role, node);
    let text = cx.text(node);
    cx.name(id, text);
    for hole in holes {
        if let Some(expression) = hole.child_by_field_name("expression") {
            visit(cx, expression, Role::Part);
        }
    }
    cx.close();
}

fn dotted(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let parts = named(node);
    fn chain(cx: &mut Cx<'_>, parts: &[ts::Node<'_>], role: Role) {
        let Some((last, rest)) = parts.split_last() else {
            return;
        };
        let text = cx.text(*last);
        if rest.is_empty() {
            cx.leaf(Kind::Name, role, *last, text);
        } else {
            let id =
                cx.b.open(Kind::Member, role, parts[0].start_byte(), last.end_byte());
            cx.name(id, text);
            chain(cx, rest, Role::Object);
            cx.close();
        }
    }
    chain(cx, &parts, role);
}
