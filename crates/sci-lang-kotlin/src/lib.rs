//! Kotlin for the universal tree.
//!
//! Choices the contract leaves open:
//! - `package a.b` is a namespace that holds the rest of the file, as in Java;
//! - the header of a class is a `CONSTRUCTOR` function at the head of its body:
//!   `HELD` marks its `val` and `var`, and its body calls the class above;
//! - `object A` is a class with `STATIC`; a companion without a name is `Companion`;
//! - `object : A() { … }` is a `Call` whose `Callee` is a `Class` without a name;
//! - a property is a `Let`, then one `ACCESSOR` function named like it for `get`
//!   and one for `set`; one that extends a type has only these;
//! - `by x` is `Deref` of `x`: what is read there is read in `x`;
//! - `{ it + 1 }` has the parameter that it names, `it`;
//! - `return` inside a lambda leaves the function around it: its name is `^`,
//!   and that of `return@f` is `f`;
//! - `this@A` and `super<A>` are the members `this` and `super` of `A`;
//! - what `where` says of a type parameter is one more of its bounds.
#![forbid(unsafe_code)]

use sci_uast::{flag, fuel, has_token, named, ts, Adapter, Cx, Kind, Lang, NodeId, Op, Role, Tree};
use std::cell::Cell;

mod easier;

pub struct Kotlin;

thread_local! {
    /// Is what is being read right inside a lambda?
    static LAMBDA: Cell<bool> = const { Cell::new(false) };
}

impl Kotlin {
    fn shown(&self, source: &str, code: &str) -> Tree {
        let mut tree = self.read_as(source, code);
        // `@[` starts on the blank before it.
        for node in tree.nodes.iter_mut().filter(|n| matches!(n.kind, Kind::Class | Kind::Function | Kind::Let) && n.start < n.end) {
            let blank = source.as_bytes()[node.start as usize].is_ascii_whitespace();
            node.start += u32::from(blank && source.as_bytes()[node.start as usize + 1] == b'@');
        }
        tree
    }
}

impl Adapter for Kotlin {
    fn grammar(&self) -> ts::Language {
        tree_sitter_kotlin_ng::LANGUAGE.into()
    }

    fn lang(&self) -> Lang {
        Lang::Kotlin
    }

    fn read(&self, source: &str) -> Tree {
        let plain = easier::generic_calls(source);
        let code = easier::declarations(&plain);
        let mut best = self.shown(source, &code);
        for other in [easier::easier(&code), easier::easier(&plain)] {
            if best.unread.is_empty() {
                break;
            }
            let bytes = |t: &Tree| (t.coverage().unread_bytes, t.unread.len());
            let again = self.shown(source, &other);
            if bytes(&again) < bytes(&best) {
                best = again;
            }
        }
        best
    }

    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>) {
        LAMBDA.set(false);
        let children = named(root);
        let package = children.iter().position(|n| n.kind() == "package_header");
        let (before, rest) = children.split_at(package.unwrap_or(0));
        let opened = package.and_then(|_| rest.first()).copied();
        if let Some(header) = opened {
            let id = cx.b.open(Kind::Class, Role::Child, header.start_byte(), root.end_byte());
            let text = child(header, "qualified_identifier").map_or(String::new(), |n| cx.spelled(n));
            cx.name(id, &text);
            cx.op(id, Op::Namespace);
            for node in before.iter().filter(|n| n.kind() == "file_annotation") {
                decorator(cx, *node, Role::Decorator);
            }
            cx.b.open(Kind::Block, Role::Body, header.end_byte(), root.end_byte().max(header.end_byte()));
        }
        for node in before.iter().filter(|n| opened.is_none() || n.kind() != "file_annotation") {
            visit(cx, *node, Role::Child);
        }
        for node in rest.iter().skip(usize::from(opened.is_some())) {
            visit(cx, *node, Role::Child);
        }
        if opened.is_some() {
            cx.close();
            cx.close();
        }
    }
}

/// A statement where the role is `Child`, a value elsewhere.
fn visit(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.nested(role, node, |cx| dispatch(cx, node, role, role != Role::Child));
}

fn value(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.nested(role, node, |cx| dispatch(cx, node, role, true));
}

fn all(cx: &mut Cx<'_>, nodes: Vec<ts::Node<'_>>, role: Role) {
    for node in nodes {
        visit(cx, node, role);
    }
}

/// A child the contract requires: a hole in a broken file is `Unread`.
fn must(cx: &mut Cx<'_>, node: ts::Node<'_>, found: Option<ts::Node<'_>>, role: Role) {
    match found {
        Some(child) => value(cx, child, role),
        None => {
            cx.open(Kind::Unread, role, node);
            cx.close();
        }
    }
}

fn child<'t>(node: ts::Node<'t>, kind: &str) -> Option<ts::Node<'t>> {
    named(node).into_iter().find(|n| n.kind() == kind)
}

fn of_kind<'t>(node: ts::Node<'t>, kind: &str) -> Vec<ts::Node<'t>> {
    let mut out = named(node);
    out.retain(|n| n.kind() == kind);
    out
}

/// Every child but comments, the words of the language among them.
fn tokens<'t>(node: ts::Node<'t>) -> Vec<ts::Node<'t>> {
    fuel::burn(node.child_count() as u64 / 16);
    let mut cursor = node.walk();
    node.children(&mut cursor).filter(|n| !n.kind().contains("comment")).collect()
}

fn is_type(kind: &str) -> bool {
    matches!(kind, "user_type" | "nullable_type" | "function_type" | "non_nullable_type" | "parenthesized_type" | "dynamic")
}

fn type_of<'t>(node: ts::Node<'t>) -> Option<ts::Node<'t>> {
    named(node).into_iter().find(|n| is_type(n.kind()))
}

/// A word that says all by itself: `this`, `break`.
fn bare(cx: &mut Cx<'_>, kind: Kind, role: Role, node: ts::Node<'_>) {
    cx.open(kind, role, node);
    cx.close();
}

fn label(cx: &mut Cx<'_>, id: NodeId, node: Option<ts::Node<'_>>) {
    let text = node.map_or("", |n| cx.text(n));
    cx.name(id, text);
}

fn operator(text: &str) -> Op {
    match text {
        "+" | "+=" => Op::Add,
        "-" | "-=" => Op::Sub,
        "*" | "*=" => Op::Mul,
        "/" | "/=" => Op::Div,
        "%" | "%=" => Op::Mod,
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
        "?:" => Op::Nullish,
        // Words where Java has signs.
        "shl" => Op::Shl,
        "shr" => Op::Shr,
        "ushr" => Op::UShr,
        "and" => Op::BitAnd,
        "or" => Op::BitOr,
        "xor" => Op::BitXor,
        _ => Op::None,
    }
}

// --------------------------------------------------------------------- types

