//! Types: written ones, declared ones, and the expressions that name one.
use crate::{all, field, need, need_field, visit};
use sci_uast::{fields, flag, has_token, named, ts, Cx, Kind, Op, Role};

pub fn is_type(kind: &str) -> bool {
    matches!(
        kind,
        "type_identifier"
            | "qualified_type"
            | "generic_type"
            | "pointer_type"
            | "slice_type"
            | "array_type"
            | "implicit_length_array_type"
            | "map_type"
            | "channel_type"
            | "function_type"
            | "struct_type"
            | "interface_type"
            | "negated_type"
            | "parenthesized_type"
            | "type_elem"
            | "type_constraint"
    )
}

/// Types every Go file knows: `int(x)` converts, it does not call.
fn predeclared(name: &str) -> bool {
    matches!(
        name,
        "any"
            | "bool"
            | "byte"
            | "comparable"
            | "complex64"
            | "complex128"
            | "error"
            | "float32"
            | "float64"
            | "int"
            | "int8"
            | "int16"
            | "int32"
            | "int64"
            | "rune"
            | "string"
            | "uint"
            | "uint8"
            | "uint16"
            | "uint32"
            | "uint64"
            | "uintptr"
    )
}

/// `node` without white space nor comments.
fn spelling(cx: &Cx<'_>, node: ts::Node<'_>) -> String {
    let text = cx.text(node);
    if !text.contains("//") && !text.contains("/*") {
        return cx.spelled(node);
    }
    let mut out = String::new();
    let mut cursor = node.walk();
    loop {
        let at = cursor.node();
        if at.kind() != "comment" && cursor.goto_first_child() {
            continue;
        }
        if at.kind() != "comment" {
            out.push_str(&cx.spelled(at));
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() || cursor.node() == node {
                return out;
            }
        }
    }
}

/// The type a conversion names with an expression: `int`, `(*pkg.T)`.
pub fn converted(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let node = peeled(node);
    let text = spelling(cx, node);
    cx.leaf(Kind::Type, Role::Type, node, &text);
}

fn peeled(mut node: ts::Node<'_>) -> ts::Node<'_> {
    while node.kind().starts_with("parenthesized_") {
        match named(node).first() {
            Some(inner) => node = *inner,
            None => break,
        }
    }
    node
}

/// A type as written; the types it is made of are its children, except for
/// pointers and `~`, which only qualify the one they hold.
pub fn written(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let node = peeled(node);
    let kids = named(node);
    if matches!(node.kind(), "type_elem" | "type_constraint") && kids.len() == 1 {
        return visit(cx, kids[0], role);
    }
    let text = spelling(cx, node);
    if text == "nil" {
        cx.literal(role, node, Op::Null);
        return;
    }
    let id = cx.open(Kind::Type, role, node);
    cx.name(id, &text);
    parts(cx, node);
    cx.close();
}

fn parts(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    match node.kind() {
        "type_identifier" | "qualified_type" => {}
        "pointer_type" | "negated_type" => {
            if let Some(inner) = named(node).first() {
                let inner = peeled(*inner);
                cx.nested(Role::Child, inner, |cx| parts(cx, inner));
            }
        }
        "generic_type" => {
            if let Some(arguments) = node.child_by_field_name("type_arguments") {
                all(cx, named(arguments), Role::Child);
            }
        }
        "function_type" => {
            let result = node.child_by_field_name("result");
            for list in node
                .child_by_field_name("parameters")
                .into_iter()
                .chain(result)
            {
                if list.kind() == "parameter_list" {
                    for parameter in named(list) {
                        field(cx, parameter, "type", Role::Child);
                    }
                } else {
                    visit(cx, list, Role::Child);
                }
            }
        }
        "struct_type" | "interface_type" => {
            let (embedded, members) = members(node);
            for base in embedded {
                embed(cx, base, Role::Child);
            }
            for member in members {
                self::member(cx, member);
            }
        }
        _ => all(cx, named(node), Role::Child),
    }
}

/// `type T …`: a struct, an interface, or another name for a type.
pub fn define(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Class, role, node);
    let name = node.child_by_field_name("name").map_or("", |n| cx.text(n));
    cx.name(id, name);
    parameters(cx, node);
    let kind = node.child_by_field_name("type").map(peeled);
    match kind.filter(|k| matches!(k.kind(), "struct_type" | "interface_type")) {
        Some(kind) => {
            let record = kind.kind() == "struct_type";
            cx.op(id, if record { Op::Struct } else { Op::Interface });
            let (embedded, members) = members(kind);
            for base in embedded {
                embed(cx, base, Role::Base);
            }
            cx.open(Kind::Block, Role::Body, kind);
            for member in members {
                self::member(cx, member);
            }
            cx.close();
        }
        None => {
            cx.op(id, Op::Alias);
            need(cx, node, kind, Role::Type);
        }
    }
    cx.close();
}

