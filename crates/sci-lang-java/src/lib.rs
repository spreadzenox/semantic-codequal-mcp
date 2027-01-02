//! Java for the universal tree.
//!
//! Choices the contract leaves open:
//! - `package a.b;` is a namespace that holds the rest of the file, as in C#;
//! - an enum constant is a constant `Let`; with arguments or a body its value
//!   is the `new` that Java runs for it;
//! - `new T() { … }` is a `Call` whose `Callee` is a `Class` without a name,
//!   based on `T`;
//! - the header of a record is a `CONSTRUCTOR` function at the head of its body,
//!   or the parameters of the compact constructor when there is one; `HELD`
//!   says that the class keeps each of them;
//! - `A::b` is the `Member` it names, with `LAMBDA`; `T::new` the member `new` of `T`;
//! - an arm written `case x -> …` has the `VALUED` flag: it never runs into the
//!   next one; `yield x` is a `Break` with a value;
//! - what `throws` and `permits` list has no word and is left out.
#![forbid(unsafe_code)]

use sci_uast::{fields, flag, has_token, named, ts, Adapter, Cx, Kind, Lang, NodeId, Op, Role};

pub struct Java;

impl Adapter for Java {
    fn grammar(&self) -> ts::Language {
        tree_sitter_java::LANGUAGE.into()
    }

    fn lang(&self) -> Lang {
        Lang::Java
    }

    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>) {
        let mut opened = false;
        for child in named(root) {
            if child.kind() == "package_declaration" && !opened {
                opened = true;
                let id = cx.b.open(Kind::Class, Role::Child, child.start_byte(), root.end_byte());
                let name = named(child).into_iter().rfind(|n| !is_annotation(*n));
                let text = name.map_or(String::new(), |n| spell(cx, n));
                cx.name(id, &text);
                cx.op(id, Op::Namespace);
                decorators(cx, child);
                cx.b.open(Kind::Block, Role::Body, child.end_byte(), root.end_byte().max(child.end_byte()));
            } else {
                visit(cx, child, Role::Child);
            }
        }
        if opened {
            cx.close();
            cx.close();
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

fn of_kind<'t>(node: ts::Node<'t>, kind: &str) -> Vec<ts::Node<'t>> {
    let mut out = named(node);
    out.retain(|n| n.kind() == kind);
    out
}

fn is_annotation(node: ts::Node<'_>) -> bool {
    matches!(node.kind(), "annotation" | "marker_annotation")
}

fn is_type(kind: &str) -> bool {
    kind.ends_with("_type") || matches!(kind, "type_identifier" | "scoped_type_identifier")
}

fn label(cx: &mut Cx<'_>, id: NodeId, node: Option<ts::Node<'_>>) {
    let text = node.map_or("", |n| cx.text(n));
    cx.name(id, text);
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
        ">>>" => Op::UShr,
        "&" => Op::BitAnd,
        "|" => Op::BitOr,
        "^" => Op::BitXor,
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

// --------------------------------------------------------------------- types

/// A type as written: no annotation, no comment, a space only between two words.
fn spell(cx: &Cx<'_>, node: ts::Node<'_>) -> String {
    let mut out = String::new();
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        if is_annotation(node) || node.kind().contains("comment") {
            continue;
        }
        if node.child_count() == 0 {
            let text = cx.text(node);
            let words = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '?');
            if words(out.chars().next_back()) && words(text.chars().next()) {
                out.push(' ');
            }
            out.push_str(text);
            continue;
        }
        let mut cursor = node.walk();
        let from = stack.len();
        stack.extend(node.children(&mut cursor));
        stack[from..].reverse();
    }
    out
}

fn inferred(cx: &Cx<'_>, node: ts::Node<'_>) -> bool {
    node.kind() == "type_identifier" && cx.text(node) == "var"
}

/// A written type, `more` being the brackets that follow the name: `int x[]`.
/// `var` is no type: it asks for inference.
fn written(cx: &mut Cx<'_>, node: ts::Node<'_>, more: &str, role: Role) {
    if inferred(cx, node) {
        return;
    }
    cx.nested(role, node, |cx| {
        let id = cx.open(Kind::Type, role, node);
        let spelled = spell(cx, node) + more;
        cx.name(id, &spelled);
        if more.is_empty() {
            for part in type_parts(node) {
                written(cx, part, "", Role::Child);
            }
        } else {
            written(cx, node, &more[2..], Role::Child);
        }
        cx.close();
    });
}