/// A type as written: no annotation, no comment, a space only between two words.
fn spell(cx: &Cx<'_>, node: ts::Node<'_>) -> String {
    let mut out = String::new();
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        if node.kind() == "annotation" || node.kind().contains("comment") {
            continue;
        }
        if node.child_count() == 0 {
            let text = cx.text(node);
            let words = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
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

fn written(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    // The `?` that `easier` wrote.
    let whole = node.kind() != "nullable_type" || cx.text(node).ends_with('?');
    let node = if whole { node } else { type_of(node).unwrap_or(node) };
    cx.nested(role, node, |cx| {
        let id = cx.open(Kind::Type, role, node);
        let spelled = spell(cx, node);
        cx.name(id, &spelled);
        for part in type_parts(node) {
            written(cx, part, Role::Child);
        }
        cx.close();
    });
}

/// The types a type is made of.
fn type_parts(node: ts::Node<'_>) -> Vec<ts::Node<'_>> {
    let inside = |n: ts::Node<'_>| matches!(n.kind(), "type_arguments" | "type_projection" | "function_type_parameters" | "parameter");
    let mut out = Vec::new();
    // `List<A>?` is made of what `List<A>` is.
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        for part in named(node) {
            if inside(part) || is_type(part.kind()) && matches!(node.kind(), "nullable_type" | "parenthesized_type") {
                stack.push(part);
            } else if is_type(part.kind()) {
                out.push(part);
            }
        }
    }
    out.sort_by_key(|n| n.start_byte());
    out
}

fn type_arguments(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    for list in of_kind(node, "type_arguments") {
        for ty in of_kind(list, "type_projection").into_iter().filter_map(type_of) {
            written(cx, ty, Role::Type);
        }
    }
}

/// A type where a value names it: `@a.b.C(1)`.
fn type_name(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let mut names = of_kind(node, "identifier");
    match names.pop() {
        Some(last) => path(cx, node, names, last, role),
        None => {
            let text = spell(cx, node);
            cx.leaf(Kind::Name, role, node, &text);
        }
    }
}

fn path(cx: &mut Cx<'_>, node: ts::Node<'_>, mut before: Vec<ts::Node<'_>>, last: ts::Node<'_>, role: Role) {
    let text = cx.text(last);
    match before.pop() {
        None => {
            cx.leaf(Kind::Name, role, last, text);
        }
        Some(next) => {
            let id = cx.b.open(Kind::Member, role, node.start_byte(), last.end_byte());
            cx.name(id, text);
            cx.nested(Role::Object, next, |cx| path(cx, node, before, next, Role::Object));
            cx.close();
        }
    }
}

// -------------------------------------------------------------- declarations

fn decorators(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let holders = named(node).into_iter().filter(|n| matches!(n.kind(), "modifiers" | "parameter_modifiers" | "type_parameter_modifiers"));
    for annotation in holders.chain([node]).flat_map(|h| of_kind(h, "annotation")) {
        decorator(cx, annotation, Role::Decorator);
    }
}

/// `@A`, `@get:A(1)`, `@[A B(2)]`
fn decorator(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    for one in named(node).into_iter().filter(|n| is_type(n.kind()) || n.kind() == "constructor_invocation") {
        let id = cx.open(Kind::Decorator, role, one);
        let made = (one.kind() == "constructor_invocation").then(|| type_of(one)).flatten();
        let ty = made.unwrap_or(one);
        let spelled = spell(cx, ty);
        cx.name(id, spelled.split('<').next().unwrap_or(""));
        type_name(cx, ty, Role::Callee);
        type_arguments(cx, ty);
        if one.kind() == "constructor_invocation" {
            arguments(cx, one);
        }
        cx.close();
    }
}

fn says(cx: &Cx<'_>, node: ts::Node<'_>, word: &str) -> bool {
    let holders = named(node).into_iter().filter(|n| matches!(n.kind(), "modifiers" | "parameter_modifiers"));
    holders.into_iter().any(|h| {
        // `easier` leaves out the words that follow annotations.
        let left = h.next_sibling().and_then(|next| cx.source.get(h.end_byte()..next.start_byte())).unwrap_or("");
        left.split_whitespace().any(|w| w == word) || named(h).into_iter().any(|m| m.kind() != "annotation" && cx.text(m) == word)
    })
}

fn flags(cx: &Cx<'_>, node: ts::Node<'_>) -> u16 {
    let mut out = 0;
    for (word, flag) in [("private", flag::PRIVATE), ("suspend", flag::ASYNC), ("vararg", flag::VARIADIC)] {
        if says(cx, node, word) {
            out |= flag;
        }
    }
    out
}

fn type_params(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let more: Vec<_> = of_kind(node, "type_constraints").into_iter().flat_map(|c| of_kind(c, "type_constraint")).collect();
    for param in of_kind(node, "type_parameters").into_iter().flat_map(|list| of_kind(list, "type_parameter")) {
        let id = cx.open(Kind::Type, Role::TypeParam, param);
        let name = child(param, "identifier");
        label(cx, id, name);
        let own = |c: &ts::Node<'_>| child(*c, "identifier").map(|n| cx.text(n)) == name.map(|n| cx.text(n));
        let bounds: Vec<_> = [param].into_iter().chain(more.iter().copied().filter(own)).filter_map(type_of).collect();
        for bound in bounds {
            written(cx, bound, Role::Child);
        }
        cx.close();
    }
}

/// What follows the `:` of a class.
fn above(node: ts::Node<'_>) -> Vec<ts::Node<'_>> {
    let lists = of_kind(node, "delegation_specifiers").into_iter().flat_map(|l| of_kind(l, "delegation_specifier"));
    lists.flat_map(named).filter(|n| n.kind() != "annotation").collect()
}

fn bases(cx: &mut Cx<'_>, specifiers: &[ts::Node<'_>]) {
    for one in specifiers {
        let ty = if is_type(one.kind()) { Some(*one) } else { type_of(*one) };
        if let Some(ty) = ty {
            written(cx, ty, Role::Base);
        }
    }
}

fn class(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Class, role, node);
    let single = node.kind() != "class_declaration";
    let name = node.child_by_field_name("name");
    let text = name.map_or(if single { "Companion" } else { "" }, |n| cx.text(n));
    cx.name(id, text);
    let op = match () {
        _ if has_token(node, "interface") || says(cx, node, "annotation") => Op::Interface,
        _ if says(cx, node, "enum") => Op::Enum,
        _ if says(cx, node, "data") && !single => Op::Record,
        _ => Op::Struct,
    };
    cx.op(id, op);
    cx.flag(id, flags(cx, node) | if single { flag::STATIC } else { 0 });
    decorators(cx, node);
    type_params(cx, node);
    let specifiers = above(node);
    bases(cx, &specifiers);
    let body = named(node).into_iter().find(|n| matches!(n.kind(), "class_body" | "enum_class_body"));
    let header = child(node, "primary_constructor");
    let calls = specifiers.iter().any(|s| !is_type(s.kind()));
    if body.is_none() && header.is_none() && !calls {
        return cx.close();
    }
    let from = header.or(specifiers.first().copied()).or(body).unwrap_or(node);
    let from = body.filter(|_| header.is_none() && !calls).unwrap_or(from);
    cx.b.open(Kind::Block, Role::Body, from.start_byte(), node.end_byte());
    if header.is_some() || calls {
        constructor(cx, header.unwrap_or(from), text, &specifiers);
    }
    if let Some(body) = body {
        members(cx, body, text);
    }
    cx.close();
    cx.close();
}

/// `(val a: Int, b: Int = 0) : Base(b), Other by a`
fn constructor(cx: &mut Cx<'_>, node: ts::Node<'_>, name: &str, specifiers: &[ts::Node<'_>]) {
    let runs: Vec<_> = specifiers.iter().copied().filter(|s| !is_type(s.kind())).collect();
    let end = runs.last().map_or(node.end_byte(), |n| n.end_byte()).max(node.end_byte());
    let id = cx.b.open(Kind::Function, Role::Child, node.start_byte(), end);
    cx.name(id, name);
    cx.flag(id, flag::METHOD | flag::CONSTRUCTOR | flags(cx, node));
    decorators(cx, node);
    for param in of_kind(node, "class_parameters").into_iter().flat_map(|l| of_kind(l, "class_parameter")) {
        let id = cx.open(Kind::Param, Role::Param, param);
        label(cx, id, child(param, "identifier"));
        let held = if has_token(param, "val") || has_token(param, "var") { flag::HELD } else { 0 };
        cx.flag(id, held | flags(cx, param) & flag::VARIADIC);
        decorators(cx, param);
        if let Some(ty) = type_of(param) {
            written(cx, ty, Role::Type);
        }
        if let Some(value) = after(param, "=") {
            visit(cx, value, Role::Default);
        }
        cx.close();
    }
    if runs.is_empty() {
        cx.flag(id, flag::DECLARATION);
        return cx.close();
    }
    cx.b.open(Kind::Block, Role::Body, runs[0].start_byte(), end);
    for one in runs {
        if one.kind() == "constructor_invocation" {
            cx.open(Kind::Call, Role::Child, one);
            bare(cx, Kind::Super, Role::Callee, type_of(one).unwrap_or(one));
            arguments(cx, one);
            cx.close();
        } else {
            all(cx, named(one).into_iter().filter(|n| !is_type(n.kind())).collect(), Role::Child);
        }
    }
    cx.close();
    cx.close();
}

/// The first thing named after the sign `sign`.
fn after<'t>(node: ts::Node<'t>, sign: &str) -> Option<ts::Node<'t>> {
    tokens(node).into_iter().skip_while(|n| n.kind() != sign).skip(1).find(|n| n.is_named())
}

