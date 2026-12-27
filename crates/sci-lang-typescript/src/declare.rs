//! Declarations: variables, functions, classes, interfaces, enums, namespaces.
use crate::walk::{body, field, need, spread, statements, targets, visit};
use crate::{module, types};
use sci_uast::{fields, flag, has_token, named, ts, Cx, Kind, NodeId, Op, Role};

/// What `export`, `declare` and decorators add to the declaration they hold.
pub struct Lead<'t> {
    pub start: usize,
    pub flags: u16,
    pub decorators: Vec<ts::Node<'t>>,
}

impl<'t> Lead<'t> {
    pub fn new(at: ts::Node<'t>) -> Self {
        Self {
            start: at.start_byte(),
            flags: 0,
            decorators: Vec::new(),
        }
    }
}

pub fn is_declaration(node: ts::Node<'_>) -> bool {
    node.kind().ends_with("_declaration")
        || matches!(
            node.kind(),
            "function_signature" | "module" | "internal_module" | "import_alias"
        )
}

pub fn declaration(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, lead: &Lead<'_>) {
    match node.kind() {
        "lexical_declaration" | "variable_declaration" | "using_declaration" => {
            variables(cx, node, role, lead);
        }
        "function_declaration" | "generator_function_declaration" | "function_signature" => {
            function(cx, node, role, lead);
        }
        "class_declaration" | "abstract_class_declaration" => class(cx, node, role, lead),
        "interface_declaration"
        | "enum_declaration"
        | "module"
        | "internal_module"
        | "type_alias_declaration" => container(cx, node, role, lead),
        "import_alias" => module::alias(cx, node, role, lead),
        "ambient_declaration" => ambient(cx, node, role, lead),
        _ => visit(cx, node, role),
    }
}

fn open(cx: &mut Cx<'_>, kind: Kind, role: Role, node: ts::Node<'_>, lead: &Lead<'_>) -> NodeId {
    let first = lead
        .decorators
        .first()
        .map_or(lead.start, |d| d.start_byte());
    let id =
        cx.b.open(kind, role, first.min(lead.start), node.end_byte());
    cx.flag(id, lead.flags | modifiers(cx, node));
    for decorator in lead
        .decorators
        .iter()
        .copied()
        .chain(fields(node, "decorator"))
    {
        decorate(cx, decorator);
    }
    id
}

fn modifiers(cx: &Cx<'_>, node: ts::Node<'_>) -> u16 {
    let mut out = 0;
    let mut cursor = node.walk();
    for part in node.children(&mut cursor) {
        out |= match part.kind() {
            "async" => flag::ASYNC,
            "static" => flag::STATIC,
            "get" | "set" => flag::ACCESSOR,
            "static get" => flag::STATIC | flag::ACCESSOR,
            "*" => flag::GENERATOR,
            "abstract" | "declare" => flag::DECLARATION,
            "?" => flag::OPTIONAL,
            "readonly" => flag::VALUED,
            "accessibility_modifier" if cx.text(part) == "private" => flag::PRIVATE,
            "private_property_identifier" => flag::PRIVATE,
            _ => 0,
        };
    }
    out
}

fn decorate(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let mut inner = named(node).first().copied();
    while let Some(next) = inner.filter(|n| n.kind() == "parenthesized_expression") {
        inner = named(next).first().copied();
    }
    let Some(target) = inner else { return };
    let callee = target.child_by_field_name("function").unwrap_or(target);
    let id = cx.open(Kind::Decorator, Role::Decorator, node);
    let text = types::spelled(cx, callee);
    cx.name(id, &text);
    visit(cx, callee, Role::Callee);
    if callee != target {
        types::arguments(cx, target, Role::Type);
        if let Some(list) = target.child_by_field_name("arguments") {
            named(list)
                .into_iter()
                .for_each(|a| visit(cx, a, Role::Arg));
        }
    }
    cx.close();
}

