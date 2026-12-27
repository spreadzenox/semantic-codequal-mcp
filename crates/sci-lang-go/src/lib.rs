//! Go for the universal tree.
use sci_uast::{
    fields, flag, has_token, named, ts, Adapter, Builder, Cx, Kind, Lang, Op, Role, Tree,
};

mod grammar;
mod types;

pub struct Go;

impl Adapter for Go {
    fn grammar(&self) -> ts::Language {
        tree_sitter_go::LANGUAGE.into()
    }

    fn lang(&self) -> Lang {
        Lang::Go
    }

    fn read(&self, source: &str) -> Tree {
        let mut cx = Cx {
            b: Builder::new(Lang::Go, source),
            source,
            depth: 0,
        };
        match grammar::parse(&self.grammar(), source) {
            Some((tree, unread)) => {
                self.module(&mut cx, tree.root_node());
                for (start, end) in unread {
                    cx.b.unread(start, end);
                }
            }
            None => {
                cx.b.unread(0, source.len());
                cx.b.open(Kind::Unread, Role::Child, 0, source.len());
                cx.close();
            }
        }
        let mut out = cx.b.finish();
        out.fit(source);
        out
    }

    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>) {
        // A file the grammar gives up on has an `ERROR` root: its children are
        // still the declarations.
        for child in named(root) {
            if child.kind() == "package_clause" {
                let name = named(child).first().map_or("", |n| cx.text(*n));
                cx.name(0, name);
            } else {
                visit(cx, child, Role::Child);
            }
        }
    }
}

fn visit(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.nested(role, node, |cx| dispatch(cx, node, role));
}

fn all(cx: &mut Cx<'_>, nodes: Vec<ts::Node<'_>>, role: Role) {
    for node in nodes {
        visit(cx, node, role);
    }
}

fn field(cx: &mut Cx<'_>, node: ts::Node<'_>, name: &str, role: Role) {
    if let Some(child) = node.child_by_field_name(name) {
        visit(cx, child, role);
    }
}

/// A child the contract requires: a broken file may lack it.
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

/// The members of the `expression_list` in field `name`, one `role` each.
fn list(cx: &mut Cx<'_>, node: ts::Node<'_>, name: &str, role: Role) {
    match node.child_by_field_name(name) {
        Some(list) if list.kind() == "expression_list" => all(cx, named(list), role),
        child => need(cx, node, child, role),
    }
}

fn statements(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    for child in named(node) {
        if child.kind() == "statement_list" {
            statements(cx, child);
        } else {
            visit(cx, child, Role::Child);
        }
    }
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
        "&" => Op::BitAnd,
        "|" => Op::BitOr,
        "^" => Op::BitXor,
        "&^" => Op::AndNot,
        "&&" => Op::And,
        "||" => Op::Or,
        "==" => Op::Eq,
        "!=" => Op::Ne,
        "<" => Op::Lt,
        "<=" => Op::Le,
        ">" => Op::Gt,
        ">=" => Op::Ge,
        _ => Op::None,
    }
}

