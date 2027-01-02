//! Swift for the universal tree.
//!
//! Choices the contract leaves open:
//! - `extension A` is a `Class` with `Impl`; what its `where` says of a name that
//!   the declaration does not introduce is a `TypeParam` with `HELD`;
//! - in the bounds of a type parameter, `S.Element == Int` is `.Element==Int`;
//! - a stored property is a `Let`; one with code is only its `ACCESSOR` functions;
//!   `willSet` and `didSet` are `ACCESSOR` functions beside the `Let`;
//! - the word callers write before an argument, when it is not the name of the
//!   parameter, is its `Key`: `_ a: Int`, `for a: Int`;
//! - an initializer is called `init`, a subscript `subscript`;
//! - a case with values is a `STATIC` function without a body, one without is a `Let`;
//! - `if let a = b` is a `Let` as a condition, `if case p = b` one whose target is
//!   a pattern; `guard c else` is an `If` on `not c`;
//! - in a pattern, `let a` is an `Item` that takes anything, and `.a(b)` a `Composite`;
//! - `{ $0 + 1 }` has the parameters it names, and `\.a` is `{ $0.a }`;
//! - `try e` is `e`, `try? e` a `Try` that gives `nil`, `try! e` is `e!`;
//! - `a &+ b` is `a + b` that has a name, `&+`; an operator the project declares
//!   is a `Call` of it;
//! - precedence groups and declarations of operators leave nothing.
#![forbid(unsafe_code)]

#[doc(hidden)]
pub mod easier;
mod express;
mod pattern;

use express::{value, visit};
use sci_uast::{flag, fuel, has_token, named, ts, Adapter, Cx, Kind, Lang, NodeId, Op, Role, Tree};

pub struct Swift;

impl Adapter for Swift {
    fn grammar(&self) -> ts::Language {
        tree_sitter_swift::LANGUAGE.into()
    }

    fn lang(&self) -> Lang {
        Lang::Swift
    }

    fn read(&self, source: &str) -> Tree {
        let tree = AsWritten.read(source);
        if tree.unread.is_empty() {
            return tree;
        }
        let Some(code) = easier::easier(source) else { return tree };
        let mut again = AsWritten.read(&code);
        let bytes = |t: &Tree| (t.coverage().unread_bytes, t.unread.len());
        if bytes(&again) < bytes(&tree) {
            again.fit(source);
            again
        } else {
            tree
        }
    }

    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>) {
        AsWritten.module(cx, root);
    }
}

struct AsWritten;

impl Adapter for AsWritten {
    fn grammar(&self) -> ts::Language {
        Swift.grammar()
    }

    fn lang(&self) -> Lang {
        Lang::Swift
    }

    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>) {
        if root.is_error() {
            visit(cx, root, Role::Child);
        } else {
            sequence(cx, &named(root), false);
        }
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

/// The first thing after the sign `sign`.
fn after<'t>(node: ts::Node<'t>, sign: &str) -> Option<ts::Node<'t>> {
    tokens(node).into_iter().skip_while(|n| n.kind() != sign).nth(1)
}

/// A word that says all by itself: `self`, `break`.
fn bare(cx: &mut Cx<'_>, kind: Kind, role: Role, node: ts::Node<'_>) {
    cx.open(kind, role, node);
    cx.close();
}

/// A name, without the quotes that let it be a word of the language.
fn plain<'s>(cx: &Cx<'s>, node: ts::Node<'_>) -> &'s str {
    cx.text(node).trim_matches('`')
}

fn name(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let text = plain(cx, node);
    cx.leaf(Kind::Name, role, node, text);
}

fn label(cx: &mut Cx<'_>, id: NodeId, node: Option<ts::Node<'_>>) {
    let text = node.map_or("", |n| plain(cx, n));
    cx.name(id, text);
}

// --------------------------------------------------------------------- types