/// One `Let` per declarator.
fn variables(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, lead: &Lead<'_>) {
    let constant = has_token(node, "const") || has_token(node, "using");
    let kind = if constant {
        flag::VALUED
    } else if has_token(node, "var") {
        flag::STATIC
    } else {
        0
    };
    let declarators = named(node);
    let alone = declarators.len() == 1;
    for part in declarators {
        if part.kind() != "variable_declarator" {
            visit(cx, part, role);
            continue;
        }
        if module::require_declaration(cx, part, role) {
            continue;
        }
        let (start, end) = if alone {
            (lead.start, node.end_byte())
        } else {
            (part.start_byte(), part.end_byte())
        };
        let id = cx.b.open(Kind::Let, role, start, end);
        cx.flag(id, lead.flags | kind);
        if has_token(node, "using") {
            cx.op(id, Op::Using);
            if has_token(node, "await") {
                cx.flag(id, flag::ASYNC);
            }
        }
        targets(cx, part, "name");
        types::annotation(cx, part, "type");
        field(cx, part, "value", Role::Value);
        cx.close();
    }
}

/// How a member is called: `a`, `#a`, `a-b` for `'a-b'`, `[Symbol.iterator]`.
fn name_of(cx: &Cx<'_>, node: ts::Node<'_>) -> String {
    let Some(name) = node.child_by_field_name("name") else {
        return String::new();
    };
    types::spelled(cx, name)
        .trim_matches(['"', '\''])
        .to_owned()
}

pub fn function(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, lead: &Lead<'_>) {
    let id = open(cx, Kind::Function, role, node, lead);
    let name = name_of(cx, node);
    if !name.is_empty() {
        cx.name(id, &name);
    }
    let kind = node.kind();
    cx.flag(
        id,
        match kind {
            "arrow_function" | "function_expression" | "generator_function" => flag::LAMBDA,
            "function_declaration" | "generator_function_declaration" => 0,
            "function_signature" => flag::DECLARATION,
            "method_definition" => flag::METHOD,
            "construct_signature" => flag::METHOD | flag::DECLARATION | flag::CONSTRUCTOR,
            _ => flag::METHOD | flag::DECLARATION,
        },
    );
    if name == "constructor" && kind.starts_with("method") {
        cx.flag(id, flag::CONSTRUCTOR);
    }
    types::parameters(cx, node);
    if let Some(only) = node.child_by_field_name("parameter") {
        parameter(cx, only);
    }
    if let Some(list) = node.child_by_field_name("parameters") {
        named(list).into_iter().for_each(|p| parameter(cx, p));
    }
    types::annotation(cx, node, "return_type");
    if kind == "construct_signature" {
        types::annotation(cx, node, "type");
    }
    if let Some(inner) = node.child_by_field_name("body") {
        if inner.kind() == "statement_block" {
            visit(cx, inner, Role::Body);
        } else {
            cx.open(Kind::Block, Role::Body, inner);
            cx.open(Kind::Return, Role::Child, inner);
            visit(cx, inner, Role::Value);
            cx.close();
            cx.close();
        }
    }
    cx.close();
}

fn parameter(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let id = open(cx, Kind::Param, Role::Param, node, &Lead::new(node));
    let mut cursor = node.walk();
    if node.children(&mut cursor).any(|c| matches!(c.kind(), "accessibility_modifier" | "readonly" | "override_modifier")) {
        cx.flag(id, flag::HELD);
    }
    // TypeScript holds the pattern in a field, JavaScript is the pattern.
    let mut inner = node.child_by_field_name("pattern").unwrap_or(node);
    let mut default = node.child_by_field_name("value");
    if inner.kind() == "assignment_pattern" {
        default = inner.child_by_field_name("right");
        inner = inner.child_by_field_name("left").unwrap_or(inner);
    }
    if inner.kind() == "rest_pattern" {
        cx.flag(id, flag::VARIADIC);
        inner = named(inner).first().copied().unwrap_or(inner);
    }
    if inner.kind().ends_with("_pattern") || inner.is_error() {
        visit(cx, inner, Role::Pattern);
    } else {
        let text = cx.text(inner);
        cx.name(id, text);
    }
    types::annotation(cx, node, "type");
    if let Some(value) = default {
        visit(cx, value, Role::Default);
    }
    cx.close();
}