/// The types a type is made of.
fn type_parts(node: ts::Node<'_>) -> Vec<ts::Node<'_>> {
    match node.kind() {
        "generic_type" | "scoped_type_identifier" => {
            let (lists, others): (Vec<_>, Vec<_>) = named(node).into_iter().partition(|n| n.kind() == "type_arguments");
            let around = others.into_iter().filter(|n| matches!(n.kind(), "generic_type" | "scoped_type_identifier"));
            around.flat_map(type_parts).chain(lists.into_iter().flat_map(named)).collect()
        }
        "array_type" => fields(node, "element"),
        "annotated_type" | "wildcard" => {
            let mut parts = named(node);
            parts.retain(|n| is_type(n.kind()));
            if node.kind() == "annotated_type" {
                parts.into_iter().flat_map(type_parts).collect()
            } else {
                parts
            }
        }
        _ => Vec::new(),
    }
}

/// `[]` for each pair of brackets behind the name.
fn brackets(cx: &Cx<'_>, node: ts::Node<'_>) -> String {
    let after = fields(node, "dimensions");
    let count: usize = after.iter().filter(|n| n.kind() == "dimensions").map(|n| cx.text(*n).matches('[').count()).sum();
    "[]".repeat(count)
}

/// A type where a value names it: `new a.B<C>()`, `B::new`.
fn type_name(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let parts = named(node);
    let last = |kinds: &[&str]| parts.iter().rfind(|n| kinds.contains(&n.kind())).copied();
    match node.kind() {
        "generic_type" | "annotated_type" => {
            match parts.iter().find(|n| is_type(n.kind())) {
                Some(inner) => type_name(cx, *inner, role),
                None => visit(cx, node, role),
            };
        }
        "scoped_type_identifier" => {
            let id = cx.open(Kind::Member, role, node);
            let name = last(&["type_identifier"]);
            label(cx, id, name);
            if let Some(scope) = parts.iter().find(|n| is_type(n.kind()) && Some(**n) != name) {
                type_name(cx, *scope, Role::Object);
            }
            cx.close();
        }
        _ => {
            let text = spell(cx, node);
            cx.leaf(Kind::Name, role, node, &text);
        }
    }
}

/// `<A, B>` written where a method or a class is used.
fn type_arguments(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let holder = match node.kind() {
        "generic_type" | "scoped_type_identifier" | "annotated_type" => return all_types(cx, type_parts(node)),
        _ => node,
    };
    for list in of_kind(holder, "type_arguments") {
        all_types(cx, named(list));
    }
}

fn all_types(cx: &mut Cx<'_>, types: Vec<ts::Node<'_>>) {
    for ty in types {
        written(cx, ty, "", Role::Type);
    }
}

// -------------------------------------------------------------- declarations

/// The annotations of a declaration, in `modifiers` or before it.
fn decorators(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let holders = of_kind(node, "modifiers").into_iter().chain([node]);
    for annotation in holders.flat_map(named).filter(|n| is_annotation(*n)) {
        visit(cx, annotation, Role::Decorator);
    }
}

fn flags(node: ts::Node<'_>) -> u16 {
    let mut out = 0;
    for modifiers in of_kind(node, "modifiers") {
        for (word, flag) in [("static", flag::STATIC), ("private", flag::PRIVATE), ("final", flag::VALUED)] {
            if has_token(modifiers, word) {
                out |= flag;
            }
        }
    }
    out
}

fn type_params(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    for param in fields(node, "type_parameters").into_iter().flat_map(|list| of_kind(list, "type_parameter")) {
        let id = cx.open(Kind::Type, Role::TypeParam, param);
        label(cx, id, of_kind(param, "type_identifier").first().copied());
        for bound in of_kind(param, "type_bound").into_iter().flat_map(named) {
            written(cx, bound, "", Role::Child);
        }
        cx.close();
    }
}

fn class(cx: &mut Cx<'_>, node: ts::Node<'_>, op: Op, role: Role) {
    let id = cx.open(Kind::Class, role, node);
    let name = node.child_by_field_name("name");
    label(cx, id, name);
    cx.op(id, op);
    cx.flag(id, flags(node) & !flag::VALUED);
    decorators(cx, node);
    type_params(cx, node);
    let bases = named(node).into_iter().filter(|n| matches!(n.kind(), "superclass" | "super_interfaces" | "extends_interfaces"));
    for base in bases.flat_map(named) {
        for ty in if base.kind() == "type_list" { named(base) } else { vec![base] } {
            written(cx, ty, "", Role::Base);
        }
    }
    let Some(body) = node.child_by_field_name("body") else {
        return cx.close();
    };
    cx.open(Kind::Block, Role::Body, body);
    let header = node.child_by_field_name("parameters").filter(|_| op == Op::Record);
    let compact = |n: &ts::Node<'_>| n.kind() == "compact_constructor_declaration";
    if let Some(list) = header.filter(|_| !named(body).iter().any(compact)) {
        let id = cx.open(Kind::Function, Role::Child, list);
        label(cx, id, name);
        cx.flag(id, flag::METHOD | flag::CONSTRUCTOR | flag::DECLARATION);
        params(cx, list, flag::HELD);
        cx.close();
    }
    for member in named(body) {
        match member.kind() {
            "compact_constructor_declaration" => {
                let id = cx.open(Kind::Function, Role::Child, member);
                label(cx, id, member.child_by_field_name("name"));
                cx.flag(id, flag::METHOD | flag::CONSTRUCTOR | flags(member));
                decorators(cx, member);
                if let Some(list) = header {
                    params(cx, list, flag::HELD);
                }
                field(cx, member, "body", Role::Body);
                cx.close();
            }
            "enum_constant" => constant(cx, member, name),
            "enum_body_declarations" => all(cx, named(member), Role::Child),
            _ => visit(cx, member, Role::Child),
        }
    }
    cx.close();
    cx.close();
}

/// `RED(1) { … }`
fn constant(cx: &mut Cx<'_>, node: ts::Node<'_>, owner: Option<ts::Node<'_>>) {
    let id = cx.open(Kind::Let, Role::Child, node);
    cx.flag(id, flag::STATIC | flag::VALUED);
    decorators(cx, node);
    field(cx, node, "name", Role::Target);
    let (list, body) = (node.child_by_field_name("arguments"), node.child_by_field_name("body"));
    if list.is_some() || body.is_some() {
        let id = cx.open(Kind::Call, Role::Value, node);
        cx.flag(id, flag::NEW);
        let text = owner.map_or("", |n| cx.text(n)).to_owned();
        match body {
            Some(body) => {
                unnamed(cx, body, |cx| {
                    cx.leaf(Kind::Type, Role::Base, body, &text);
                });
            }
            None => {
                cx.leaf(Kind::Name, Role::Callee, node, &text);
            }
        }
        arguments(cx, list);
        cx.close();
    }
    cx.close();
}

/// The class behind `new T() { … }`.
fn unnamed(cx: &mut Cx<'_>, body: ts::Node<'_>, base: impl FnOnce(&mut Cx<'_>)) {
    let id = cx.open(Kind::Class, Role::Callee, body);
    cx.name(id, "");
    cx.op(id, Op::Struct);
    base(cx);
    visit(cx, body, Role::Body);
    cx.close();
}

fn params(cx: &mut Cx<'_>, list: ts::Node<'_>, held: u16) {
    match list.kind() {
        "identifier" => param(cx, list, held),
        // A broken list holds other things.
        _ => {
            let own = |n: &ts::Node<'_>| matches!(n.kind(), "formal_parameter" | "spread_parameter" | "identifier");
            named(list).into_iter().filter(own).for_each(|p| param(cx, p, held));
        }
    }
}

fn param(cx: &mut Cx<'_>, node: ts::Node<'_>, held: u16) {
    let id = cx.open(Kind::Param, Role::Param, node);
    let variable = of_kind(node, "variable_declarator").first().copied();
    let holder = variable.unwrap_or(node);
    label(cx, id, holder.child_by_field_name("name").or((node.kind() == "identifier").then_some(node)));
    cx.flag(id, held);
    decorators(cx, node);
    let ty = node.child_by_field_name("type").or_else(|| named(node).into_iter().find(|n| is_type(n.kind())));
    if node.kind() == "spread_parameter" {
        cx.flag(id, flag::VARIADIC);
    }
    if let Some(ty) = ty {
        let more = brackets(cx, holder);
        written(cx, ty, &more, Role::Type);
    }
    cx.close();
}

/// Methods and constructors, and the elements of an annotation.
fn define(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Function, role, node);
    label(cx, id, node.child_by_field_name("name"));
    cx.flag(id, flag::METHOD | flags(node) & !flag::VALUED);
    if node.kind() == "constructor_declaration" {
        cx.flag(id, flag::CONSTRUCTOR);
    }
    decorators(cx, node);
    type_params(cx, node);
    if let Some(list) = node.child_by_field_name("parameters") {
        params(cx, list, 0);
    }
    if let Some(ty) = node.child_by_field_name("type") {
        let more = brackets(cx, node);
        written(cx, ty, &more, Role::Type);
    }
    match node.child_by_field_name("body") {
        Some(body) => visit(cx, body, Role::Body),
        // The declarations of a library show no body, even where there is one.
        None if of_kind(node, "modifiers").iter().any(|m| has_token(*m, "default")) => {}
        None => cx.flag(id, flag::DECLARATION),
    }
    // `int size() default 3;`
    if let Some(value) = node.child_by_field_name("value") {
        cx.open(Kind::Block, Role::Body, value);
        cx.open(Kind::Return, Role::Child, value);
        visit(cx, value, Role::Value);
        cx.close();
        cx.close();
    }
    cx.close();
}

/// `int a = 1, b[];`: one `Let` per variable, the type on each.
fn variables(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let fixed = if node.kind() == "constant_declaration" { flag::STATIC | flag::VALUED } else { 0 };
    let ty = node.child_by_field_name("type");
    for (i, variable) in of_kind(node, "variable_declarator").into_iter().enumerate() {
        let id = cx.open(Kind::Let, role, variable);
        cx.flag(id, flags(node) | fixed);
        if i == 0 {
            decorators(cx, node);
        }
        field(cx, variable, "name", Role::Target);
        if let Some(ty) = ty {
            let more = brackets(cx, variable);
            written(cx, ty, &more, Role::Type);
        }
        field(cx, variable, "value", Role::Value);
        cx.close();
    }
}

fn import(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Import, role, node);
    if has_token(node, "static") {
        cx.flag(id, flag::STATIC);
    }
    let parts = named(node);
    let path = parts.first().map_or(String::new(), |n| spell(cx, *n));
    let star = parts.iter().any(|n| n.kind() == "asterisk");
    let (module, name) = match path.rsplit_once('.') {
        _ if star => (path.as_str(), "*"),
        Some((module, name)) => (module, name),
        None => ("", path.as_str()),
    };
    cx.name(id, module);
    cx.leaf(Kind::ImportName, Role::Child, *parts.last().unwrap_or(&node), name);
    cx.close();
}