fn is_type(kind: &str) -> bool {
    matches!(
        kind,
        "user_type"
            | "array_type"
            | "dictionary_type"
            | "optional_type"
            | "tuple_type"
            | "function_type"
            | "opaque_type"
            | "existential_type"
            | "metatype"
            | "protocol_composition_type"
            | "bracket_qualified_type"
            | "suppressed_constraint"
            | "type_pack_expansion"
            | "type_parameter_pack"
    )
}

/// A type as written: no attribute, no comment, a space only between two words.
fn spell(cx: &Cx<'_>, node: ts::Node<'_>) -> String {
    let mut out = String::new();
    let mut add = |text: &str| {
        let words = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        if words(out.chars().next_back()) && words(text.chars().next()) {
            out.push(' ');
        }
        out.push_str(text);
    };
    let mut stack = vec![(node.start_byte(), node)];
    while let Some((from, node)) = stack.pop() {
        // The `throws` of `throws(E)` and `async` have no node of their own.
        add(cx.source.get(from..node.start_byte()).unwrap_or("").trim());
        if matches!(node.kind(), "attribute" | "parameter_modifiers" | "type_modifiers") || node.kind().contains("comment") {
            continue;
        }
        if node.child_count() == 0 {
            add(plain(cx, node));
            continue;
        }
        let mut cursor = node.walk();
        let (start, mut end) = (stack.len(), node.start_byte());
        for part in node.children(&mut cursor) {
            stack.push((end, part));
            end = part.end_byte();
        }
        stack[start..].reverse();
    }
    out
}

fn written(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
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
    let mut out = Vec::new();
    let mut stack = vec![(node, node.kind() == "function_type")];
    while let Some((node, function)) = stack.pop() {
        for part in named(node) {
            // `(A) -> B` is made of `A` and `B`.
            if matches!(part.kind(), "type_arguments" | "tuple_type_item") || function && part.kind() == "tuple_type" {
                stack.push((part, false));
            } else if is_type(part.kind()) {
                out.push(part);
            }
        }
    }
    out.sort_by_key(|n| n.start_byte());
    out
}

fn type_arguments(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    for ty in of_kind(node, "type_arguments").into_iter().flat_map(named).filter(|n| is_type(n.kind())) {
        written(cx, ty, Role::Type);
    }
}

/// The type behind the `:` of a property.
fn annotated<'t>(node: ts::Node<'t>) -> Option<ts::Node<'t>> {
    named(node).into_iter().find(|n| is_type(n.kind()))
}

/// `a.b` where a type stands and a value is meant.
fn path(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let mut names = of_kind(node, "type_identifier");
    let Some(last) = names.pop() else {
        let text = spell(cx, node);
        cx.leaf(Kind::Name, role, node, &text);
        return;
    };
    fn part(cx: &mut Cx<'_>, node: ts::Node<'_>, mut before: Vec<ts::Node<'_>>, last: ts::Node<'_>, role: Role) {
        let Some(next) = before.pop() else { return name(cx, last, role) };
        let id = cx.b.open(Kind::Member, role, node.start_byte(), last.end_byte());
        label(cx, id, Some(last));
        cx.nested(Role::Object, next, |cx| part(cx, node, before, next, Role::Object));
        cx.close();
    }
    part(cx, node, names, last, role);
}

// -------------------------------------------------------------- declarations

fn modifiers<'t>(node: ts::Node<'t>) -> Vec<ts::Node<'t>> {
    of_kind(node, "modifiers").into_iter().flat_map(named).chain(named(node).into_iter().filter(|n| n.kind() == "attribute" || n.kind().ends_with("_modifier"))).collect()
}

fn flags(cx: &Cx<'_>, node: ts::Node<'_>) -> u16 {
    let mut out = 0;
    for modifier in modifiers(node) {
        out |= match cx.text(modifier) {
            "private" | "fileprivate" => flag::PRIVATE,
            "static" | "class" => flag::STATIC,
            _ => 0,
        };
    }
    out
}

fn decorators(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    for attribute in modifiers(node).into_iter().filter(|m| m.kind() == "attribute") {
        decorator(cx, attribute, Role::Decorator);
    }
}