pub fn class(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, lead: &Lead<'_>) {
    let id = open(cx, Kind::Class, role, node, lead);
    cx.op(id, Op::Struct);
    let name = name_of(cx, node);
    cx.name(id, &name);
    types::parameters(cx, node);
    for heritage in named(node)
        .into_iter()
        .filter(|n| n.kind() == "class_heritage")
    {
        for clause in named(heritage) {
            match clause.kind() {
                "extends_clause" => extends(cx, clause),
                "implements_clause" => {
                    named(clause)
                        .into_iter()
                        .for_each(|t| types::written(cx, t, Role::Base));
                }
                _ => visit(cx, clause, Role::Base),
            }
        }
    }
    if let Some(inner) = node.child_by_field_name("body") {
        class_body(cx, inner, Role::Body);
    }
    cx.close();
}

fn extends(cx: &mut Cx<'_>, clause: ts::Node<'_>) {
    let parts = named(clause);
    for (i, part) in parts.iter().enumerate() {
        match parts.get(i + 1) {
            _ if part.kind() == "type_arguments" => {}
            // `extends Base<T>`: as an instantiation.
            Some(list) if list.kind() == "type_arguments" => {
                let (start, end) = (part.start_byte(), list.end_byte());
                cx.b.open(Kind::Index, Role::Base, start, end);
                visit(cx, *part, Role::Object);
                named(*list)
                    .into_iter()
                    .for_each(|t| types::written(cx, t, Role::Index));
                cx.close();
            }
            _ => visit(cx, *part, Role::Base),
        }
    }
}

/// Members of a class or of an interface.
pub fn class_body(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.open(Kind::Block, role, node);
    // TypeScript holds the decorators of a method before it.
    let mut decorators = Vec::new();
    for part in named(node) {
        if part.kind() == "decorator" {
            decorators.push(part);
        } else {
            let mut lead = Lead::new(part);
            lead.decorators = std::mem::take(&mut decorators);
            member(cx, part, &lead);
        }
    }
    decorators.into_iter().for_each(|d| decorate_nothing(cx, d));
    cx.close();
}

/// A decorator whose member could not be read.
fn decorate_nothing(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    named(node)
        .into_iter()
        .for_each(|n| visit(cx, n, Role::Child));
}

fn member(cx: &mut Cx<'_>, node: ts::Node<'_>, lead: &Lead<'_>) {
    match node.kind() {
        "method_definition"
        | "method_signature"
        | "abstract_method_signature"
        | "call_signature"
        | "construct_signature" => function(cx, node, Role::Child, lead),
        "public_field_definition" | "field_definition" | "property_signature" => {
            let id = open(cx, Kind::Let, Role::Child, node, lead);
            if node.kind() == "property_signature" {
                cx.flag(id, flag::DECLARATION);
            }
            let name = node.child_by_field_name("name");
            match name.or_else(|| node.child_by_field_name("property")) {
                Some(name) => visit(cx, name, Role::Target),
                None => need(cx, node, "name", Role::Target),
            }
            types::annotation(cx, node, "type");
            field(cx, node, "value", Role::Value);
            cx.close();
        }
        "class_static_block" => {
            let id = cx.open(Kind::Block, Role::Child, node);
            cx.flag(id, flag::STATIC);
            if let Some(inner) = node.child_by_field_name("body") {
                statements(cx, inner);
            }
            cx.close();
        }
        // `[key: string]: T`, `[K in Keys]: T`: a rule on types, no member.
        "index_signature" => types::written(cx, node, Role::Child),
        _ => visit(cx, node, Role::Child),
    }
}