fn annotation(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Decorator, role, node);
    if let Some(name) = node.child_by_field_name("name") {
        let spelled = spell(cx, name);
        cx.name(id, &spelled);
        visit(cx, name, Role::Callee);
    }
    if let Some(list) = node.child_by_field_name("arguments") {
        all(cx, named(list), Role::Arg);
    }
    cx.close();
}

// ---------------------------------------------------------------- statements

/// A statement as a body: always a `Block`.
fn suite(cx: &mut Cx<'_>, node: ts::Node<'_>, name: &str, role: Role) {
    match node.child_by_field_name(name).filter(|n| n.is_named()) {
        Some(body) => block(cx, body, role),
        // `while (x);`
        None => {
            cx.b.open(Kind::Block, role, node.end_byte(), node.end_byte());
            cx.close();
        }
    }
}

fn block(cx: &mut Cx<'_>, body: ts::Node<'_>, role: Role) {
    if body.kind() == "block" {
        visit(cx, body, role);
    } else {
        cx.open(Kind::Block, role, body);
        visit(cx, body, Role::Child);
        cx.close();
    }
}

fn assign(cx: &mut Cx<'_>, node: ts::Node<'_>, op: Op, role: Role) -> NodeId {
    let id = cx.open(Kind::Assign, role, node);
    cx.op(id, op);
    // Read for its value.
    if !matches!(role, Role::Child | Role::Init | Role::Step) {
        cx.flag(id, flag::VALUED);
    }
    id
}