/// `@State`, `@Option(name: .short)`
fn decorator(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let Some(ty) = child(node, "user_type") else { return };
    let id = cx.open(Kind::Decorator, role, node);
    let spelled = spell(cx, ty);
    let spelled = spelled.split('<').next().unwrap_or("");
    cx.name(id, spelled);
    path(cx, ty, Role::Callee);
    type_arguments(cx, ty);
    // What the compiler reads is no expression.
    if spelled.starts_with(char::is_uppercase) {
        let parts = tokens(node);
        for (i, part) in parts.iter().enumerate().filter(|(_, p)| p.is_named() && **p != ty) {
            let before = i.checked_sub(2).map(|i| parts[i]).filter(|_| parts[i - 1].kind() == ":");
            match before {
                _ if parts.get(i + 1).is_some_and(|n| n.kind() == ":") => {}
                Some(before) => {
                    let id = cx.b.open(Kind::NamedArg, Role::Arg, before.start_byte(), part.end_byte());
                    label(cx, id, Some(before));
                    value(cx, *part, Role::Value);
                    cx.close();
                }
                None => value(cx, *part, Role::Arg),
            }
        }
    }
    cx.close();
}

/// `<A: B, C>`, and what `where` says of them, or of names known from elsewhere.
fn type_params(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let lists = of_kind(node, "type_parameters");
    let more: Vec<_> = lists.iter().copied().chain([node]).flat_map(|n| of_kind(n, "type_constraints")).flat_map(|c| of_kind(c, "type_constraint")).flat_map(named).collect();
    // What a constraint is about: `S` and `.Element`.
    let about = |cx: &Cx<'_>, c: ts::Node<'_>| {
        let whole = c.child_by_field_name("constrained_type").map_or(String::new(), |n| spell(cx, n));
        let (own, rest) = whole.split_at(whole.find('.').unwrap_or(whole.len()));
        (own.to_owned(), rest.to_owned())
    };
    let bound = |cx: &mut Cx<'_>, c: ts::Node<'_>| {
        let Some(ty) = named(c).into_iter().rfind(|n| is_type(n.kind())) else { return };
        let same = c.kind() == "equality_constraint";
        let rest = about(cx, c).1;
        if rest.is_empty() && !same {
            return written(cx, ty, Role::Child);
        }
        let id = cx.open(Kind::Type, Role::Child, c);
        let text = format!("{rest}{}{}", if same { "==" } else { ":" }, spell(cx, ty));
        cx.name(id, &text);
        written(cx, ty, Role::Child);
        cx.close();
    };
    let mut own = Vec::new();
    for param in lists.into_iter().flat_map(|l| of_kind(l, "type_parameter")) {
        let id = cx.open(Kind::Type, Role::TypeParam, param);
        let head = named(param).into_iter().find(|n| matches!(n.kind(), "type_identifier" | "type_parameter_pack"));
        let text = head.map_or(String::new(), |n| spell(cx, n)).trim_start_matches("each ").to_owned();
        cx.name(id, &text);
        for ty in named(param).into_iter().filter(|n| Some(*n) != head && is_type(n.kind())) {
            written(cx, ty, Role::Child);
        }
        for c in &more {
            if about(cx, *c).0 == text {
                bound(cx, *c);
            }
        }
        cx.close();
        own.push(text);
    }
    for (i, c) in more.iter().enumerate() {
        let of = about(cx, *c).0;
        if own.contains(&of) {
            continue;
        }
        let id = cx.open(Kind::Type, Role::TypeParam, *c);
        cx.name(id, &of);
        cx.flag(id, flag::HELD);
        for c in &more[i..] {
            if about(cx, *c).0 == of {
                bound(cx, *c);
            }
        }
        cx.close();
        own.push(of);
    }
}