fn members(cx: &mut Cx<'_>, body: ts::Node<'_>, owner: &str) {
    for member in named(body) {
        cx.nested(Role::Child, member, |cx| match member.kind() {
            "function_declaration" => function(cx, member, Role::Child, true),
            "property_declaration" => property(cx, member, Role::Child, true),
            "secondary_constructor" => secondary(cx, member, owner),
            "enum_entry" => entry(cx, member, owner),
            _ => dispatch(cx, member, Role::Child, false),
        });
    }
}

/// `constructor(a: Int) : this(a, 0) { … }`
fn secondary(cx: &mut Cx<'_>, node: ts::Node<'_>, owner: &str) {
    let id = cx.open(Kind::Function, Role::Child, node);
    cx.name(id, owner);
    cx.flag(id, flag::METHOD | flag::CONSTRUCTOR | flags(cx, node));
    decorators(cx, node);
    parameters(cx, node);
    let (call, body) = (child(node, "constructor_delegation_call"), child(node, "block"));
    let start = call.or(body).map_or(node.end_byte(), |n| n.start_byte());
    cx.b.open(Kind::Block, Role::Body, start, node.end_byte());
    if let Some(call) = call {
        cx.open(Kind::Call, Role::Child, call);
        let kind = if has_token(call, "this") { Kind::This } else { Kind::Super };
        bare(cx, kind, Role::Callee, call.child(0).unwrap_or(call));
        arguments(cx, call);
        cx.close();
    }
    if let Some(body) = body {
        fenced(false, || statements(cx, named(body), Tail::Drop));
    }
    cx.close();
    cx.close();
}

/// `RED(1) { … }`
fn entry(cx: &mut Cx<'_>, node: ts::Node<'_>, owner: &str) {
    let id = cx.open(Kind::Let, Role::Child, node);
    cx.flag(id, flag::STATIC | flag::VALUED);
    let name = child(node, "identifier").unwrap_or(node);
    let text = cx.text(name);
    cx.leaf(Kind::Name, Role::Target, name, text);
    let (list, body) = (child(node, "value_arguments"), child(node, "class_body"));
    if list.is_some() || body.is_some() {
        let id = cx.open(Kind::Call, Role::Value, node);
        cx.flag(id, flag::NEW);
        match body {
            Some(body) => unnamed(cx, body, |cx| {
                cx.leaf(Kind::Type, Role::Base, body, owner);
            }),
            None => {
                cx.leaf(Kind::Name, Role::Callee, name, owner);
            }
        }
        arguments(cx, node);
        cx.close();
    }
    decorators(cx, node);
    cx.close();
}