fn arms(cx: &mut Cx<'_>, node: ts::Node<'_>, valued: bool) {
    let mut parts = named(node);
    let split = parts.iter().position(|n| n.kind() != "switch_label").unwrap_or(parts.len());
    let rest = parts.split_off(split);
    let id = cx.open(Kind::Case, Role::Case, node);
    let arrow = node.kind() == "switch_rule";
    if arrow {
        cx.flag(id, flag::VALUED);
    }
    for label in &parts {
        if has_token(*label, "default") || label.child(0).is_some_and(|n| n.kind() == "default") {
            cx.flag(id, flag::DEFAULT);
        }
        for pattern in named(*label) {
            if pattern.kind() == "guard" {
                all(cx, named(pattern), Role::Guard);
            } else {
                visit(cx, pattern, Role::Pattern);
            }
        }
    }
    match rest.as_slice() {
        [only] if arrow && valued && only.kind() == "expression_statement" => all(cx, named(*only), Role::Body),
        [only] if arrow => block(cx, *only, Role::Body),
        _ => {
            let start = rest.first().map_or(node.end_byte(), |n| n.start_byte());
            cx.b.open(Kind::Block, Role::Body, start, node.end_byte());
            all(cx, rest, Role::Child);
            cx.close();
        }
    }
    cx.close();
}

fn catches(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    for clause in of_kind(node, "catch_clause") {
        visit(cx, clause, Role::Catch);
    }
    for last in of_kind(node, "finally_clause") {
        all(cx, of_kind(last, "block"), Role::Finally);
    }
}

/// `try (R r = f()) { … }`
fn resources(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::With, role, node);
    cx.op(id, Op::Using);
    for resource in fields(node, "resources").into_iter().flat_map(|r| of_kind(r, "resource")) {
        cx.open(Kind::Item, Role::Item, resource);
        if let Some(ty) = resource.child_by_field_name("type") {
            written(cx, ty, "", Role::Type);
            field(cx, resource, "value", Role::Value);
            field(cx, resource, "name", Role::Target);
        } else {
            all(cx, named(resource), Role::Value);
        }
        cx.close();
    }
    suite(cx, node, "body", Role::Body);
    cx.close();
}