fn class(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Class, role, node);
    let head = node.child_by_field_name("name");
    let text = head.map_or(String::new(), |n| spell(cx, n));
    // `extension [Int]`, `extension Array<Int>`
    let text = match text.strip_prefix('[') {
        Some(rest) if rest.contains(':') => "Dictionary",
        Some(_) => "Array",
        None => text.split('<').next().unwrap_or(""),
    };
    cx.name(id, text);
    let word = node.child_by_field_name("declaration_kind").map_or("", |n| cx.text(n));
    cx.op(
        id,
        match word {
            "enum" => Op::Enum,
            "extension" => Op::Impl,
            "protocol" => Op::Interface,
            _ => Op::Struct,
        },
    );
    cx.flag(id, flags(cx, node) & flag::PRIVATE);
    decorators(cx, node);
    type_params(cx, node);
    for base in of_kind(node, "inheritance_specifier") {
        for ty in named(base).into_iter().filter(|n| is_type(n.kind())) {
            written(cx, ty, Role::Base);
        }
    }
    if let Some(ty) = head.filter(|n| is_type(n.kind()) && !type_parts(*n).is_empty()) {
        written(cx, ty, Role::Type);
    }
    if let Some(body) = node.child_by_field_name("body") {
        cx.open(Kind::Block, Role::Body, body);
        sequence(cx, &named(body), true);
        cx.close();
    }
    cx.close();
}

/// `case a = 1, b(Int, c: String)`
fn cases(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let parts = tokens(node);
    for (i, part) in parts.iter().enumerate() {
        if part.kind() != "simple_identifier" || i > 0 && !matches!(parts[i - 1].kind(), "case" | ",") {
            continue;
        }
        let rest: Vec<_> = parts[i + 1..].iter().take_while(|n| n.kind() != ",").copied().collect();
        let end = rest.iter().rfind(|n| n.is_named()).map_or(part.end_byte(), |n| n.end_byte());
        let held = rest.iter().find(|n| n.kind() == "enum_type_parameters");
        if let Some(list) = held {
            let id = cx.b.open(Kind::Function, role, part.start_byte(), end);
            label(cx, id, Some(*part));
            cx.flag(id, flag::STATIC | flag::METHOD | flag::DECLARATION);
            carried(cx, *list);
            cx.close();
            continue;
        }
        let id = cx.b.open(Kind::Let, role, part.start_byte(), end);
        cx.flag(id, flag::STATIC | flag::VALUED);
        name(cx, *part, Role::Target);
        if let Some(given) = rest.iter().position(|n| n.kind() == "=").and_then(|i| rest.get(i + 1)) {
            value(cx, *given, Role::Value);
        }
        cx.close();
    }
}

/// `(Int, c: String = "")`
fn carried(cx: &mut Cx<'_>, list: ts::Node<'_>) {
    let parts = tokens(list);
    let mut from = 1;
    while from < parts.len() {
        let to = parts[from..].iter().position(|n| n.kind() == ",").map_or(parts.len() - 1, |i| from + i).max(from);
        let one = &parts[from..to];
        from = to + 1;
        let Some(ty) = one.iter().find(|n| is_type(n.kind())) else { continue };
        let words: Vec<_> = one.iter().filter(|n| matches!(n.kind(), "simple_identifier" | "wildcard_pattern") && n.end_byte() <= ty.start_byte()).copied().collect();
        let id = cx.b.open(Kind::Param, Role::Param, one[0].start_byte(), one[one.len() - 1].end_byte());
        label(cx, id, words.last().copied());
        if words.is_empty() {
            let at = ty.start_byte();
            symbol(cx, at, at, "_");
        }
        written(cx, *ty, Role::Type);
        if let Some(given) = one.iter().position(|n| n.kind() == "=").and_then(|i| one.get(i + 1)) {
            value(cx, *given, Role::Default);
        }
        cx.close();
    }
}

fn symbol(cx: &mut Cx<'_>, start: usize, end: usize, text: &str) {
    let id = cx.b.leaf(Kind::Literal, Role::Key, start, end, text);
    cx.op(id, Op::Symbol);
}