/// The class behind `object : A { … }`.
fn unnamed(cx: &mut Cx<'_>, body: ts::Node<'_>, base: impl FnOnce(&mut Cx<'_>)) {
    let id = cx.open(Kind::Class, Role::Callee, body);
    cx.name(id, "");
    cx.op(id, Op::Struct);
    base(cx);
    cx.open(Kind::Block, Role::Body, body);
    fenced(false, || members(cx, body, ""));
    cx.close();
    cx.close();
}

/// Reads something knowing whether a lambda is right around it.
fn fenced(lambda: bool, work: impl FnOnce()) {
    let before = LAMBDA.replace(lambda);
    work();
    LAMBDA.set(before);
}

/// `(a: Int, vararg b: Int = 0)`
fn parameters(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let Some(list) = child(node, "function_value_parameters") else { return };
    let parts = tokens(list);
    for (i, param) in parts.iter().enumerate().filter(|(_, n)| n.kind() == "parameter") {
        let id = cx.open(Kind::Param, Role::Param, *param);
        label(cx, id, child(*param, "identifier"));
        if let Some(words) = i.checked_sub(1).map(|i| parts[i]).filter(|n| n.kind() == "parameter_modifiers") {
            if named(words).iter().any(|w| cx.text(*w) == "vararg") {
                cx.flag(id, flag::VARIADIC);
            }
            for annotation in of_kind(words, "annotation") {
                decorator(cx, annotation, Role::Decorator);
            }
        }
        if let Some(ty) = type_of(*param) {
            written(cx, ty, Role::Type);
        }
        if let (Some("="), Some(value)) = (parts.get(i + 1).map(|n| n.kind()), parts.get(i + 2)) {
            visit(cx, *value, Role::Default);
        }
        cx.close();
    }
}

/// The type that a function or a property extends, written before `name`.
fn extended<'t>(node: ts::Node<'t>, name: Option<ts::Node<'t>>) -> Option<ts::Node<'t>> {
    let start = name?.start_byte();
    named(node).into_iter().find(|n| is_type(n.kind()) && n.end_byte() <= start)
}

fn receiver(cx: &mut Cx<'_>, ty: Option<ts::Node<'_>>) {
    if let Some(ty) = ty {
        let id = cx.open(Kind::Param, Role::Param, ty);
        cx.name(id, "this");
        cx.flag(id, flag::METHOD);
        written(cx, ty, Role::Type);
        cx.close();
    }
}

fn function(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, member: bool) {
    let id = cx.open(Kind::Function, role, node);
    let name = node.child_by_field_name("name");
    label(cx, id, name);
    cx.flag(id, flags(cx, node) | if member { flag::METHOD } else { 0 });
    if node.kind() == "anonymous_function" {
        cx.flag(id, flag::LAMBDA);
    }
    decorators(cx, node);
    type_params(cx, node);
    let list = child(node, "function_value_parameters");
    let extends = extended(node, name.or(list));
    receiver(cx, extends);
    parameters(cx, node);
    let gives = named(node).into_iter().filter(|n| is_type(n.kind())).find(|n| list.is_some_and(|l| n.start_byte() >= l.end_byte()));
    if let Some(ty) = gives {
        written(cx, ty, Role::Type);
    }
    function_body(cx, id, child(node, "function_body"));
    cx.close();
}

/// `{ … }`, or `= e` which returns `e`.
fn function_body(cx: &mut Cx<'_>, id: NodeId, body: Option<ts::Node<'_>>) {
    let Some(inner) = body.and_then(|b| named(b).into_iter().next()) else {
        return cx.flag(id, flag::DECLARATION);
    };
    fenced(false, || {
        if inner.kind() == "block" {
            block(cx, inner, Role::Body, Tail::Drop);
        } else {
            cx.open(Kind::Block, Role::Body, inner);
            cx.open(Kind::Return, Role::Child, inner);
            visit(cx, inner, Role::Value);
            cx.close();
            cx.close();
        }
    });
}

fn property(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, member: bool) {
    let parts = named(node);
    let holder = parts.iter().find(|n| matches!(n.kind(), "variable_declaration" | "multi_variable_declaration")).copied();
    let name = holder.and_then(|h| child(h, "identifier"));
    let ty = holder.filter(|h| h.kind() == "variable_declaration").and_then(type_of);
    let extends = extended(node, holder);
    if extends.is_none() {
        let id = cx.open(Kind::Let, role, node);
        cx.flag(id, flags(cx, node) | if has_token(node, "val") { flag::VALUED } else { 0 });
        decorators(cx, node);
        targets(cx, node, holder);
        if let Some(ty) = ty {
            written(cx, ty, Role::Type);
        }
        if let Some(given) = child(node, "property_delegate") {
            let id = cx.open(Kind::Unary, Role::Value, given);
            cx.op(id, Op::Deref);
            must(cx, given, named(given).first().copied(), Role::Value);
            cx.close();
        } else if let Some(given) = after(node, "=") {
            visit(cx, given, Role::Value);
        }
        cx.close();
    }
    // `get` without a body only says who sees it.
    for accessor in parts.into_iter().filter(|n| matches!(n.kind(), "getter" | "setter") && child(*n, "function_body").is_some()) {
        let id = cx.open(Kind::Function, role, accessor);
        label(cx, id, name);
        cx.flag(id, flag::ACCESSOR | flags(cx, accessor) | if member { flag::METHOD } else { 0 });
        decorators(cx, accessor);
        if extends.is_some() {
            type_params(cx, node);
        }
        receiver(cx, extends);
        if accessor.kind() == "setter" {
            let param = child(accessor, "identifier");
            let id = cx.open(Kind::Param, Role::Param, param.unwrap_or(accessor));
            label(cx, id, param);
            if let Some(ty) = ty {
                written(cx, ty, Role::Type);
            }
            cx.close();
        } else if let Some(ty) = type_of(accessor).or(ty) {
            written(cx, ty, Role::Type);
        }
        function_body(cx, id, child(accessor, "function_body"));
        cx.close();
    }
}

/// The names of `val a` and of `val (a, b)`.
fn targets(cx: &mut Cx<'_>, node: ts::Node<'_>, holder: Option<ts::Node<'_>>) {
    let names: Vec<_> = match holder {
        Some(h) if h.kind() == "multi_variable_declaration" => of_kind(h, "variable_declaration").into_iter().filter_map(|v| child(v, "identifier")).collect(),
        Some(h) => child(h, "identifier").into_iter().collect(),
        None => vec![],
    };
    if names.is_empty() {
        must(cx, node, None, Role::Target);
    }
    for name in names {
        let text = cx.text(name);
        cx.leaf(Kind::Name, Role::Target, name, text);
    }
}

fn import(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Import, role, node);
    let whole = child(node, "qualified_identifier");
    let path = whole.map_or(String::new(), |n| cx.spelled(n));
    let star = has_token(node, "*");
    let (module, name) = match path.rsplit_once('.') {
        _ if star => (path.as_str(), "*"),
        Some((module, name)) => (module, name),
        None => ("", path.as_str()),
    };
    cx.name(id, module);
    let one = cx.open(Kind::ImportName, Role::Child, whole.unwrap_or(node));
    cx.name(one, name);
    if let Some(alias) = child(node, "identifier") {
        let text = cx.text(alias);
        cx.leaf(Kind::Name, Role::Target, alias, text);
    }
    cx.close();
    cx.close();
}

// ---------------------------------------------------------------- statements

/// What the last statement of a block is for.
#[derive(Clone, Copy, PartialEq)]
enum Tail {
    Drop,
    Value,
    Return,
}

fn statements(cx: &mut Cx<'_>, nodes: Vec<ts::Node<'_>>, tail: Tail) {
    let last = nodes.len().wrapping_sub(1);
    for (i, node) in nodes.into_iter().enumerate() {
        match tail {
            Tail::Value if i == last => value(cx, node, Role::Child),
            Tail::Return if i == last && gives(node, 0) => {
                cx.open(Kind::Return, Role::Child, node);
                visit(cx, node, Role::Value);
                cx.close();
            }
            _ => visit(cx, node, Role::Child),
        }
    }
}

fn is_statement(kind: &str) -> bool {
    kind.ends_with("_declaration") || kind.ends_with("_statement") || matches!(kind, "assignment" | "type_alias")
}

/// Does nothing run after it?
fn leaves(node: ts::Node<'_>) -> bool {
    match node.kind() {
        "block" => named(node).last().is_some_and(|n| leaves(*n)),
        kind => matches!(kind, "return_expression" | "throw_expression"),
    }
}