fn dispatch(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let kids = || named(node);
    let text_of = |cx: &Cx<'_>, name: &str| {
        let child = node.child_by_field_name(name);
        child.map_or("", |c| &cx.source[c.byte_range()]).to_owned()
    };
    let one = |kind: Kind, cx: &mut Cx<'_>, each: Role| {
        let id = cx.open(kind, role, node);
        all(cx, named(node), each);
        cx.close();
        id
    };
    match node.kind() {
        // Transparent wrappers.
        "expression_statement" | "parenthesized_expression" | "literal_element" => {
            need(cx, node, kids().first().copied(), role);
        }
        "empty_statement" => {}
        "block" | "statement_list" => {
            cx.open(Kind::Block, role, node);
            statements(cx, node);
            cx.close();
        }

        // Declarations.
        "import_declaration" | "import_spec_list" | "const_declaration" | "var_declaration"
        | "var_spec_list" | "type_declaration" => all(cx, kids(), role),
        "import_spec" => import(cx, node, role),
        "function_declaration" | "method_declaration" | "method_elem" | "func_literal" => {
            function(cx, node, role);
        }
        "type_spec" | "type_alias" => types::define(cx, node, role),
        "const_spec" | "var_spec" => {
            let id = cx.open(Kind::Let, role, node);
            if node.kind() == "const_spec" {
                cx.flag(id, flag::VALUED);
            }
            all(cx, fields(node, "name"), Role::Target);
            field(cx, node, "type", Role::Type);
            // Without a value, a constant repeats the expression above it.
            if node.child_by_field_name("value").is_some() {
                list(cx, node, "value", Role::Value);
            }
            cx.close();
        }

        // Assignments.
        "short_var_declaration" | "assignment_statement" | "receive_statement" => {
            let declares = has_token(node, ":=");
            if node.kind() == "receive_statement" && node.child_by_field_name("left").is_none() {
                return need_field(cx, node, "right", role);
            }
            let kind = if declares { Kind::Let } else { Kind::Assign };
            let id = cx.open(kind, role, node);
            let op = text_of(cx, "operator");
            cx.op(id, operator(op.strip_suffix('=').unwrap_or("")));
            list(cx, node, "left", Role::Target);
            match types::tested(cx, node) {
                Some(assertion) => types::instance_of(cx, assertion),
                None => list(cx, node, "right", Role::Value),
            }
            cx.close();
        }
        "inc_statement" | "dec_statement" => {
            let id = cx.open(Kind::Assign, role, node);
            let up = node.kind() == "inc_statement";
            cx.op(id, if up { Op::Add } else { Op::Sub });
            need(cx, node, kids().first().copied(), Role::Target);
            let sign = node.child(node.child_count().saturating_sub(1) as _);
            let step = cx.leaf(Kind::Literal, Role::Value, sign.unwrap_or(node), "1");
            cx.op(step, Op::Int);
            cx.close();
        }

        // Control.
        "if_statement" => scoped(cx, node, role, |cx, role| {
            cx.open(Kind::If, role, node);
            need_field(cx, node, "condition", Role::Cond);
            need_field(cx, node, "consequence", Role::Then);
            field(cx, node, "alternative", Role::Else);
            cx.close();
        }),
        "for_statement" => each(cx, node, role),
        "expression_switch_statement" | "type_switch_statement" => {
            scoped(cx, node, role, |cx, role| {
                cx.open(Kind::Switch, role, node);
                if let Some(alias) = node.child_by_field_name("alias") {
                    // `switch v := x.(type)`: `v` is bound to `x`, retyped by each case.
                    cx.b.open(
                        Kind::Let,
                        Role::Subject,
                        alias.start_byte(),
                        node.child_by_field_name("value")
                            .unwrap_or(alias)
                            .end_byte(),
                    );
                    all(cx, named(alias), Role::Target);
                    field(cx, node, "value", Role::Value);
                    cx.close();
                } else {
                    field(cx, node, "value", Role::Subject);
                }
                cases(cx, node);
                cx.close();
            });
        }
        "select_statement" => {
            // The operator tells `select {}`, which waits, from `switch {}`.
            let id = cx.open(Kind::Switch, role, node);
            cx.op(id, Op::Receive);
            cases(cx, node);
            cx.close();
        }
        "expression_case" | "type_case" | "communication_case" | "default_case" => {
            let id = cx.open(Kind::Case, role, node);
            match node.kind() {
                "expression_case" => list(cx, node, "value", Role::Pattern),
                "type_case" => all(cx, fields(node, "type"), Role::Pattern),
                "communication_case" => need_field(cx, node, "communication", Role::Pattern),
                _ => cx.flag(id, flag::DEFAULT),
            }
            match kids().into_iter().find(|n| n.kind() == "statement_list") {
                Some(body) => visit(cx, body, Role::Body),
                None => {
                    cx.b.open(Kind::Block, Role::Body, node.end_byte(), node.end_byte());
                    cx.close();
                }
            }
            cx.close();
        }
        "return_statement" => {
            cx.open(Kind::Return, role, node);
            for child in kids() {
                if child.kind() == "expression_list" {
                    all(cx, named(child), Role::Value);
                } else {
                    visit(cx, child, Role::Value);
                }
            }
            cx.close();
        }
        "break_statement" | "continue_statement" | "goto_statement" => {
            let kind = match node.kind() {
                "break_statement" => Kind::Break,
                "continue_statement" => Kind::Continue,
                _ => Kind::Goto,
            };
            let id = cx.open(kind, role, node);
            if let Some(label) = kids().first() {
                let text = cx.text(*label);
                cx.name(id, text);
            } else if kind == Kind::Goto {
                cx.name(id, "");
            }
            cx.close();
        }
        // A jump to the next case; no label can bear the name of a keyword.
        "fallthrough_statement" => {
            cx.leaf(Kind::Goto, role, node, "fallthrough");
        }
        "labeled_statement" => {
            let id = cx.open(Kind::Label, role, node);
            let label = text_of(cx, "label");
            cx.name(id, &label);
            let body = kids().into_iter().skip(1);
            for body in body.filter(|n| n.kind() != "empty_statement") {
                cx.open(Kind::Block, Role::Body, body);
                visit(cx, body, Role::Child);
                cx.close();
            }
            cx.close();
        }
        "go_statement" | "defer_statement" => {
            let spawn = node.kind() == "go_statement";
            cx.open(if spawn { Kind::Spawn } else { Kind::Defer }, role, node);
            need(cx, node, kids().first().copied(), Role::Value);
            cx.close();
        }
        "send_statement" => {
            let id = cx.open(Kind::Binary, role, node);
            cx.op(id, Op::Send);
            need_field(cx, node, "channel", Role::Left);
            need_field(cx, node, "value", Role::Right);
            cx.close();
        }

        // Names and access.
        "identifier" | "blank_identifier" | "field_identifier" | "package_identifier"
        | "label_name" | "iota" => {
            let text = cx.text(node);
            cx.leaf(Kind::Name, role, node, text);
        }
        "selector_expression" => {
            let id = cx.open(Kind::Member, role, node);
            let name = text_of(cx, "field");
            cx.name(id, &name);
            field(cx, node, "operand", Role::Object);
            cx.close();
        }
        "index_expression" => {
            cx.open(Kind::Index, role, node);
            need_field(cx, node, "operand", Role::Object);
            field(cx, node, "index", Role::Index);
            cx.close();
        }
        // `Pair[int, string]` as a value; one argument reads as `index_expression`.
        "type_instantiation_expression" => {
            cx.open(Kind::Index, role, node);
            for (i, child) in kids().into_iter().enumerate() {
                if i == 0 {
                    types::as_value(cx, child, Role::Object);
                } else {
                    visit(cx, child, Role::Index);
                }
            }
            cx.close();
        }
        "slice_expression" => {
            cx.open(Kind::Index, role, node);
            need_field(cx, node, "operand", Role::Object);
            let from = node.child_by_field_name("operand").unwrap_or(node);
            cx.b.open(Kind::Slice, Role::Index, from.end_byte(), node.end_byte());
            field(cx, node, "start", Role::Lo);
            field(cx, node, "end", Role::Hi);
            field(cx, node, "capacity", Role::Step);
            cx.close();
            cx.close();
        }

        // Calls and conversions.
        "call_expression" => call(cx, node, role),
        "argument_list" => all(cx, kids(), role),
        "variadic_argument" => {
            cx.open(Kind::Spread, role, node);
            need(cx, node, kids().first().copied(), Role::Value);
            cx.close();
        }
        // `f[int](x)` reads as a conversion to a generic type.
        "type_conversion_expression" if types::generic_call(node) => call(cx, node, role),
        "type_conversion_expression" | "type_assertion_expression" => {
            cx.open(Kind::Cast, role, node);
            need_field(cx, node, "type", Role::Type);
            need_field(cx, node, "operand", Role::Value);
            cx.close();
        }

        // Operators.
        "binary_expression" => {
            let id = cx.open(Kind::Binary, role, node);
            let op = text_of(cx, "operator");
            cx.op(id, operator(&op));
            need_field(cx, node, "left", Role::Left);
            need_field(cx, node, "right", Role::Right);
            cx.close();
        }
        "unary_expression" => {
            let id = cx.open(Kind::Unary, role, node);
            let op = match text_of(cx, "operator").as_str() {
                "-" => Op::Neg,
                "!" => Op::Not,
                "^" => Op::BitNot,
                "*" => Op::Deref,
                "&" => Op::Ref,
                "<-" => Op::Receive,
                _ => Op::Pos,
            };
            cx.op(id, op);
            need_field(cx, node, "operand", Role::Value);
            cx.close();
        }

        // Literals.
        "composite_literal" => {
            cx.open(Kind::Composite, role, node);
            let kind = node.child_by_field_name("type");
            field(cx, node, "type", Role::Type);
            if let Some(body) = node.child_by_field_name("body") {
                elements(cx, body, kind);
            }
            cx.close();
        }
        "literal_value" => composite(cx, node, role, None),
        "int_literal" => {
            cx.literal(role, node, Op::Int);
        }
        "float_literal" | "imaginary_literal" => {
            cx.literal(role, node, Op::Float);
        }
        "rune_literal" => {
            cx.literal(role, node, Op::Char);
        }
        "raw_string_literal" | "interpreted_string_literal" => {
            cx.literal(role, node, Op::Str);
        }
        "true" | "false" => {
            cx.literal(role, node, Op::Bool);
        }
        "nil" => {
            cx.literal(role, node, Op::Null);
        }

        kind if types::is_type(kind) => types::written(cx, node, role),

        "ERROR" => {
            one(Kind::Unread, cx, Role::Child);
        }
        _ => cx.opaque(role, node, |cx| all(cx, named(node), Role::Child)),
    }
}