/// `(for a: Int = 0, _ b: inout [Int], c: Int...)`
fn parameters(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let parts = tokens(node);
    for (i, param) in parts.iter().enumerate().filter(|(_, n)| n.kind() == "parameter") {
        let id = cx.open(Kind::Param, Role::Param, *param);
        let mut words = of_kind(*param, "simple_identifier");
        label(cx, id, words.pop());
        for modifier in named(*param).into_iter().filter(|n| n.kind() == "parameter_modifiers") {
            if cx.text(modifier).split_whitespace().any(|w| w == "inout") {
                cx.op(id, Op::RefMut);
            }
        }
        if parts.get(i + 1).is_some_and(|n| n.kind() == "...") || has_token(*param, "...") || cx.text(*param).ends_with("...") {
            cx.flag(id, flag::VARIADIC);
        }
        for attribute in parts[..i].iter().rev().take_while(|n| n.kind() == "attribute") {
            decorator(cx, *attribute, Role::Decorator);
        }
        if let Some(word) = words.first() {
            let text = plain(cx, *word);
            symbol(cx, word.start_byte(), word.end_byte(), text);
        }
        if let Some(ty) = named(*param).into_iter().find(|n| is_type(n.kind())) {
            written(cx, ty, Role::Type);
        }
        let given = parts[i + 1..].iter().take_while(|n| !matches!(n.kind(), "parameter" | "," | ")")).skip_while(|n| n.kind() != "=").nth(1);
        if let Some(given) = given {
            value(cx, *given, Role::Default);
        }
        cx.close();
    }
}

/// The type after the parameters: `-> Int`.
fn result<'t>(node: ts::Node<'t>) -> Option<ts::Node<'t>> {
    let parts = tokens(node);
    parts.iter().skip_while(|n| n.kind() != "->").find(|n| is_type(n.kind())).copied()
}

fn function(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, member: bool) {
    let id = cx.open(Kind::Function, role, node);
    let head = node.child_by_field_name("name").or_else(|| child(node, "simple_identifier"));
    match node.kind() {
        "init_declaration" => cx.name(id, "init"),
        "deinit_declaration" => cx.name(id, "deinit"),
        _ => label(cx, id, head),
    }
    let making = node.kind() == "init_declaration";
    cx.flag(id, flags(cx, node) | if member { flag::METHOD } else { 0 } | if making { flag::CONSTRUCTOR } else { 0 });
    if has_token(node, "async") {
        cx.flag(id, flag::ASYNC);
    }
    if has_token(node, "throws") || has_token(node, "rethrows") {
        cx.flag(id, flag::THROW);
    }
    decorators(cx, node);
    type_params(cx, node);
    parameters(cx, node);
    let gives = result(node);
    if let Some(ty) = gives {
        written(cx, ty, Role::Type);
    }
    let gives = gives.is_some_and(|ty| !matches!(cx.text(ty), "Void" | "()"));
    match child(node, "function_body") {
        Some(body) => body_of(cx, body, child(body, "statements"), if gives { Tail::Return } else { Tail::Drop }),
        None => match child(node, "statements") {
            Some(list) => body_of(cx, list, Some(list), if gives { Tail::Return } else { Tail::Drop }),
            None => cx.flag(id, flag::DECLARATION),
        },
    }
    cx.close();
}

/// What the only statement of a body is for.
#[derive(Clone, Copy, PartialEq)]
enum Tail {
    Drop,
    Value,
    /// Where nothing says whether a value is awaited: a call gives one, not an `if`.
    Lambda,
    Return,
}

fn body_of(cx: &mut Cx<'_>, at: ts::Node<'_>, list: Option<ts::Node<'_>>, tail: Tail) {
    cx.open(Kind::Block, Role::Body, at);
    statements(cx, &list.map(named).unwrap_or_default(), tail);
    cx.close();
}