/// Is it an expression that gives a value, whatever way it goes?
fn gives(node: ts::Node<'_>, depth: u32) -> bool {
    if depth > 40 {
        return true;
    }
    let each = |ways: Vec<Option<ts::Node<'_>>>| {
        let given = ways.iter().filter(|w| w.is_some_and(|n| gives(n, depth + 1))).count();
        given > 0 && ways.iter().all(|w| w.is_some_and(|n| leaves(n) || gives(n, depth + 1)))
    };
    match node.kind() {
        "block" => named(node).last().is_some_and(|n| gives(*n, depth + 1)),
        "if_expression" => {
            let (then, other, _) = branches(node);
            each(vec![then, other])
        }
        "when_expression" => each(of_kind(node, "when_entry").into_iter().map(|e| after(e, "->")).collect()),
        "unary_expression" => !has_token(node, "++") && !has_token(node, "--"),
        kind => !is_statement(kind) && !leaves(node),
    }
}

fn block(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, tail: Tail) {
    let id = cx.open(Kind::Block, role, node);
    if tail == Tail::Value {
        cx.flag(id, flag::VALUED);
    }
    statements(cx, named(node), tail);
    cx.close();
}

/// A block, or one statement as a block.
fn suite(cx: &mut Cx<'_>, node: ts::Node<'_>, body: Option<ts::Node<'_>>, role: Role) {
    match body {
        Some(body) if body.kind() == "block" => cx.nested(role, body, |cx| block(cx, body, role, Tail::Drop)),
        Some(body) => {
            cx.open(Kind::Block, role, body);
            visit(cx, body, Role::Child);
            cx.close();
        }
        // `while (x);`
        None => {
            cx.b.open(Kind::Block, role, node.end_byte(), node.end_byte());
            cx.close();
        }
    }
}

/// One way of an `if` or of a `when`: `{ x }` is `x` when it is read.
fn way(cx: &mut Cx<'_>, node: ts::Node<'_>, body: Option<ts::Node<'_>>, role: Role, valued: bool) {
    let inside = body.filter(|b| b.kind() == "block").map(named);
    match (body, inside.as_deref()) {
        (Some(body), None) if valued && !is_statement(body.kind()) => value(cx, body, role),
        (Some(_), Some([one])) if valued && !is_statement(one.kind()) => value(cx, *one, role),
        (Some(body), Some(_)) if valued => cx.nested(role, body, |cx| block(cx, body, role, Tail::Value)),
        _ => suite(cx, node, body, role),
    }
}

/// `(then, else)`, and whether `else` is written.
fn branches<'t>(node: ts::Node<'t>) -> (Option<ts::Node<'t>>, Option<ts::Node<'t>>, bool) {
    let mut out = (None, None, false);
    let mut inside = false;
    for part in tokens(node) {
        match part.kind() {
            ")" => inside = true,
            "else" => out.2 = true,
            _ if !part.is_named() || !inside => {}
            _ if out.2 => out.1 = out.1.or(Some(part)),
            _ => out.0 = out.0.or(Some(part)),
        }
    }
    out
}

fn an_if(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, valued: bool) {
    let (then, other, has) = branches(node);
    let valued = valued && has;
    let id = cx.open(Kind::If, role, node);
    if valued {
        cx.flag(id, flag::VALUED);
    }
    must(cx, node, node.child_by_field_name("condition"), Role::Cond);
    way(cx, node, then, Role::Then, valued);
    match other {
        Some(next) if next.kind() == "if_expression" => cx.nested(Role::Else, next, |cx| an_if(cx, next, Role::Else, valued)),
        _ if has => way(cx, node, other, Role::Else, valued),
        _ => {}
    }
    cx.close();
}

/// `outer@ for (…) { … }`
fn labeled(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, work: impl FnOnce(&mut Cx<'_>, Role)) {
    let Some(name) = child(node, "label") else { return work(cx, role) };
    let id = cx.open(Kind::Label, role, node);
    let text = cx.text(name).trim_end_matches('@');
    cx.name(id, text);
    cx.open(Kind::Block, Role::Body, node);
    work(cx, Role::Child);
    cx.close();
    cx.close();
}

fn a_loop(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Loop, role, node);
    let mut parts = named(node);
    parts.retain(|n| !matches!(n.kind(), "label" | "annotation"));
    if node.kind() == "for_statement" {
        cx.op(id, Op::ForEach);
        let holder = parts.first().copied().filter(|n| n.kind().ends_with("variable_declaration"));
        if let Some(ty) = holder.filter(|h| h.kind() == "variable_declaration").and_then(type_of) {
            written(cx, ty, Role::Type);
        }
        targets(cx, node, holder);
        let rest = &parts[usize::from(holder.is_some())..];
        must(cx, node, rest.first().copied(), Role::Iter);
        suite(cx, node, rest.get(1).copied(), Role::Body);
    } else {
        cx.op(id, if node.kind() == "while_statement" { Op::While } else { Op::DoWhile });
        let cond = node.child_by_field_name("condition");
        must(cx, node, cond, Role::Cond);
        suite(cx, node, parts.into_iter().find(|n| Some(*n) != cond), Role::Body);
    }
    cx.close();
}

fn a_when(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, valued: bool) {
    let id = cx.open(Kind::Switch, role, node);
    if valued {
        cx.flag(id, flag::VALUED);
    }
    if let Some(subject) = child(node, "when_subject") {
        match child(subject, "variable_declaration") {
            Some(holder) => {
                let id = cx.open(Kind::Let, Role::Subject, subject);
                cx.flag(id, flag::VALUED);
                targets(cx, subject, Some(holder));
                if let Some(ty) = type_of(holder) {
                    written(cx, ty, Role::Type);
                }
                must(cx, subject, after(subject, "="), Role::Value);
                cx.close();
            }
            None => all(cx, named(subject), Role::Subject),
        }
    }
    for arm in of_kind(node, "when_entry") {
        cx.nested(Role::Case, arm, |cx| {
            let id = cx.open(Kind::Case, Role::Case, arm);
            // It never runs into the next one.
            cx.flag(id, flag::VALUED | if has_token(arm, "else") { flag::DEFAULT } else { 0 });
            let body = after(arm, "->");
            for condition in named(arm).into_iter().filter(|n| Some(*n) != body) {
                visit(cx, condition, Role::Pattern);
            }
            way(cx, arm, body, Role::Body, valued);
            cx.close();
        });
    }
    cx.close();
}