// --------------------------------------------------------------- expressions

fn arguments(cx: &mut Cx<'_>, list: Option<ts::Node<'_>>) {
    all(cx, list.map(named).unwrap_or_default(), Role::Arg);
}

/// `A.super.f()`: the object, then the `super` that has no field of its own.
fn object(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let object = node.child_by_field_name("object");
    match of_kind(node, "super").into_iter().find(|n| Some(*n) != object) {
        Some(above) => {
            let id = cx.b.open(Kind::Member, Role::Object, node.start_byte(), above.end_byte());
            cx.name(id, "super");
            field(cx, node, "object", Role::Object);
            cx.close();
        }
        None => field(cx, node, "object", Role::Object),
    }
}

fn creation(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Call, role, node);
    cx.flag(id, flag::NEW);
    let ty = node.child_by_field_name("type");
    let outer = node.child(0).filter(|n| n.is_named());
    match (of_kind(node, "class_body").first(), ty) {
        (Some(body), Some(ty)) => unnamed(cx, *body, |cx| written(cx, ty, "", Role::Base)),
        // `outer.new Inner()`
        (None, Some(ty)) if outer.is_some() => {
            let id = cx.open(Kind::Member, Role::Callee, ty);
            let text = spell(cx, ty);
            cx.name(id, text.split('<').next().unwrap_or(""));
            all(cx, outer.into_iter().collect(), Role::Object);
            cx.close();
        }
        (None, Some(ty)) => type_name(cx, ty, Role::Callee),
        (_, None) => {}
    }
    if let Some(ty) = ty {
        type_arguments(cx, ty);
    }
    arguments(cx, node.child_by_field_name("arguments"));
    cx.close();
}

/// `new int[n]` is a call, `new int[] { 1, 2 }` a list of values.
fn array(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let Some(ty) = node.child_by_field_name("type") else {
        return cx.opaque(role, node, |_| {});
    };
    let sizes = of_kind(node, "dimensions_expr");
    let more = "[]".repeat(sizes.len()) + &brackets(cx, node);
    if let Some(values) = node.child_by_field_name("value") {
        cx.open(Kind::Composite, role, node);
        written(cx, ty, &more, Role::Type);
        all(cx, named(values), Role::Child);
        return cx.close();
    }
    let id = cx.open(Kind::Call, role, node);
    cx.flag(id, flag::NEW);
    let spelled = spell(cx, ty) + &more;
    cx.leaf(Kind::Name, Role::Callee, ty, &spelled);
    for size in sizes.into_iter().flat_map(named).filter(|n| !is_annotation(*n)) {
        visit(cx, size, Role::Arg);
    }
    cx.close();
}

/// `A::b`, `int[]::new`
fn reference(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Member, role, node);
    let parts = named(node);
    let object = parts.first().copied();
    let name = parts.iter().rfind(|n| n.kind() == "identifier" && Some(**n) != object).copied();
    let text = name.map_or("new", |n| cx.text(n));
    cx.name(id, text);
    cx.flag(id, flag::LAMBDA);
    match object {
        Some(ty) if matches!(ty.kind(), "generic_type" | "array_type") => written(cx, ty, "", Role::Object),
        Some(ty) if is_type(ty.kind()) => type_name(cx, ty, Role::Object),
        Some(value) => visit(cx, value, Role::Object),
        None => {}
    }
    type_arguments(cx, node);
    cx.close();
}

/// What is matched, then the name it binds.
fn bound(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let parts = named(node);
    let ty = parts.iter().find(|n| is_type(n.kind())).copied();
    let name = parts.iter().rfind(|n| n.kind() == "identifier").copied();
    match (ty.filter(|t| !inferred(cx, *t)), name) {
        (Some(ty), Some(name)) => {
            cx.open(Kind::Item, role, node);
            written(cx, ty, "", Role::Value);
            visit(cx, name, Role::Target);
            cx.close();
        }
        (_, Some(name)) => visit(cx, name, role),
        (Some(ty), None) => written(cx, ty, "", role),
        // `_`
        (None, None) => {
            cx.leaf(Kind::Name, role, node, "_");
        }
    }
}

fn text(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let holes = of_kind(node, "string_interpolation");
    if holes.is_empty() {
        cx.literal(role, node, Op::Str);
        return;
    }
    let id = cx.open(Kind::Template, role, node);
    label(cx, id, Some(node));
    all(cx, holes.into_iter().flat_map(named).collect(), Role::Part);
    cx.close();
}

// ------------------------------------------------------------------ dispatch