fn statements(cx: &mut Cx<'_>, nodes: &[ts::Node<'_>], tail: Tail) {
    match (nodes, tail) {
        ([one], Tail::Value) => value(cx, *one, Role::Child),
        ([one], Tail::Lambda | Tail::Return) if express::gives(cx, *one, tail == Tail::Return, 0) => {
            cx.open(Kind::Return, Role::Child, *one);
            value(cx, *one, Role::Value);
            cx.close();
        }
        _ => sequence(cx, nodes, false),
    }
}

/// Statements or members one after the other: `#if` holds those until its
/// `#endif`, and a label the loop that follows it.
fn sequence(cx: &mut Cx<'_>, nodes: &[ts::Node<'_>], member: bool) {
    let word = |cx: &Cx<'_>, n: ts::Node<'_>| match n.kind() {
        "directive" => cx.text(n).split_whitespace().next().unwrap_or("").to_owned(),
        _ => String::new(),
    };
    let mut i = 0;
    while i < nodes.len() {
        let node = nodes[i];
        i += 1;
        match node.kind() {
            "directive" if word(cx, node) == "#if" => {
                // Where each branch starts, and the end.
                let (mut marks, mut depth, mut end) = (vec![i - 1], 0, nodes.len());
                for (j, other) in nodes.iter().enumerate().skip(i) {
                    match word(cx, *other).as_str() {
                        "#if" => depth += 1,
                        "#endif" if depth == 0 => {
                            end = j;
                            break;
                        }
                        "#endif" => depth -= 1,
                        "#else" | "#elseif" if depth == 0 => marks.push(j),
                        _ => {}
                    }
                }
                branches(cx, nodes, &marks, end, member);
                i = end + 1;
            }
            "directive" => {}
            "statement_label" => {
                let Some(next) = nodes.get(i) else { continue };
                let id = cx.b.open(Kind::Label, Role::Child, node.start_byte(), next.end_byte());
                let text = cx.text(node).trim_end_matches(':').trim();
                cx.name(id, text);
                cx.open(Kind::Block, Role::Body, *next);
                visit(cx, *next, Role::Child);
                cx.close();
                cx.close();
                i += 1;
            }
            _ if member => cx.nested(Role::Child, node, |cx| a_member(cx, node)),
            _ => visit(cx, node, Role::Child),
        }
    }
}

fn branches(cx: &mut Cx<'_>, nodes: &[ts::Node<'_>], marks: &[usize], end: usize, member: bool) {
    let mut opened = 0;
    let last = nodes.get(end).or(nodes.last()).map_or(0, |n| n.end_byte());
    for (i, mark) in marks.iter().enumerate() {
        let at = nodes[*mark];
        let text = cx.text(at).trim();
        let inside = &nodes[mark + 1..marks.get(i + 1).copied().unwrap_or(end)];
        let to = inside.last().map_or(at.end_byte(), |n| n.end_byte());
        let role = if i == 0 { Role::Child } else { Role::Else };
        let role = if text.starts_with("#else") && !text.starts_with("#elseif") {
            role
        } else {
            let id = cx.b.open(Kind::If, role, at.start_byte(), last);
            cx.op(id, Op::Preproc);
            opened += 1;
            let asked: String = text.split_once(char::is_whitespace).map_or("", |t| t.1).split_whitespace().collect();
            cx.leaf(Kind::Name, Role::Cond, at, &asked);
            Role::Then
        };
        cx.b.open(Kind::Block, role, at.end_byte(), to);
        cx.nested(Role::Child, at, |cx| sequence(cx, inside, member));
        cx.close();
    }
    for _ in 0..opened {
        cx.close();
    }
}

fn a_member(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    match node.kind() {
        "function_declaration" | "protocol_function_declaration" | "init_declaration" | "deinit_declaration" => function(cx, node, Role::Child, true),
        "property_declaration" | "protocol_property_declaration" => property(cx, node, Role::Child, true),
        _ => express::dispatch(cx, node, Role::Child, false),
    }
}