/// `if x := f(); x > 0 {}` is `{ x := f(); if x > 0 {} }`.
fn scoped(
    cx: &mut Cx<'_>,
    node: ts::Node<'_>,
    role: Role,
    statement: impl FnOnce(&mut Cx<'_>, Role),
) {
    match node.child_by_field_name("initializer") {
        Some(init) if init.kind() != "empty_statement" => {
            cx.open(Kind::Block, role, node);
            visit(cx, init, Role::Child);
            statement(cx, Role::Child);
            cx.close();
        }
        _ => statement(cx, role),
    }
}

fn cases(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let arms = named(node).into_iter();
    all(
        cx,
        arms.filter(|n| n.kind().ends_with("_case")).collect(),
        Role::Case,
    );
}

fn each(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Loop, role, node);
    let body = node.child_by_field_name("body");
    let head = named(node).into_iter().find(|n| Some(*n) != body);
    match head {
        None => cx.op(id, Op::Infinite),
        Some(clause) if clause.kind() == "for_clause" => {
            cx.op(id, Op::ForC);
            field(cx, clause, "initializer", Role::Init);
            field(cx, clause, "condition", Role::Cond);
            field(cx, clause, "update", Role::Step);
        }
        Some(clause) if clause.kind() == "range_clause" => {
            cx.op(id, Op::ForEach);
            if clause.child_by_field_name("left").is_some() {
                list(cx, clause, "left", Role::Target);
            }
            field(cx, clause, "right", Role::Iter);
        }
        Some(condition) => {
            cx.op(id, Op::While);
            visit(cx, condition, Role::Cond);
        }
    }
    need(cx, node, body, Role::Body);
    cx.close();
}