/// Interfaces, enums, namespaces and type aliases.
pub fn container(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, lead: &Lead<'_>) {
    let id = open(cx, Kind::Class, role, node, lead);
    let name = name_of(cx, node);
    cx.name(id, &name);
    cx.op(
        id,
        match node.kind() {
            "interface_declaration" => Op::Interface,
            "enum_declaration" => Op::Enum,
            "type_alias_declaration" => Op::Alias,
            _ => Op::Namespace,
        },
    );
    types::parameters(cx, node);
    for clause in named(node) {
        if clause.kind() == "extends_type_clause" {
            named(clause)
                .into_iter()
                .for_each(|t| types::written(cx, t, Role::Base));
        }
    }
    if let Some(value) = node.child_by_field_name("value") {
        // `type P = { … }` says what `interface P { … }` says.
        if value.kind() == "object_type" {
            class_body(cx, value, Role::Body);
        } else {
            types::written(cx, value, Role::Type);
        }
    }
    match node.child_by_field_name("body") {
        Some(inner) if inner.kind() == "interface_body" => class_body(cx, inner, Role::Body),
        Some(inner) if inner.kind() == "enum_body" => {
            cx.open(Kind::Block, Role::Body, inner);
            for part in named(inner) {
                let id = cx.open(Kind::Let, Role::Child, part);
                cx.flag(id, flag::VALUED);
                let name = part.child_by_field_name("name").unwrap_or(part);
                visit(cx, name, Role::Target);
                field(cx, part, "value", Role::Value);
                cx.close();
            }
            cx.close();
        }
        Some(inner) => body(cx, inner, Role::Body),
        None => {}
    }
    cx.close();
}

/// `declare …`
fn ambient(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, lead: &Lead<'_>) {
    let kids = named(node);
    if has_token(node, "global") {
        let id = cx.open(Kind::Class, role, node);
        cx.op(id, Op::Namespace);
        cx.name(id, "global");
        cx.flag(id, flag::DECLARATION);
        kids.iter().for_each(|n| visit(cx, *n, Role::Body));
        cx.close();
    } else if has_token(node, "property_identifier") {
        // `module` alone would also match `declare module "m" {}`.
        module::exports(cx, node, role);
    } else {
        let lead = Lead {
            start: lead.start,
            flags: lead.flags | flag::DECLARATION,
            decorators: Vec::new(),
        };
        kids.iter().for_each(|n| declaration(cx, *n, role, &lead));
    }
}

/// `{ a: 1, b, m() {}, ...c }` and its patterns.
pub fn object(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.open(Kind::Map, role, node);
    for part in named(node) {
        match part.kind() {
            "spread_element" | "rest_pattern" => spread(cx, part, Role::Child, Op::MapOf),
            "pair"
            | "pair_pattern"
            | "method_definition"
            | "shorthand_property_identifier"
            | "shorthand_property_identifier_pattern"
            | "object_assignment_pattern" => entry(cx, part),
            _ => visit(cx, part, Role::Child),
        }
    }
    cx.close();
}

fn entry(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let id = cx.open(Kind::Entry, Role::Child, node);
    let key = ["key", "name", "left"]
        .iter()
        .find_map(|f| node.child_by_field_name(f))
        .unwrap_or(node);
    match key.kind() {
        "property_identifier"
        | "private_property_identifier"
        | "shorthand_property_identifier"
        | "shorthand_property_identifier_pattern" => {
            let text = cx.text(key);
            cx.name(id, text);
        }
        _ if node.kind().starts_with("object") => {}
        _ => visit(cx, key, Role::Key),
    }
    match node.kind() {
        "method_definition" => function(cx, node, Role::Value, &Lead::new(node)),
        "pair" | "pair_pattern" => need(cx, node, "value", Role::Value),
        _ => visit(cx, node, Role::Value),
    }
    cx.close();
}