/// `let a = 1, b: Int`, `var c: Int { … }`: each name with its type, value and code.
fn property(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, member: bool) {
    let fixed = child(node, "value_binding_pattern").is_some_and(|n| cx.text(n) == "let");
    let extra = flags(cx, node) | if fixed { flag::VALUED } else { 0 };
    let parts = tokens(node);
    let starts: Vec<_> = (0..parts.len()).filter(|i| parts[*i].kind() == "pattern" && !matches!(parts[i.saturating_sub(1)].kind(), "=" | ":")).collect();
    for (i, from) in starts.iter().enumerate() {
        let group = &parts[*from..starts.get(i + 1).copied().unwrap_or(parts.len())];
        let ty = group.iter().find(|n| n.kind() == "type_annotation").copied().and_then(annotated);
        let given = group.iter().position(|n| n.kind() == "=").and_then(|i| group.get(i + 1)).copied();
        let code = group.iter().find(|n| n.kind() == "computed_property").copied();
        let watch = group.iter().find(|n| n.kind() == "willset_didset_block").copied();
        let (start, end) = if starts.len() == 1 {
            (node.start_byte(), node.end_byte())
        } else {
            let end = group.iter().rfind(|n| n.kind() != ",").map_or(group[0].end_byte(), |n| n.end_byte());
            (if i == 0 { node.start_byte() } else { group[0].start_byte() }, end)
        };
        if let Some(code) = code {
            let head = Head { node, name: Some(group[0]), ty, flags: flags(cx, node) | flag::ACCESSOR | if member { flag::METHOD } else { 0 } };
            accessors(cx, &head, code, role);
            continue;
        }
        // `{ get set }`: a promise.
        let id = cx.b.open(Kind::Let, role, start, end);
        cx.flag(id, extra | if node.kind() == "protocol_property_declaration" { flag::DECLARATION } else { 0 });
        if i == 0 {
            decorators(cx, node);
        }
        pattern::targets(cx, group[0]);
        if let Some(ty) = ty {
            written(cx, ty, Role::Type);
        }
        if let Some(given) = given {
            value(cx, given, Role::Value);
        }
        cx.close();
        for clause in watch.map(named).unwrap_or_default().into_iter().filter(|c| c.kind().ends_with("_clause")) {
            let id = cx.open(Kind::Function, role, clause);
            pattern::called(cx, id, group[0]);
            cx.flag(id, flag::ACCESSOR | extra & !flag::VALUED | if member { flag::METHOD } else { 0 });
            let other = if clause.kind() == "willset_clause" { "newValue" } else { "oldValue" };
            received(cx, clause, other, ty);
            body_of(cx, clause, child(clause, "statements"), Tail::Drop);
            cx.close();
        }
    }
}

/// What the accessors of one property have in common.
struct Head<'t> {
    node: ts::Node<'t>,
    name: Option<ts::Node<'t>>,
    ty: Option<ts::Node<'t>>,
    flags: u16,
}

/// The value a setter gets, whether it gives it a name or not.
fn received(cx: &mut Cx<'_>, clause: ts::Node<'_>, other: &str, ty: Option<ts::Node<'_>>) {
    let own = child(clause, "simple_identifier");
    let at = own.map_or((clause.start_byte(), clause.start_byte()), |n| (n.start_byte(), n.end_byte()));
    let id = cx.b.open(Kind::Param, Role::Param, at.0, at.1);
    let text = own.map_or(other, |n| plain(cx, n));
    cx.name(id, text);
    if let Some(ty) = ty {
        written(cx, ty, Role::Type);
    }
    cx.close();
}