fn import(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Import, role, node);
    let path = node.child_by_field_name("path").map_or("", |p| cx.text(p));
    let path = path.trim_matches(['"', '`']);
    if path.starts_with('.') {
        cx.name(id, path);
    } else {
        cx.name(id, &path.replace('/', "."));
    }
    if let Some(alias) = node.child_by_field_name("name") {
        let dot = alias.kind() == "dot";
        let name = cx.open(Kind::ImportName, Role::Child, alias);
        cx.name(name, if dot { "*" } else { "" });
        if !dot {
            visit(cx, alias, Role::Target);
        }
        cx.close();
    }
    cx.close();
}

fn function(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Function, role, node);
    let name = node.child_by_field_name("name").map_or("", |n| cx.text(n));
    let receiver = node.child_by_field_name("receiver");
    let owner = receiver.and_then(|r| types::owner(cx, r));
    match (node.kind(), owner) {
        ("func_literal", _) => cx.flag(id, flag::LAMBDA),
        (_, Some(owner)) => cx.name(id, &format!("{owner}.{name}")),
        _ => cx.name(id, name),
    }
    if matches!(node.kind(), "method_declaration" | "method_elem") {
        cx.flag(id, flag::METHOD);
    }
    types::parameters(cx, node);
    for list in receiver
        .into_iter()
        .chain(node.child_by_field_name("parameters"))
    {
        parameters(cx, list);
    }
    let result = node.child_by_field_name("result");
    if let Some(result) = result {
        types::result(cx, result);
    }
    match node.child_by_field_name("body") {
        Some(body) => {
            cx.open(Kind::Block, Role::Body, body);
            // Named results are variables of the body.
            for result in result
                .filter(|r| r.kind() == "parameter_list")
                .map(named)
                .into_iter()
                .flatten()
            {
                let names = fields(result, "name");
                if !names.is_empty() {
                    cx.open(Kind::Let, Role::Child, result);
                    all(cx, names, Role::Target);
                    field(cx, result, "type", Role::Type);
                    cx.close();
                }
            }
            statements(cx, body);
            cx.close();
        }
        None => cx.flag(id, flag::DECLARATION),
    }
    cx.close();
}