/// `[K comparable, V any]` of a function or a type.
pub fn parameters(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let Some(list) = node.child_by_field_name("type_parameters") else {
        return;
    };
    for declaration in named(list) {
        for name in fields(declaration, "name") {
            let id = cx.open(Kind::Type, Role::TypeParam, declaration);
            let text = cx.text(name);
            cx.name(id, text);
            field(cx, declaration, "type", Role::Child);
            cx.close();
        }
    }
}

/// What a struct or an interface embeds, then what it declares.
fn members(node: ts::Node<'_>) -> (Vec<ts::Node<'_>>, Vec<ts::Node<'_>>) {
    let list = named(node).into_iter().flat_map(|n| {
        if n.kind() == "field_declaration_list" {
            named(n)
        } else {
            vec![n]
        }
    });
    list.partition(|n| match n.kind() {
        "field_declaration" => fields(*n, "name").is_empty(),
        kind => is_type(kind),
    })
}

fn embed(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    if node.kind() != "field_declaration" {
        return visit(cx, node, role);
    }
    let Some(kind) = node.child_by_field_name("type") else {
        return need(cx, node, None, role);
    };
    let id = cx.open(Kind::Type, role, node);
    let star = if has_token(node, "*") { "*" } else { "" };
    let text = format!("{star}{}", spelling(cx, kind));
    cx.name(id, &text);
    tags(cx, node, Role::Child);
    parts(cx, kind);
    cx.close();
}

fn member(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    if node.kind() != "field_declaration" {
        return visit(cx, node, Role::Child);
    }
    cx.open(Kind::Let, Role::Child, node);
    tags(cx, node, Role::Decorator);
    all(cx, fields(node, "name"), Role::Target);
    need_field(cx, node, "type", Role::Type);
    cx.close();
}

/// `` `json:"id" db:"id"` ``: one decorator per key, its value as the argument.
fn tags(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let Some(tag) = node.child_by_field_name("tag") else {
        return;
    };
    let Some(pairs) = pairs(cx.text(tag)) else {
        // Not the usual form: the text is all there is to say.
        let id = cx.open(Kind::Decorator, role, tag);
        cx.name(id, "tag");
        cx.literal(Role::Callee, tag, Op::Str);
        cx.close();
        return;
    };
    let (source, base) = (cx.source, tag.start_byte());
    for (key, colon, end) in pairs {
        let (key, colon, end) = (base + key, base + colon, base + end);
        let id = cx.b.open(Kind::Decorator, role, key, end);
        cx.name(id, &source[key..colon]);
        cx.b.leaf(Kind::Name, Role::Callee, key, colon, &source[key..colon]);
        let value = cx.b.leaf(
            Kind::Literal,
            Role::Arg,
            colon + 1,
            end,
            &source[colon + 1..end],
        );
        cx.op(value, Op::Str);
        cx.close();
    }
}

/// Key start, colon and end of each `key:"value"` of a raw string.
fn pairs(tag: &str) -> Option<Vec<(usize, usize, usize)>> {
    let bytes = tag
        .strip_suffix('`')
        .filter(|t| t.starts_with('`'))?
        .as_bytes();
    let mut out = Vec::new();
    let mut at = 1;
    loop {
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        if at >= bytes.len() {
            return Some(out).filter(|o| !o.is_empty());
        }
        let key = at;
        while bytes
            .get(at)
            .is_some_and(|b| b.is_ascii_graphic() && !matches!(b, b':' | b'"'))
        {
            at += 1;
        }
        let colon = at;
        if colon == key || bytes.get(at..at + 2) != Some(b":\"") {
            return None;
        }
        at += 2;
        while *bytes.get(at)? != b'"' {
            at += if bytes[at] == b'\\' { 2 } else { 1 };
        }
        at += 1;
        out.push((key, colon, at));
    }
}

/// The type a method belongs to: `Stack` for `(s *Stack[T])`.
pub fn owner<'a>(cx: &Cx<'a>, receiver: ts::Node<'_>) -> Option<&'a str> {
    let mut node = named(receiver).first()?.child_by_field_name("type")?;
    loop {
        node = match node.kind() {
            "pointer_type" | "parenthesized_type" => *named(node).first()?,
            "generic_type" => node.child_by_field_name("type")?,
            _ => return Some(cx.text(node)),
        };
    }
}