fn dispatch(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let one = |cx: &mut Cx<'_>, kind: Kind, each: Role| {
        let id = cx.open(kind, role, node);
        all(cx, named(node), each);
        cx.close();
        id
    };
    match node.kind() {
        // Transparent wrappers, and loose pieces of a broken file.
        "expression_statement" | "parenthesized_expression" | "pattern" | "argument_list" | "annotation_argument_list"
        | "enum_body_declarations" | "finally_clause" | "string_interpolation" | "guard" | "type_list" | "super_interfaces"
        | "superclass" | "extends_interfaces" | "type_arguments" | "type_parameters" | "type_parameter" | "type_bound"
        | "switch_label" | "resource_specification" | "resource" | "catch_formal_parameter" | "catch_type" | "module_body"
        | "variable_declarator" | "dimensions_expr" | "formal_parameters" | "inferred_parameters" | "formal_parameter"
        | "spread_parameter" => all(cx, named(node), role),
        "modifiers" | "throws" | "permits" | "dimensions" | "asterisk" | "receiver_parameter" | "requires_modifier"
        | "exports_module_directive" | "opens_module_directive" | "uses_module_directive" | "provides_module_directive"
        | "escape_sequence" | "string_fragment" | "multiline_string_fragment" => {}
        "block" | "class_body" | "interface_body" | "enum_body" | "annotation_type_body" | "constructor_body" | "switch_block" => {
            one(cx, Kind::Block, Role::Child);
        }

        // Declarations.
        "import_declaration" => import(cx, node, role),
        "package_declaration" => {}
        "module_declaration" => {
            let id = cx.open(Kind::Class, role, node);
            let name = node.child_by_field_name("name").map_or(String::new(), |n| spell(cx, n));
            cx.name(id, &name);
            cx.op(id, Op::Namespace);
            decorators(cx, node);
            if let Some(body) = node.child_by_field_name("body") {
                cx.open(Kind::Block, Role::Body, body);
                all(cx, named(body), Role::Child);
                cx.close();
            }
            cx.close();
        }
        "requires_module_directive" => {
            let id = cx.open(Kind::Import, role, node);
            label(cx, id, node.child_by_field_name("module"));
            cx.close();
        }
        "class_declaration" => class(cx, node, Op::Struct, role),
        "interface_declaration" | "annotation_type_declaration" => class(cx, node, Op::Interface, role),
        "enum_declaration" => class(cx, node, Op::Enum, role),
        "record_declaration" => class(cx, node, Op::Record, role),
        "enum_constant" => constant(cx, node, None),
        "method_declaration" | "constructor_declaration" | "compact_constructor_declaration" | "annotation_type_element_declaration" => {
            define(cx, node, role)
        }
        "static_initializer" => {
            let id = cx.open(Kind::Block, role, node);
            cx.flag(id, flag::STATIC);
            all(cx, of_kind(node, "block").into_iter().flat_map(named).collect(), Role::Child);
            cx.close();
        }
        "field_declaration" | "constant_declaration" | "local_variable_declaration" => variables(cx, node, role),
        "annotation" | "marker_annotation" => annotation(cx, node, role),
        "element_value_pair" => {
            let id = cx.open(Kind::NamedArg, role, node);
            label(cx, id, node.child_by_field_name("key"));
            field(cx, node, "value", Role::Value);
            cx.close();
        }

        // Control.
        "if_statement" => {
            cx.open(Kind::If, role, node);
            field(cx, node, "condition", Role::Cond);
            suite(cx, node, "consequence", Role::Then);
            match node.child_by_field_name("alternative") {
                Some(other) if other.kind() == "if_statement" => visit(cx, other, Role::Else),
                Some(_) => suite(cx, node, "alternative", Role::Else),
                None => {}
            }
            cx.close();
        }
        "ternary_expression" => {
            let id = cx.open(Kind::If, role, node);
            cx.flag(id, flag::VALUED);
            field(cx, node, "condition", Role::Cond);
            field(cx, node, "consequence", Role::Then);
            field(cx, node, "alternative", Role::Else);
            cx.close();
        }
        "while_statement" | "do_statement" => {
            let id = cx.open(Kind::Loop, role, node);
            cx.op(id, if node.kind() == "do_statement" { Op::DoWhile } else { Op::While });
            field(cx, node, "condition", Role::Cond);
            suite(cx, node, "body", Role::Body);
            cx.close();
        }
        "for_statement" => {
            let id = cx.open(Kind::Loop, role, node);
            cx.op(id, Op::ForC);
            for (name, role) in [("init", Role::Init), ("condition", Role::Cond), ("update", Role::Step)] {
                all(cx, fields(node, name), role);
            }
            suite(cx, node, "body", Role::Body);
            cx.close();
        }
        "enhanced_for_statement" => {
            let id = cx.open(Kind::Loop, role, node);
            cx.op(id, Op::ForEach);
            if let Some(ty) = node.child_by_field_name("type") {
                let more = brackets(cx, node);
                written(cx, ty, &more, Role::Type);
            }
            field(cx, node, "name", Role::Target);
            field(cx, node, "value", Role::Iter);
            suite(cx, node, "body", Role::Body);
            cx.close();
        }
        "break_statement" | "continue_statement" => {
            let leave = node.kind() == "break_statement";
            let id = cx.open(if leave { Kind::Break } else { Kind::Continue }, role, node);
            if let Some(name) = named(node).first() {
                label(cx, id, Some(*name));
            }
            cx.close();
        }
        "yield_statement" => {
            one(cx, Kind::Break, Role::Value);
        }
        "return_statement" => {
            one(cx, Kind::Return, Role::Value);
        }
        "throw_statement" => {
            one(cx, Kind::Throw, Role::Value);
        }
        "assert_statement" => {
            cx.open(Kind::Assert, role, node);
            for (part, role) in named(node).into_iter().zip([Role::Cond, Role::Value]) {
                visit(cx, part, role);
            }
            cx.close();
        }
        "labeled_statement" => {
            let id = cx.open(Kind::Label, role, node);
            let inner = named(node);
            label(cx, id, inner.first().copied());
            for body in inner.into_iter().skip(1) {
                block(cx, body, Role::Body);
            }
            cx.close();
        }
        "synchronized_statement" => {
            let id = cx.open(Kind::With, role, node);
            cx.op(id, Op::Lock);
            for value in of_kind(node, "parenthesized_expression") {
                cx.open(Kind::Item, Role::Item, value);
                visit(cx, value, Role::Value);
                cx.close();
            }
            suite(cx, node, "body", Role::Body);
            cx.close();
        }
        "try_statement" => {
            cx.open(Kind::Try, role, node);
            suite(cx, node, "body", Role::Body);
            catches(cx, node);
            cx.close();
        }
        "try_with_resources_statement" => {
            if of_kind(node, "catch_clause").is_empty() && of_kind(node, "finally_clause").is_empty() {
                return resources(cx, node, role);
            }
            cx.open(Kind::Try, role, node);
            cx.open(Kind::Block, Role::Body, node);
            resources(cx, node, Role::Child);
            cx.close();
            catches(cx, node);
            cx.close();
        }
        "catch_clause" => {
            cx.open(Kind::Catch, role, node);
            for caught in of_kind(node, "catch_formal_parameter") {
                all_types(cx, of_kind(caught, "catch_type").into_iter().flat_map(named).collect());
                field(cx, caught, "name", Role::Target);
            }
            suite(cx, node, "body", Role::Body);
            cx.close();
        }
        "switch_expression" => {
            let id = cx.open(Kind::Switch, role, node);
            let valued = role != Role::Child;
            if valued {
                cx.flag(id, flag::VALUED);
            }
            field(cx, node, "condition", Role::Subject);
            for arm in node.child_by_field_name("body").map(named).unwrap_or_default() {
                if matches!(arm.kind(), "switch_rule" | "switch_block_statement_group") {
                    cx.nested(Role::Case, arm, |cx| arms(cx, arm, valued));
                }
            }
            cx.close();
        }
        "switch_rule" | "switch_block_statement_group" => all(cx, named(node), role),

        // Names and access.
        "identifier" => {
            let text = cx.text(node);
            cx.leaf(Kind::Name, role, node, text);
        }
        "underscore_pattern" => {
            cx.leaf(Kind::Name, role, node, "_");
        }
        "this" => {
            one(cx, Kind::This, Role::Child);
        }
        "super" => {
            one(cx, Kind::Super, Role::Child);
        }
        "field_access" | "scoped_identifier" => {
            let id = cx.open(Kind::Member, role, node);
            label(cx, id, node.child_by_field_name("field").or(node.child_by_field_name("name")));
            field(cx, node, "scope", Role::Object);
            object(cx, node);
            cx.close();
        }
        "array_access" => {
            cx.open(Kind::Index, role, node);
            field(cx, node, "array", Role::Object);
            field(cx, node, "index", Role::Index);
            cx.close();
        }
        "method_reference" => reference(cx, node, role),

        // Calls.
        "method_invocation" => {
            cx.open(Kind::Call, role, node);
            match (node.child_by_field_name("name"), node.child_by_field_name("object")) {
                (Some(name), Some(_)) => {
                    let id = cx.b.open(Kind::Member, Role::Callee, node.start_byte(), name.end_byte());
                    label(cx, id, Some(name));
                    object(cx, node);
                    cx.close();
                }
                (Some(name), None) => visit(cx, name, Role::Callee),
                (None, _) => {}
            }
            type_arguments(cx, node);
            arguments(cx, node.child_by_field_name("arguments"));
            cx.close();
        }
        "explicit_constructor_invocation" => {
            cx.open(Kind::Call, role, node);
            field(cx, node, "constructor", Role::Callee);
            type_arguments(cx, node);
            arguments(cx, node.child_by_field_name("arguments"));
            cx.close();
        }
        "object_creation_expression" => creation(cx, node, role),
        "array_creation_expression" => array(cx, node, role),
        "array_initializer" | "element_value_array_initializer" => {
            one(cx, Kind::List, Role::Child);
        }
        "template_expression" => {
            cx.open(Kind::Call, role, node);
            field(cx, node, "template_processor", Role::Callee);
            field(cx, node, "template_argument", Role::Arg);
            cx.close();
        }
        "lambda_expression" => {
            let id = cx.open(Kind::Function, role, node);
            cx.flag(id, flag::LAMBDA);
            if let Some(list) = node.child_by_field_name("parameters") {
                params(cx, list, 0);
            }
            match node.child_by_field_name("body") {
                Some(body) if body.kind() == "block" => visit(cx, body, Role::Body),
                Some(value) => {
                    cx.open(Kind::Block, Role::Body, value);
                    cx.open(Kind::Return, Role::Child, value);
                    visit(cx, value, Role::Value);
                    cx.close();
                    cx.close();
                }
                None => {}
            }
            cx.close();
        }

        // Operators.
        "assignment_expression" => {
            let sign = node.child_by_field_name("operator").map_or("=", |o| o.kind());
            assign(cx, node, operator(sign.trim_end_matches('=')), role);
            field(cx, node, "left", Role::Target);
            field(cx, node, "right", Role::Value);
            cx.close();
        }
        "update_expression" => {
            assign(cx, node, if has_token(node, "--") { Op::Sub } else { Op::Add }, role);
            all(cx, named(node), Role::Target);
            let one = cx.leaf(Kind::Literal, Role::Value, node, "1");
            cx.op(one, Op::Int);
            cx.close();
        }
        "binary_expression" => {
            let id = cx.open(Kind::Binary, role, node);
            cx.op(id, operator(node.child_by_field_name("operator").map_or("", |o| o.kind())));
            field(cx, node, "left", Role::Left);
            field(cx, node, "right", Role::Right);
            cx.close();
        }
        "unary_expression" => {
            let id = cx.open(Kind::Unary, role, node);
            let op = match node.child_by_field_name("operator").map_or("", |o| o.kind()) {
                "!" => Op::Not,
                "-" => Op::Neg,
                "~" => Op::BitNot,
                _ => Op::Pos,
            };
            cx.op(id, op);
            field(cx, node, "operand", Role::Value);
            cx.close();
        }
        "cast_expression" => {
            cx.open(Kind::Cast, role, node);
            all_types(cx, fields(node, "type"));
            field(cx, node, "value", Role::Value);
            cx.close();
        }
        "instanceof_expression" => {
            let id = cx.open(Kind::Binary, role, node);
            cx.op(id, Op::InstanceOf);
            field(cx, node, "left", Role::Left);
            let (ty, name) = (node.child_by_field_name("right"), node.child_by_field_name("name"));
            match (ty, name) {
                (Some(ty), Some(name)) => {
                    cx.b.open(Kind::Item, Role::Right, ty.start_byte(), name.end_byte());
                    written(cx, ty, "", Role::Value);
                    visit(cx, name, Role::Target);
                    cx.close();
                }
                (Some(ty), None) => written(cx, ty, "", Role::Right),
                (None, _) => field(cx, node, "pattern", Role::Right),
            }
            cx.close();
        }
        "class_literal" => {
            let id = cx.open(Kind::Unary, role, node);
            cx.op(id, Op::TypeOf);
            for ty in named(node) {
                written(cx, ty, "", Role::Value);
            }
            cx.close();
        }

        // Patterns.
        "type_pattern" | "record_pattern_component" => bound(cx, node, role),
        "record_pattern" => {
            cx.open(Kind::Composite, role, node);
            for part in named(node) {
                match part.kind() {
                    "record_pattern_body" => all(cx, named(part), Role::Child),
                    _ => written(cx, part, "", Role::Type),
                }
            }
            cx.close();
        }
        "record_pattern_body" => {
            one(cx, Kind::Tuple, Role::Child);
        }

        // Literals.
        "decimal_integer_literal" | "hex_integer_literal" | "octal_integer_literal" | "binary_integer_literal" => {
            cx.literal(role, node, Op::Int);
        }
        "decimal_floating_point_literal" | "hex_floating_point_literal" => {
            cx.literal(role, node, Op::Float);
        }
        "string_literal" => text(cx, node, role),
        "character_literal" => {
            cx.literal(role, node, Op::Char);
        }
        "true" | "false" => {
            cx.literal(role, node, Op::Bool);
        }
        "null_literal" => {
            cx.literal(role, node, Op::Null);
        }

        kind if is_type(kind) || kind == "wildcard" => written(cx, node, "", role),
        _ => cx.opaque(role, node, |cx| all(cx, named(node), Role::Child)),
    }
}