fn a_try(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, valued: bool) {
    let id = cx.open(Kind::Try, role, node);
    let tail = if valued { Tail::Value } else { Tail::Drop };
    if valued {
        cx.flag(id, flag::VALUED);
    }
    let body = |cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, tail: Tail| match child(node, "block") {
        Some(b) => cx.nested(role, b, |cx| block(cx, b, role, tail)),
        None => suite(cx, node, None, role),
    };
    body(cx, node, Role::Body, tail);
    for clause in of_kind(node, "catch_block") {
        cx.open(Kind::Catch, Role::Catch, clause);
        if let Some(ty) = type_of(clause) {
            written(cx, ty, Role::Type);
        }
        if let Some(name) = child(clause, "identifier") {
            let text = cx.text(name);
            cx.leaf(Kind::Name, Role::Target, name, text);
        }
        body(cx, clause, Role::Body, tail);
        cx.close();
    }
    for last in of_kind(node, "finally_block") {
        body(cx, last, Role::Finally, Tail::Drop);
    }
    cx.close();
}

// --------------------------------------------------------------- expressions

/// `(a, b = 1, *c)`
fn arguments(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    for argument in of_kind(node, "value_arguments").into_iter().flat_map(|l| of_kind(l, "value_argument")) {
        let name = child(argument, "identifier").filter(|_| has_token(argument, "="));
        let given = if name.is_some() { after(argument, "=") } else { named(argument).first().copied() };
        let given = given.or_else(|| named(argument).last().copied());
        let role = if name.is_some() { Role::Value } else { Role::Arg };
        if name.is_some() {
            let id = cx.open(Kind::NamedArg, Role::Arg, argument);
            label(cx, id, name);
        }
        if has_token(argument, "*") {
            cx.open(Kind::Spread, role, argument);
            must(cx, argument, given, Role::Value);
            cx.close();
        } else {
            must(cx, argument, given, role);
        }
        if name.is_some() {
            cx.close();
        }
    }
}

fn call(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.open(Kind::Call, role, node);
    let mut callee = named(node).first().copied();
    // `f(a) { … }` is one call, whatever the grammar made of it.
    let mut inner = None;
    if let Some(first) = callee.filter(|c| c.kind() == "call_expression" && child(node, "value_arguments").is_none()) {
        if child(first, "annotated_lambda").is_none() && child(first, "value_arguments").is_some() {
            inner = Some(first);
            callee = named(first).first().copied();
        }
    }
    must(cx, node, callee, Role::Callee);
    for part in inner.into_iter().chain([node]) {
        type_arguments(cx, part);
        arguments(cx, part);
    }
    for last in of_kind(node, "annotated_lambda") {
        visit(cx, last, Role::Arg);
    }
    cx.close();
}

/// Does the lambda name `it`, which nothing in it declares?
fn has_it(cx: &Cx<'_>, node: ts::Node<'_>) -> bool {
    let mut stack = vec![node];
    while let Some(at) = stack.pop() {
        if !fuel::burn(1) {
            return false;
        }
        match at.kind() {
            "identifier" if cx.text(at) == "it" => return true,
            "lambda_literal" if at != node && !has_token(at, "->") => {}
            _ => stack.extend(named(at)),
        }
    }
    false
}

fn lambda(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Function, role, node);
    cx.flag(id, flag::LAMBDA);
    let list = child(node, "lambda_parameters");
    for holder in list.map(named).unwrap_or_default() {
        let id = cx.open(Kind::Param, Role::Param, holder);
        if holder.kind() == "multi_variable_declaration" {
            cx.name(id, "");
            cx.open(Kind::Tuple, Role::Pattern, holder);
            for name in of_kind(holder, "variable_declaration").into_iter().filter_map(|v| child(v, "identifier")) {
                let text = cx.text(name);
                cx.leaf(Kind::Name, Role::Child, name, text);
            }
            cx.close();
        } else {
            label(cx, id, child(holder, "identifier"));
            if let Some(ty) = type_of(holder) {
                written(cx, ty, Role::Type);
            }
        }
        cx.close();
    }
    if !has_token(node, "->") && has_it(cx, node) {
        let at = node.start_byte();
        cx.b.leaf(Kind::Param, Role::Param, at, at, "it");
    }
    let mut body = named(node);
    body.retain(|n| Some(*n) != list);
    let start = body.first().map_or(node.end_byte(), |n| n.start_byte());
    cx.b.open(Kind::Block, Role::Body, start, node.end_byte());
    fenced(true, || statements(cx, body, Tail::Return));
    cx.close();
    cx.close();
}

fn text(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    // What `easier` made of `[]`.
    if cx.text(node).starts_with('[') {
        return bare(cx, Kind::List, role, node);
    }
    let holes = of_kind(node, "interpolation");
    let names = if node.kind() == "string_literal" { names_in(cx, node, &holes) } else { Vec::new() };
    if holes.is_empty() && names.is_empty() {
        cx.literal(role, node, Op::Str);
        return;
    }
    let id = cx.open(Kind::Template, role, node);
    label(cx, id, Some(node));
    let mut names = names.into_iter().peekable();
    for hole in holes.into_iter().map(Some).chain([None]) {
        while let Some((start, end)) = names.next_if(|n| hole.is_none_or(|h| n.0 < h.start_byte())) {
            match cx.source.get(start..end).unwrap_or("") {
                "this" => {
                    cx.b.open(Kind::This, Role::Part, start, end);
                    cx.close();
                }
                name => {
                    cx.b.leaf(Kind::Name, Role::Part, start, end, name);
                }
            }
        }
        all(cx, hole.map(named).unwrap_or_default(), Role::Part);
    }
    cx.close();
}