fn accessors(cx: &mut Cx<'_>, head: &Head<'_>, code: ts::Node<'_>, role: Role) {
    let subscript = head.node.kind() == "subscript_declaration";
    let open = |cx: &mut Cx<'_>, at: ts::Node<'_>, setter: bool, body: Option<ts::Node<'_>>| {
        let id = cx.open(Kind::Function, role, at);
        match head.name {
            Some(name) => pattern::called(cx, id, name),
            None => cx.name(id, "subscript"),
        }
        cx.flag(id, head.flags);
        if at != head.node && child(at, "getter_specifier").is_some_and(|g| has_token(g, "async")) {
            cx.flag(id, flag::ASYNC);
        }
        if at != head.node && child(at, "getter_specifier").is_some_and(|g| has_token(g, "throws") || has_token(g, "rethrows")) {
            cx.flag(id, flag::THROW);
        }
        decorators(cx, head.node);
        if subscript {
            type_params(cx, head.node);
            parameters(cx, head.node);
        }
        if setter {
            received(cx, at, "newValue", head.ty);
        } else if let Some(ty) = head.ty {
            written(cx, ty, Role::Type);
        }
        match body {
            Some(at) => body_of(cx, at, child(at, "statements"), if setter { Tail::Drop } else { Tail::Return }),
            None => cx.flag(id, flag::DECLARATION),
        }
        cx.close();
    };
    let own: Vec<_> = named(code).into_iter().filter(|n| matches!(n.kind(), "computed_getter" | "computed_setter" | "computed_modify")).collect();
    // `{ get }` in a protocol.
    if own.iter().all(|n| child(*n, "statements").is_none() && !has_token(*n, "{")) && child(code, "statements").is_none() && !own.is_empty() {
        return open(cx, head.node, false, None);
    }
    if own.is_empty() {
        return open(cx, head.node, false, Some(code));
    }
    for one in &own {
        let whole = own.len() == 1 && one.kind() == "computed_getter";
        open(cx, if whole { head.node } else { *one }, one.kind() != "computed_getter", Some(*one));
    }
}

fn subscript(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let head = Head { node, name: None, ty: result(node), flags: flags(cx, node) | flag::METHOD | flag::ACCESSOR };
    match child(node, "computed_property") {
        Some(code) => accessors(cx, &head, code, role),
        None => {
            let id = cx.open(Kind::Function, role, node);
            cx.name(id, "subscript");
            cx.flag(id, head.flags | flag::DECLARATION);
            type_params(cx, node);
            parameters(cx, node);
            if let Some(ty) = head.ty {
                written(cx, ty, Role::Type);
            }
            cx.close();
        }
    }
}

/// `typealias A<B> = C`, `associatedtype A: B = C`
fn alias(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Class, role, node);
    label(cx, id, node.child_by_field_name("name"));
    cx.op(id, Op::Alias);
    cx.flag(id, flags(cx, node) & flag::PRIVATE);
    let promise = node.kind() == "associatedtype_declaration";
    if promise {
        cx.flag(id, flag::DECLARATION);
    }
    type_params(cx, node);
    let given = after(node, "=").filter(|n| is_type(n.kind()));
    if let Some(bound) = after(node, ":").filter(|n| promise && is_type(n.kind()) && Some(*n) != given) {
        written(cx, bound, Role::Base);
    }
    if let Some(ty) = given {
        written(cx, ty, Role::Type);
    }
    cx.close();
}

/// `import A.B`, `import class A.B`
fn import(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let whole = child(node, "identifier");
    let text = whole.map_or(String::new(), |n| cx.spelled(n));
    let one = ["class", "struct", "enum", "protocol", "func", "var", "let", "typealias"].iter().any(|w| has_token(node, w));
    let (module, what) = match text.rsplit_once('.') {
        Some((module, what)) if one => (module, what),
        _ => (text.as_str(), "*"),
    };
    let id = cx.open(Kind::Import, role, node);
    cx.name(id, module);
    let id = cx.open(Kind::ImportName, Role::Child, whole.unwrap_or(node));
    cx.name(id, what);
    cx.close();
    cx.close();
}

/// `macro a(b: Int) = …`
fn macro_declaration(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Function, role, node);
    label(cx, id, child(node, "simple_identifier"));
    cx.flag(id, flag::MACRO | flag::DECLARATION);
    type_params(cx, node);
    parameters(cx, node);
    if let Some(ty) = result(node) {
        written(cx, ty, Role::Type);
    }
    cx.close();
}