/// `(int, error)` is one type made of two; `(err error)` is `error`.
pub fn result(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    if node.kind() != "parameter_list" {
        return visit(cx, node, Role::Type);
    }
    let mut types = Vec::new();
    for part in named(node) {
        if let Some(kind) = part.child_by_field_name("type") {
            types.extend(vec![kind; fields(part, "name").len().max(1)]);
        }
    }
    match types.as_slice() {
        [] => {}
        [only] => visit(cx, *only, Role::Type),
        _ => {
            let id = cx.open(Kind::Type, Role::Type, node);
            let text: Vec<_> = types.iter().map(|t| spelling(cx, *t)).collect();
            cx.name(id, &format!("({})", text.join(",")));
            all(cx, types, Role::Child);
            cx.close();
        }
    }
}

/// Does calling `callee` with one value convert it? `int(x)`, `(*T)(x)`.
pub fn converts(cx: &Cx<'_>, callee: ts::Node<'_>) -> bool {
    match callee.kind() {
        "identifier" => predeclared(cx.text(callee)),
        "parenthesized_expression" => {
            let inner = peeled(callee);
            inner.kind() == "unary_expression"
                && has_token(inner, "*")
                && inner
                    .child_by_field_name("operand")
                    .is_some_and(|o| matches!(o.kind(), "identifier" | "selector_expression"))
        }
        _ => false,
    }
}

/// `new(T)` is `new T()`.
pub fn new(cx: &mut Cx<'_>, node: ts::Node<'_>, kind: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Call, role, node);
    cx.flag(id, flag::NEW);
    let generic = kind.kind() == "generic_type";
    let base = kind
        .child_by_field_name("type")
        .filter(|_| generic)
        .unwrap_or(kind);
    as_value(cx, base, Role::Callee);
    if let Some(arguments) = kind.child_by_field_name("type_arguments") {
        all(cx, named(arguments), Role::Type);
    }
    cx.close();
}

pub fn generic_call(node: ts::Node<'_>) -> bool {
    node.child_by_field_name("type")
        .is_some_and(|t| t.kind() == "generic_type")
}

/// What the grammar took for a type, as the expression it is.
pub fn as_value(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    match node.kind() {
        "type_elem" if named(node).len() == 1 => as_value(cx, named(node)[0], role),
        "type_identifier" => {
            let text = cx.text(node);
            cx.leaf(Kind::Name, role, node, text);
        }
        "qualified_type" => {
            let id = cx.open(Kind::Member, role, node);
            let name = node.child_by_field_name("name").map_or("", |n| cx.text(n));
            cx.name(id, name);
            field(cx, node, "package", Role::Object);
            cx.close();
        }
        _ => visit(cx, node, role),
    }
}

/// Are these "type arguments" the index of a table of functions? A lower-case
/// name that is no predeclared type is far more often a variable than a type.
pub fn is_index(cx: &Cx<'_>, arguments: ts::Node<'_>) -> bool {
    let [only] = named(arguments)[..] else {
        return false;
    };
    let text = cx.text(only);
    let last = text.rsplit('.').next().unwrap_or(text);
    named(only)
        .first()
        .is_some_and(|n| matches!(n.kind(), "type_identifier" | "qualified_type"))
        && last.starts_with(|c: char| c.is_lowercase() || c == '_')
        && !predeclared(text)
}

/// The predeclared type between the brackets of `f[int]`.
pub fn instantiated<'t>(cx: &Cx<'_>, callee: ts::Node<'t>) -> Option<ts::Node<'t>> {
    let index = callee.child_by_field_name("index")?;
    (callee.kind() == "index_expression"
        && index.kind() == "identifier"
        && predeclared(cx.text(index)))
    .then_some(index)
}

/// The assertion of `_, ok := x.(T)`, which only tests.
pub fn tested<'t>(cx: &Cx<'_>, node: ts::Node<'t>) -> Option<ts::Node<'t>> {
    let left = named(node.child_by_field_name("left")?);
    let mut right = node.child_by_field_name("right")?;
    if right.kind() == "expression_list" {
        let [only] = named(right)[..] else {
            return None;
        };
        right = only;
    }
    let blank = left.len() == 2 && cx.text(left[0]) == "_";
    (blank && right.kind() == "type_assertion_expression").then_some(right)
}

pub fn instance_of(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let id = cx.open(Kind::Binary, Role::Value, node);
    cx.op(id, Op::InstanceOf);
    need_field(cx, node, "operand", Role::Left);
    need_field(cx, node, "type", Role::Right);
    cx.close();
}