/// Where the `a` of each `$a` is in a text between two quotes: the grammar
/// takes them for letters.
fn names_in(cx: &Cx<'_>, node: ts::Node<'_>, holes: &[ts::Node<'_>]) -> Vec<(usize, usize)> {
    let bytes = cx.source.as_bytes();
    let count = |from: usize| bytes[from..].iter().take_while(|b| **b == b'$').count();
    // `$$"$a $$b"`: only `b` is a name.
    let least = bytes[..node.start_byte()].iter().rev().take_while(|b| **b == b'$').count().max(1);
    let mut out = Vec::new();
    let mut at = node.start_byte() + 1;
    while at < node.end_byte() {
        if let Some(hole) = holes.iter().find(|h| h.start_byte() <= at && at < h.end_byte()) {
            at = hole.end_byte();
            continue;
        }
        match bytes[at] {
            b'\\' => at += 2,
            b'$' => {
                let (dollars, start) = (count(at), at + count(at));
                let word = |b: &u8| b.is_ascii_alphanumeric() || *b == b'_' || *b >= 0x80;
                let long = bytes[start..node.end_byte().max(start)].iter().take_while(|b| word(b)).count();
                if dollars >= least && long > 0 && !bytes[start].is_ascii_digit() {
                    out.push((start, start + long));
                }
                at = start + long;
            }
            _ => at += 1,
        }
    }
    out
}

/// `true`, `null`, `this` and `break` are names for the grammar.
fn word(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let text = cx.text(node);
    match text {
        "true" | "false" => {
            cx.literal(role, node, Op::Bool);
        }
        "null" => {
            cx.literal(role, node, Op::Null);
        }
        "this" | "super" => bare(cx, if text == "this" { Kind::This } else { Kind::Super }, role, node),
        "break" | "continue" => bare(cx, if text == "break" { Kind::Break } else { Kind::Continue }, role, node),
        _ => {
            cx.leaf(Kind::Name, role, node, text);
        }
    }
}

/// `this@A`, `super<B>@A`
fn outer(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, kind: Kind) {
    let of = type_of(node).or_else(|| child(node, "identifier"));
    let Some(of) = of else { return bare(cx, kind, role, node) };
    let id = cx.open(Kind::Member, role, node);
    cx.name(id, if kind == Kind::This { "this" } else { "super" });
    let text = spell(cx, of);
    cx.leaf(Kind::Name, Role::Object, of, text.split('<').next().unwrap_or(""));
    cx.close();
}

/// `a.b`, `a?.b`, `A::b`, `A::class`
fn navigation(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let parts = named(node);
    let (object, name) = (parts.first().copied(), parts.last().copied().filter(|_| parts.len() > 1));
    let refers = has_token(node, "::");
    if refers && name.is_none_or(|n| cx.text(n) == "class") {
        let id = cx.open(Kind::Unary, role, node);
        cx.op(id, Op::TypeOf);
        must(cx, node, object, Role::Value);
        return cx.close();
    }
    let id = cx.open(Kind::Member, role, node);
    label(cx, id, name);
    if refers {
        cx.flag(id, flag::LAMBDA);
    }
    if has_token(node, "?.") {
        cx.flag(id, flag::OPTIONAL);
    }
    must(cx, node, object, Role::Object);
    cx.close();
}

/// `::f`, `A<B>::f`, `A::class`
fn reference(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let ty = type_of(node);
    let name = child(node, "identifier");
    if name.is_none_or(|n| cx.text(n) == "class") {
        let id = cx.open(Kind::Unary, role, node);
        cx.op(id, Op::TypeOf);
        match ty {
            Some(ty) => type_name(cx, ty, Role::Value),
            None => must(cx, node, None, Role::Value),
        }
        return cx.close();
    }
    let id = cx.open(Kind::Member, role, node);
    label(cx, id, name);
    cx.flag(id, flag::LAMBDA);
    if let Some(ty) = ty {
        type_name(cx, ty, Role::Object);
    }
    cx.close();
}

/// `a until b`, `a shl b`, and any function written between two values.
fn infix(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let parts = named(node);
    let (left, name, right) = (parts.first().copied(), parts.get(1).copied(), parts.get(2).copied());
    let text = name.map_or("", |n| cx.text(n));
    let op = operator(text);
    match text {
        "until" => {
            cx.open(Kind::Range, role, node);
            must(cx, node, left, Role::Lo);
            must(cx, node, right, Role::Hi);
        }
        _ if op != Op::None => {
            let id = cx.open(Kind::Binary, role, node);
            cx.op(id, op);
            must(cx, node, left, Role::Left);
            must(cx, node, right, Role::Right);
        }
        _ => {
            cx.open(Kind::Call, role, node);
            let end = name.map_or(node.end_byte(), |n| n.end_byte());
            let id = cx.b.open(Kind::Member, Role::Callee, node.start_byte(), end);
            cx.name(id, text);
            must(cx, node, left, Role::Object);
            cx.close();
            must(cx, node, right, Role::Arg);
        }
    }
    cx.close();
}

fn binary(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, op: Op) {
    let id = cx.open(Kind::Binary, role, node);
    cx.op(id, op);
    must(cx, node, node.child_by_field_name("left"), Role::Left);
    match node.child_by_field_name("right") {
        Some(ty) if is_type(ty.kind()) => written(cx, ty, Role::Right),
        right => must(cx, node, right, Role::Right),
    }
    cx.close();
}

fn negated(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, not: bool, work: impl FnOnce(&mut Cx<'_>, Role)) {
    if !not {
        return work(cx, role);
    }
    let id = cx.open(Kind::Unary, role, node);
    cx.op(id, Op::Not);
    work(cx, Role::Value);
    cx.close();
}

fn assign(cx: &mut Cx<'_>, node: ts::Node<'_>, op: Op, valued: bool, role: Role) {
    let id = cx.open(Kind::Assign, role, node);
    cx.op(id, op);
    if valued {
        cx.flag(id, flag::VALUED);
    }
}

/// `return`, `return@f x`: a jump out of what is not the closest function has a name.
fn leave(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Return, role, node);
    let label = node.child_by_field_name("label");
    let text = label.map_or(if LAMBDA.get() { "^" } else { "" }, |l| cx.text(l));
    if !text.is_empty() {
        cx.name(id, text);
    }
    all(cx, named(node).into_iter().filter(|n| Some(*n) != label).collect(), Role::Value);
    cx.close();
}

// ------------------------------------------------------------------ dispatch

fn dispatch(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, valued: bool) {
    match node.kind() {
        // Transparent wrappers, and loose pieces of a broken file.
        "parenthesized_expression" | "value_arguments" | "value_argument" | "function_body" | "interpolation" | "when_entry"
        | "when_subject" | "delegation_specifiers" | "delegation_specifier" | "explicit_delegation" | "property_delegate"
        | "class_parameters" | "class_parameter" | "primary_constructor" | "function_value_parameters" | "parameter" | "lambda_parameters"
        | "variable_declaration" | "multi_variable_declaration" | "catch_block" | "finally_block" | "type_arguments" | "type_projection"
        | "type_parameters" | "type_parameter" | "type_constraints" | "type_constraint" | "constructor_invocation"
        | "constructor_delegation_call" | "getter" | "setter" => {
            for part in named(node) {
                cx.nested(role, part, |cx| dispatch(cx, part, role, valued));
            }
        }
        "annotated_expression" => {
            for part in named(node).into_iter().filter(|n| n.kind() != "annotation") {
                cx.nested(role, part, |cx| dispatch(cx, part, role, valued));
            }
        }
        "modifiers" | "parameter_modifiers" | "type_modifiers" | "type_parameter_modifiers" | "variance_modifier" | "use_site_target"
        | "escape_sequence" | "string_content" | "shebang" | "package_header" | "qualified_identifier" | "label" => {}
        "annotation" | "file_annotation" => {
            if role == Role::Child {
                decorator(cx, node, role);
            }
        }
        "block" | "class_body" | "enum_class_body" => {
            cx.open(Kind::Block, role, node);
            all(cx, named(node), Role::Child);
            cx.close();
        }

        // Declarations.
        "import" => import(cx, node, role),
        "class_declaration" | "object_declaration" | "companion_object" => fenced(false, || class(cx, node, role)),
        "function_declaration" | "anonymous_function" => function(cx, node, role, false),
        "property_declaration" => property(cx, node, role, false),
        "secondary_constructor" => secondary(cx, node, ""),
        "enum_entry" => entry(cx, node, ""),
        "anonymous_initializer" => {
            cx.open(Kind::Block, role, node);
            all(cx, of_kind(node, "block").into_iter().flat_map(named).collect(), Role::Child);
            cx.close();
        }
        "type_alias" => {
            let id = cx.open(Kind::Class, role, node);
            label(cx, id, node.child_by_field_name("type"));
            cx.op(id, Op::Alias);
            cx.flag(id, flags(cx, node));
            decorators(cx, node);
            type_params(cx, node);
            if let Some(ty) = after(node, "=") {
                written(cx, ty, Role::Type);
            }
            cx.close();
        }

        // Control.
        "if_expression" => an_if(cx, node, role, valued),
        "when_expression" => a_when(cx, node, role, valued),
        "try_expression" => a_try(cx, node, role, valued),
        "for_statement" | "while_statement" | "do_while_statement" => labeled(cx, node, role, |cx, role| a_loop(cx, node, role)),
        "range_test" => {
            let id = cx.open(Kind::Unary, role, node);
            cx.op(id, if has_token(node, "!in") { Op::NotIn } else { Op::In });
            must(cx, node, named(node).first().copied(), Role::Value);
            cx.close();
        }
        "type_test" => negated(cx, node, role, has_token(node, "!is"), |cx, role| match type_of(node) {
            Some(ty) => written(cx, ty, role),
            None => must(cx, node, None, role),
        }),
        "return_expression" => leave(cx, node, role),
        "throw_expression" => {
            cx.open(Kind::Throw, role, node);
            all(cx, named(node), Role::Value);
            cx.close();
        }
        "labeled_expression" => {
            let name = child(node, "label").map_or("", |l| cx.text(l).trim_end_matches('@'));
            let inner = named(node).into_iter().find(|n| n.kind() != "label");
            // `break@outer` is a label and a name for the grammar.
            if matches!(name, "break" | "continue") {
                let id = cx.open(if name == "break" { Kind::Break } else { Kind::Continue }, role, node);
                label(cx, id, inner);
                return cx.close();
            }
            let id = cx.open(Kind::Label, role, node);
            cx.name(id, name);
            if let Some(inner) = inner {
                value(cx, inner, Role::Body);
            }
            cx.close();
        }
        "annotated_lambda" => {
            let Some(inner) = child(node, "lambda_literal") else { return must(cx, node, None, role) };
            match child(node, "label") {
                Some(name) => {
                    let id = cx.open(Kind::Label, role, node);
                    let text = cx.text(name).trim_end_matches('@');
                    cx.name(id, text);
                    visit(cx, inner, Role::Body);
                    cx.close();
                }
                None => lambda(cx, inner, role),
            }
        }

        // Names and access.
        "identifier" => word(cx, node, role),
        "this_expression" => outer(cx, node, role, Kind::This),
        "super_expression" => outer(cx, node, role, Kind::Super),
        "navigation_expression" => navigation(cx, node, role),
        "callable_reference" => reference(cx, node, role),
        "index_expression" => {
            cx.open(Kind::Index, role, node);
            let mut parts = named(node).into_iter();
            must(cx, node, parts.next(), Role::Object);
            all(cx, parts.collect(), Role::Index);
            cx.close();
        }

        // Calls.
        "call_expression" => call(cx, node, role),
        "object_literal" => {
            let specifiers = above(node);
            let id = cx.open(Kind::Call, role, node);
            cx.flag(id, flag::NEW);
            match child(node, "class_body") {
                Some(body) => unnamed(cx, body, |cx| bases(cx, &specifiers)),
                None => must(cx, node, None, Role::Callee),
            }
            for one in specifiers.iter().filter(|s| s.kind() == "constructor_invocation") {
                arguments(cx, *one);
            }
            cx.close();
        }
        "infix_expression" => infix(cx, node, role),
        "lambda_literal" => lambda(cx, node, role),

        // Operators.
        "assignment" => {
            let sign = node.child_by_field_name("operator").map_or("=", |o| o.kind());
            assign(cx, node, operator(sign), false, role);
            must(cx, node, node.child_by_field_name("left"), Role::Target);
            must(cx, node, node.child_by_field_name("right"), Role::Value);
            cx.close();
        }
        "unary_expression" => {
            let sign = node.child_by_field_name("operator").map_or("", |o| o.kind());
            let inner = node.child_by_field_name("argument");
            if matches!(sign, "++" | "--") {
                assign(cx, node, if sign == "++" { Op::Add } else { Op::Sub }, valued, role);
                must(cx, node, inner, Role::Target);
                let one = cx.leaf(Kind::Literal, Role::Value, node, "1");
                cx.op(one, Op::Int);
                return cx.close();
            }
            let id = cx.open(Kind::Unary, role, node);
            cx.op(id, match sign {
                "!" => Op::Not,
                "-" => Op::Neg,
                "!!" => Op::NonNull,
                _ => Op::Pos,
            });
            must(cx, node, inner, Role::Value);
            cx.close();
        }
        "binary_expression" => binary(cx, node, role, operator(node.child_by_field_name("operator").map_or("", |o| o.kind()))),
        "in_expression" => binary(cx, node, role, if has_token(node, "!in") { Op::NotIn } else { Op::In }),
        "is_expression" => negated(cx, node, role, has_token(node, "!is"), |cx, role| binary(cx, node, role, Op::InstanceOf)),
        "as_expression" => {
            let id = cx.open(Kind::Cast, role, node);
            if has_token(node, "as?") {
                cx.flag(id, flag::OPTIONAL);
            }
            match node.child_by_field_name("right") {
                Some(ty) => written(cx, ty, Role::Type),
                None => must(cx, node, None, Role::Type),
            }
            must(cx, node, node.child_by_field_name("left"), Role::Value);
            cx.close();
        }
        "spread_expression" => {
            cx.open(Kind::Spread, role, node);
            must(cx, node, named(node).first().copied(), Role::Value);
            cx.close();
        }
        "range_expression" => {
            let id = cx.open(Kind::Range, role, node);
            if !has_token(node, "..<") {
                cx.flag(id, flag::INCLUSIVE);
            }
            let parts = named(node);
            must(cx, node, parts.first().copied(), Role::Lo);
            must(cx, node, parts.get(1).copied(), Role::Hi);
            cx.close();
        }

        // Literals.
        "string_literal" | "multiline_string_literal" => text(cx, node, role),
        "character_literal" => {
            cx.literal(role, node, Op::Char);
        }
        "number_literal" => {
            cx.literal(role, node, Op::Int);
        }
        "float_literal" => {
            cx.literal(role, node, Op::Float);
        }
        "collection_literal" => {
            cx.open(Kind::List, role, node);
            for part in named(node) {
                value(cx, part, Role::Child);
            }
            cx.close();
        }
        kind if is_type(kind) => written(cx, node, role),
        _ => cx.opaque(role, node, |cx| all(cx, named(node), Role::Child)),
    }
}