/// `a, b int` is two parameters, `int` alone is one without a name.
fn parameters(cx: &mut Cx<'_>, list: ts::Node<'_>) {
    for node in named(list) {
        if node.is_error() {
            continue;
        }
        let names = fields(node, "name");
        for i in 0..names.len().max(1) {
            let name = names.get(i).copied();
            let id = cx.open(
                Kind::Param,
                Role::Param,
                name.filter(|_| names.len() > 1).unwrap_or(node),
            );
            if let Some(name) = name {
                let text = cx.text(name);
                cx.name(id, text);
            }
            if node.kind() == "variadic_parameter_declaration" {
                cx.flag(id, flag::VARIADIC);
            }
            field(cx, node, "type", Role::Type);
            cx.close();
        }
    }
}

fn call(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    // A `type_conversion_expression` holds one operand and a generic type.
    let generic = node.child_by_field_name("type");
    let holder = generic.unwrap_or(node);
    let callee = holder.child_by_field_name(if generic.is_some() {
        "type"
    } else {
        "function"
    });
    let arguments = match node.child_by_field_name("arguments") {
        Some(list) => named(list),
        None => fields(node, "operand"),
    };
    if let ([value], Some(target)) = (arguments.as_slice(), callee) {
        if value.kind() != "variadic_argument" && types::converts(cx, target) {
            cx.open(Kind::Cast, role, node);
            types::converted(cx, target);
            visit(cx, *value, Role::Value);
            cx.close();
            return;
        }
        // `new(f(x))`, a pointer to a value, stays the call of `new` it is.
        if cx.text(target) == "new" && types::is_type(value.kind()) {
            return types::new(cx, node, *value, role);
        }
    }
    cx.open(Kind::Call, role, node);
    let brackets = holder.child_by_field_name("type_arguments");
    match (callee, brackets) {
        // The grammar reads `handlers[i](x)` as a generic call.
        (Some(callee), Some(index)) if types::is_index(cx, index) => {
            cx.b.open(
                Kind::Index,
                Role::Callee,
                callee.start_byte(),
                index.end_byte(),
            );
            types::as_value(cx, callee, Role::Object);
            for index in named(index) {
                types::as_value(cx, index, Role::Index);
            }
            cx.close();
        }
        // It reads `f[int]()` as a call of the element `int` of `f`.
        (Some(callee), None) if types::instantiated(cx, callee).is_some() => {
            let index = types::instantiated(cx, callee);
            field(cx, callee, "operand", Role::Callee);
            index.into_iter().for_each(|t| types::converted(cx, t));
        }
        (Some(callee), _) => types::as_value(cx, callee, Role::Callee),
        (None, _) => need(cx, node, None, Role::Callee),
    }
    if let Some(types) = brackets.filter(|b| !types::is_index(cx, *b)) {
        all(cx, named(types), Role::Type);
    }
    all(cx, arguments, Role::Arg);
    cx.close();
}

/// `{…}` whose type is `kind`, when the source tells it.
fn composite(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, kind: Option<ts::Node<'_>>) {
    cx.nested(role, node, |cx| {
        cx.open(Kind::Composite, role, node);
        elements(cx, node, kind);
        cx.close();
    });
}

fn elements(cx: &mut Cx<'_>, body: ts::Node<'_>, kind: Option<ts::Node<'_>>) {
    let part = |name: &str| kind.and_then(|k| k.child_by_field_name(name));
    let of_key = part("key");
    let of_value = part("value").or(part("element"));
    // The key of a map or of an array is an expression, that of a struct a field.
    let container = of_value.is_some();
    for node in named(body) {
        if node.kind() != "keyed_element" {
            element(cx, node, Role::Child, of_value);
            continue;
        }
        let id = cx.open(Kind::Entry, Role::Child, node);
        if let Some(key) = node.child_by_field_name("key") {
            let word = named(key).first().is_some_and(|k| k.kind() == "identifier");
            if word && !container {
                let text = cx.text(key);
                cx.name(id, text);
            } else {
                element(cx, key, Role::Key, of_key);
            }
        }
        match node.child_by_field_name("value") {
            Some(value) => element(cx, value, Role::Value, of_value),
            None => need(cx, node, None, Role::Value),
        }
        cx.close();
    }
}

fn element(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, kind: Option<ts::Node<'_>>) {
    match named(node).first() {
        Some(inner) if inner.kind() == "literal_value" => composite(cx, *inner, role, kind),
        _ => visit(cx, node, role),
    }
}
