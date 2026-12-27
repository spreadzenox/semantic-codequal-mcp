//! C# for the universal tree.
//!
//! Choices the contract leaves open:
//! - a property is a `Let` when it has storage and one `ACCESSOR` function per
//!   accessor that has code; a setter takes the parameter `value`;
//! - `using var x = e;` is a `With` around the rest of its block;
//! - `new T { X = 1 }` is a `Composite`; with constructor arguments its first
//!   child is a `Spread` of the `Call`, as in `r with { X = 1 }`;
//! - the parameter an extension method is called on (`this T x`) is a `Param`
//!   with the `METHOD` flag;
//! - a primary constructor is a `CONSTRUCTOR` function at the head of the body.
mod preproc;

use preproc::Branches;
use sci_uast::{fields, flag, has_token, ts, Adapter, Cx, Kind, Lang, NodeId, Op, Role};
use std::ops::{Deref, DerefMut};

pub struct CSharp;

impl Adapter for CSharp {
    fn grammar(&self) -> ts::Language {
        tree_sitter_c_sharp::LANGUAGE.into()
    }

    fn lang(&self) -> Lang {
        Lang::CSharp
    }

    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>) {
        let branches = Branches::read(&self.grammar(), cx.source, root, &mut cx.b);
        let env = Env {
            branches: &branches,
            receiver: None,
            function: None,
            extended: None,
            hidden: false,
            limit: usize::MAX,
        };
        let mut s = Scope { cx, env };
        if root.is_error() {
            // Not one readable declaration at the root: keep what is inside.
            visit(&mut s, root, Role::Child);
        } else {
            list(&mut s, &all(root));
        }
    }
}

/// What surrounds the node being read.
#[derive(Clone, Copy)]
struct Env<'s> {
    branches: &'s Branches,
    receiver: Option<&'s Receiver<'s>>,
    function: Option<NodeId>,
    /// The receiver parameter of the enclosing `extension` block.
    extended: Option<ts::Node<'s>>,
    /// Members without an access modifier are private here.
    hidden: bool,
    /// Bodies that start after this byte belong to another branch.
    limit: usize,
}

/// `a` in `a?.b.c`: the grammar nests the chain under the `?`, the tree wants
/// it as the innermost object.
#[derive(Clone, Copy)]
struct Receiver<'s> {
    node: ts::Node<'s>,
    outer: Option<&'s Receiver<'s>>,
    start: usize,
}

struct Scope<'s, 'a> {
    cx: &'s mut Cx<'a>,
    env: Env<'s>,
}

impl<'a> Deref for Scope<'_, 'a> {
    type Target = Cx<'a>;
    fn deref(&self) -> &Cx<'a> {
        self.cx
    }
}

impl DerefMut for Scope<'_, '_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.cx
    }
}

fn visit(s: &mut Scope<'_, '_>, node: ts::Node<'_>, role: Role) {
    let env = s.env;
    s.cx.nested(role, node, |cx| {
        dispatch(&mut Scope { cx, env }, node, role)
    });
}

/// Children that carry meaning: `this` and `base` are bare tokens.
fn all<'t>(node: ts::Node<'t>) -> Vec<ts::Node<'t>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).filter(meaningful).collect()
}

fn meaningful(node: &ts::Node<'_>) -> bool {
    match node.kind() {
        "comment"
        | "documentation_comment"
        | "modifier"
        | "shebang_directive"
        | "ignored_directive" => false,
        "this" | "base" => true,
        _ => node.is_named(),
    }
}

/// The same, directives left out.
fn kids<'t>(node: ts::Node<'t>) -> Vec<ts::Node<'t>> {
    let mut out = all(node);
    out.retain(|n| !n.kind().starts_with("preproc_"));
    out
}

fn of_kind<'t>(node: ts::Node<'t>, kind: &str) -> Vec<ts::Node<'t>> {
    let mut out = kids(node);
    out.retain(|n| n.kind() == kind);
    out
}

/// The part of a declaration that holds its code.
fn code<'t>(s: &Scope<'_, '_>, node: ts::Node<'t>, name: &str) -> Option<ts::Node<'t>> {
    let limit = s.env.limit;
    node.child_by_field_name(name)
        .filter(|n| n.start_byte() < limit)
}

fn field(s: &mut Scope<'_, '_>, node: ts::Node<'_>, name: &str, role: Role) {
    if let Some(child) = node.child_by_field_name(name) {
        visit(s, child, role);
    }
}

/// `@class` is the identifier `class`.
fn word<'a>(s: &Scope<'_, 'a>, node: ts::Node<'_>) -> &'a str {
    s.text(node).trim_start_matches('@')
}

fn label(s: &mut Scope<'_, '_>, id: NodeId, node: Option<ts::Node<'_>>) {
    let text = node.map_or("", |n| word(s, n));
    s.name(id, text);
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
        "??" => Op::Nullish,
        "==" => Op::Eq,
        "!=" => Op::Ne,
        "<" => Op::Lt,
        "<=" => Op::Le,
        ">" => Op::Gt,
        ">=" => Op::Ge,
        _ => Op::None,
    }
}

/// The first bare token of `node` among `words`.
fn token(node: ts::Node<'_>, words: &[&'static str]) -> Option<&'static str> {
    let mut cursor = node.walk();
    let found = node
        .children(&mut cursor)
        .find_map(|n| words.iter().find(|w| **w == n.kind()));
    found.copied()
}

fn modifiers<'a>(s: &Scope<'_, 'a>, node: ts::Node<'_>) -> Vec<&'a str> {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .filter(|n| n.kind() == "modifier")
        .map(|n| s.text(n))
        .collect()
}

fn flags(s: &Scope<'_, '_>, node: ts::Node<'_>, member: bool) -> u16 {
    let words = modifiers(s, node);
    let has = |w: &str| words.contains(&w);
    let mut out = 0;
    for (word, flag) in [
        ("static", flag::STATIC),
        ("async", flag::ASYNC),
        ("file", flag::PRIVATE),
    ] {
        if has(word) {
            out |= flag;
        }
    }
    let shown = has("public") || has("internal") || has("protected");
    let explicit = !of_kind(node, "explicit_interface_specifier").is_empty();
    if !shown && (has("private") || member && s.env.hidden && !explicit) {
        out |= flag::PRIVATE;
    }
    out
}

// ---------------------------------------------------------------- statements

/// Statements or declarations, with what only their order shows: `#if`
/// regions and `using` declarations, whose scope is the rest of the list.
fn list(s: &mut Scope<'_, '_>, nodes: &[ts::Node<'_>]) {
    let is_type = |n: &ts::Node<'_>| n.kind().ends_with("_declaration");
    let mut opened = 0;
    let mut i = 0;
    while let Some(node) = nodes.get(i) {
        i += 1;
        let inner = match node.kind() {
            "global_statement" => kids(*node).first().copied().unwrap_or(*node),
            _ => *node,
        };
        // Types come after the statements of a program, out of their scope.
        while opened > 0 && is_type(&inner) {
            s.close();
            s.close();
            opened -= 1;
        }
        match inner.kind() {
            "preproc_if" => {
                if let Some(next) = conditional(s, nodes, i - 1, Role::Child) {
                    i = next;
                }
            }
            kind if kind.starts_with("preproc_") => {}
            "local_declaration_statement" if has_token(inner, "using") => {
                let last = nodes.iter().rfind(|n| !is_type(n));
                let end = last.map_or(inner.end_byte(), |n| n.end_byte());
                let id = s.b.open(Kind::With, Role::Child, inner.start_byte(), end);
                s.op(id, Op::Using);
                if has_token(inner, "await") {
                    s.flag(id, flag::ASYNC);
                }
                items(s, inner);
                s.b.open(Kind::Block, Role::Body, inner.end_byte(), end);
                opened += 1;
            }
            _ => visit(s, inner, Role::Child),
        }
        if inner.kind() != "preproc_if" {
            missed(s, inner);
        }
    }
    for _ in 0..opened {
        s.close();
        s.close();
    }
}

/// `#if … #endif` when both ends are in `nodes`: the index after it.
fn conditional(
    s: &mut Scope<'_, '_>,
    nodes: &[ts::Node<'_>],
    at: usize,
    role: Role,
) -> Option<usize> {
    let test = nodes[at];
    let group = *s.env.branches.groups.get(&test.start_byte())?;
    let find = |byte: usize| {
        let n = nodes[at..].partition_point(|n| n.start_byte() < byte) + at;
        nodes.get(n).filter(|n| n.start_byte() == byte).map(|_| n)
    };
    let end = find(group.end)?;
    let other = match group.other {
        Some(byte) => Some(find(byte)?),
        None => None,
    };
    let env = s.env;
    let last = nodes[end].end_byte();
    s.cx.nested(role, test, |cx| {
        let s = &mut Scope { cx, env };
        let id = s.b.open(Kind::If, role, test.start_byte(), last);
        s.op(id, Op::Preproc);
        match test.child_by_field_name("condition") {
            Some(condition) => visit(s, condition, Role::Cond),
            None => {
                s.leaf(Kind::Name, Role::Cond, test, "");
            }
        }
        let stop = other.unwrap_or(end);
        s.b.open(
            Kind::Block,
            Role::Then,
            test.end_byte(),
            nodes[stop].start_byte().max(test.end_byte()),
        );
        list(s, &nodes[at + 1..stop]);
        s.close();
        if let Some(other) = other {
            alternative(s, nodes[other]);
        }
        s.close();
    });
    Some(end + 1)
}

/// The branch behind an `#else` or `#elif`.
fn alternative(s: &mut Scope<'_, '_>, node: ts::Node<'_>) {
    let branches = s.env.branches;
    let Some(branch) = branches.others.get(&node.start_byte()) else {
        s.b.unread(node.start_byte(), node.end_byte());
        s.open(Kind::Unread, Role::Else, node);
        s.close();
        return;
    };
    branch.done.set(true);
    let nodes = branches.nodes(branch);
    let first = nodes
        .first()
        .filter(|n| branch.elif && n.kind() == "preproc_if");
    if first.is_some() && conditional(s, &nodes, 0, Role::Else).is_some() {
        return;
    }
    s.open(Kind::Block, Role::Else, node);
    list(s, &nodes);
    s.close();
}

/// Branches of an `#if` that cuts a construct in two, such as a method with two
/// signatures and one body: they follow it, a declaration without its body.
fn missed(s: &mut Scope<'_, '_>, node: ts::Node<'_>) {
    let branches = s.env.branches;
    while let Some(at) = branches.missed(node.byte_range()) {
        let branch = &branches.others[&at];
        branch.done.set(true);
        let end = branch.body.end.max(at);
        let id = s.b.open(Kind::If, Role::Child, at, end);
        s.op(id, Op::Preproc);
        let test = s.b.leaf(Kind::Literal, Role::Cond, at, at, &branch.test);
        s.op(test, Op::Symbol);
        s.b.open(Kind::Block, Role::Then, at, at);
        s.close();
        s.b.open(Kind::Block, Role::Else, at, end);
        let env = Env {
            limit: branch.body.end,
            receiver: None,
            ..s.env
        };
        let s = &mut Scope { cx: s.cx, env };
        let nodes = branches.nodes(branch);
        for run in nodes.chunk_by(|a, b| a.kind() == b.kind()) {
            match run[0].kind() {
                "switch_section" => {
                    s.b.open(Kind::Switch, Role::Child, at, end);
                    sections(s, run);
                    s.close();
                }
                "switch_expression_arm" => {
                    s.b.open(Kind::Switch, Role::Child, at, end);
                    run.iter().for_each(|n| visit(s, *n, Role::Case));
                    s.close();
                }
                _ => list(s, run),
            }
        }
        s.close();
        s.close();
    }
}

/// A statement as a body: always a `Block`.
fn branch(s: &mut Scope<'_, '_>, node: ts::Node<'_>, name: &str, role: Role) {
    match node.child_by_field_name(name) {
        Some(body) => suite(s, body, role),
        None => {
            s.b.open(Kind::Block, role, node.end_byte(), node.end_byte());
            s.close();
        }
    }
}

fn suite(s: &mut Scope<'_, '_>, body: ts::Node<'_>, role: Role) {
    if body.kind() == "block" {
        visit(s, body, role);
    } else {
        s.open(Kind::Block, role, body);
        list(s, &[body]);
        s.close();
    }
}

/// The items of `using` and `fixed`: one per variable.
fn items(s: &mut Scope<'_, '_>, node: ts::Node<'_>) {
    for declaration in of_kind(node, "variable_declaration") {
        let declared = declaration.child_by_field_name("type");
        for variable in of_kind(declaration, "variable_declarator") {
            s.open(Kind::Item, Role::Item, variable);
            if let Some(ty) = declared {
                written(s, ty, Role::Type);
            }
            match initial(variable) {
                Some(value) => valued(s, value, declared, Role::Value),
                None => given(s, variable, None),
            }
            field(s, variable, "name", Role::Target);
            s.close();
        }
    }
}

/// The value after the `=` of a declarator.
fn initial<'t>(node: ts::Node<'t>) -> Option<ts::Node<'t>> {
    let mut cursor = node.walk();
    let mut after = node
        .children(&mut cursor)
        .skip_while(|n| n.kind() != "=")
        .collect::<Vec<_>>();
    after.retain(|n| n.is_named() || matches!(n.kind(), "this" | "base"));
    after.retain(|n| !n.kind().starts_with("preproc_") && !n.kind().contains("comment"));
    after.first().copied()
}

/// A value the contract asks for: broken source may lack it.
fn given(s: &mut Scope<'_, '_>, at: ts::Node<'_>, value: Option<ts::Node<'_>>) {
    match value {
        Some(value) => visit(s, value, Role::Value),
        None => {
            s.leaf(Kind::Name, Role::Value, at, "");
        }
    }
}

/// A value whose declaration tells the type: `Foo x = new(1);` builds a `Foo`.
fn valued(s: &mut Scope<'_, '_>, value: ts::Node<'_>, ty: Option<ts::Node<'_>>, role: Role) {
    if value.kind() == "implicit_object_creation_expression" {
        let ty = ty.filter(|t| t.kind() != "implicit_type");
        creation(s, value, ty, role);
    } else {
        visit(s, value, role);
    }
}

/// `int a = 1, b = 2;`: one `Let` per variable, the type on each.
fn variables(
    s: &mut Scope<'_, '_>,
    node: ts::Node<'_>,
    owner: ts::Node<'_>,
    role: Role,
    flags: u16,
) {
    let ty = node.child_by_field_name("type");
    for (i, variable) in of_kind(node, "variable_declarator").into_iter().enumerate() {
        let id = s.open(Kind::Let, role, variable);
        s.flag(id, flags);
        if i == 0 && owner != node {
            decorators(s, owner);
        }
        field(s, variable, "name", Role::Target);
        if let Some(ty) = ty {
            written(s, ty, Role::Type);
        }
        if let Some(value) = initial(variable) {
            valued(s, value, ty, Role::Value);
        }
        // `fixed int buffer[8];`
        for size in of_kind(variable, "bracketed_argument_list") {
            let id = s.open(Kind::Call, Role::Value, size);
            s.flag(id, flag::NEW);
            let spelled = ty.map_or(String::new(), |t| spell(s, t));
            s.leaf(Kind::Name, Role::Callee, size, &format!("{spelled}[]"));
            arguments(s, size, Role::Arg);
            s.close();
        }
        s.close();
    }
}

fn constant(s: &Scope<'_, '_>, node: ts::Node<'_>) -> u16 {
    let words = modifiers(s, node);
    let fixed = words.contains(&"const") || words.contains(&"readonly");
    if fixed {
        flag::VALUED
    } else {
        0
    }
}

/// The variables a target introduces, and whether all of them are new.
fn declared<'t>(s: &Scope<'_, '_>, node: ts::Node<'t>) -> Option<Vec<ts::Node<'t>>> {
    match node.kind() {
        "declaration_expression" => {
            let ty = node.child_by_field_name("type")?;
            if ty.kind() != "implicit_type" {
                return None;
            }
            match of_kind(node, "parenthesized_variable_designation").first() {
                Some(names) => Some(kids(*names)),
                None => Some(vec![node.child_by_field_name("name")?]),
            }
        }
        "tuple_expression" => {
            let parts: Vec<_> = kids(node)
                .into_iter()
                .filter_map(|n| kids(n).last().copied())
                .collect();
            let new = |n: &ts::Node<'_>| {
                n.kind() == "declaration_expression"
                    && n.child_by_field_name("type")
                        .is_some_and(|t| t.kind() == "implicit_type")
            };
            let all_new = parts.iter().all(|n| new(n) || s.text(*n) == "_");
            (all_new && parts.iter().any(new)).then(|| {
                let name = |n: ts::Node<'t>| n.child_by_field_name("name").unwrap_or(n);
                parts.into_iter().map(name).collect()
            })
        }
        _ => None,
    }
}

/// `(a, b)`: one target each.
fn targets(s: &mut Scope<'_, '_>, node: ts::Node<'_>) {
    if let Some(names) = declared(s, node) {
        for name in names {
            visit(s, name, Role::Target);
        }
    } else if node.kind() == "tuple_expression" {
        for part in kids(node) {
            visit(s, part, Role::Target);
        }
    } else {
        visit(s, node, Role::Target);
    }
}

fn assign(s: &mut Scope<'_, '_>, node: ts::Node<'_>, role: Role) {
    let sign = node
        .child_by_field_name("operator")
        .map_or("=", |o| o.kind());
    let id = s.open(Kind::Assign, role, node);
    let op = operator(sign.trim_end_matches('='));
    s.op(id, op);
    used(s, id, role);
    if let Some(left) = node.child_by_field_name("left") {
        if declared(s, left).is_some() {
            s.b.edit(id).kind = Kind::Let;
        }
        targets(s, left);
    }
    // `a = b = 1` nests: two targets would mean unpacking.
    field(s, node, "right", Role::Value);
    s.close();
}

/// An assignment read for its value carries `VALUED`.
fn used(s: &mut Scope<'_, '_>, id: NodeId, role: Role) {
    if !matches!(role, Role::Child | Role::Init | Role::Step) {
        s.flag(id, flag::VALUED);
    }
}

/// `i++` is `i += 1`.
fn step(s: &mut Scope<'_, '_>, node: ts::Node<'_>, op: Op, role: Role) {
    let id = s.open(Kind::Assign, role, node);
    s.op(id, op);
    used(s, id, role);
    for target in kids(node) {
        visit(s, target, Role::Target);
    }
    let one = s.leaf(Kind::Literal, Role::Value, node, "1");
    s.op(one, Op::Int);
    s.close();
}

/// Sections in source order; labels stacked on one body are one `Case`.
fn sections(s: &mut Scope<'_, '_>, sections: &[ts::Node<'_>]) {
    let mut waiting: Vec<ts::Node<'_>> = Vec::new();
    for (i, section) in sections.iter().enumerate() {
        let (pattern, guard, rest) = section_parts(*section);
        let empty = rest.iter().all(|n| n.kind().starts_with("preproc_"));
        // A guard belongs to its own label: such labels stay apart.
        let next = sections.get(i + 1).map(|n| section_parts(*n));
        if empty && guard.is_none() && next.is_some_and(|n| n.1.is_none()) {
            waiting.push(*section);
            continue;
        }
        waiting.push(*section);
        let start = waiting[0].start_byte();
        let id = s.b.open(Kind::Case, Role::Case, start, section.end_byte());
        for label in waiting.drain(..) {
            let default = has_token(label, "default");
            match section_parts(label).0 {
                Some(pattern) if !default => {
                    if pattern.kind() == "discard" && guard.is_none() {
                        s.flag(id, flag::DEFAULT);
                    }
                    visit(s, pattern, Role::Pattern);
                }
                _ => s.flag(id, flag::DEFAULT),
            }
        }
        if let Some(guard) = guard {
            for test in kids(guard) {
                visit(s, test, Role::Guard);
            }
        }
        let from = rest.first().or(guard.as_ref()).or(pattern.as_ref());
        let start = from.map_or(section.end_byte(), |n| n.start_byte());
        s.b.open(Kind::Block, Role::Body, start, section.end_byte());
        list(s, &rest);
        s.close();
        s.close();
    }
}

type Section<'t> = (
    Option<ts::Node<'t>>,
    Option<ts::Node<'t>>,
    Vec<ts::Node<'t>>,
);

/// Pattern, guard and statements of `case p when g: …`.
fn section_parts<'t>(node: ts::Node<'t>) -> Section<'t> {
    let mut cursor = node.walk();
    let colon = node
        .children(&mut cursor)
        .find(|n| n.kind() == ":")
        .map_or(node.end_byte(), |n| n.start_byte());
    let (head, rest): (Vec<_>, Vec<_>) =
        all(node).into_iter().partition(|n| n.start_byte() < colon);
    let head = |guard: bool| {
        let mut parts = head.iter().filter(|n| !n.kind().starts_with("preproc_"));
        parts
            .find(|n| (n.kind() == "when_clause") == guard)
            .copied()
    };
    (head(false), head(true), rest)
}

// -------------------------------------------------------------- declarations

fn decorators(s: &mut Scope<'_, '_>, node: ts::Node<'_>) {
    for attributes in of_kind(node, "attribute_list") {
        for attribute in of_kind(attributes, "attribute") {
            visit(s, attribute, Role::Decorator);
        }
    }
}

fn decorator(s: &mut Scope<'_, '_>, node: ts::Node<'_>, role: Role) {
    let id = s.open(Kind::Decorator, role, node);
    if let Some(name) = node.child_by_field_name("name") {
        let spelled = spell(s, name);
        s.name(id, &spelled);
        callee(s, name);
    }
    for arguments in of_kind(node, "attribute_argument_list") {
        for argument in kids(arguments) {
            visit(s, argument, Role::Arg);
        }
    }
    s.close();
}

/// `<T, U>`, each with what its `where` clause asks.
fn type_params(s: &mut Scope<'_, '_>, node: ts::Node<'_>) {
    let clauses = of_kind(node, "type_parameter_constraints_clause");
    for list in of_kind(node, "type_parameter_list") {
        for param in of_kind(list, "type_parameter") {
            let name = param.child_by_field_name("name");
            let text = name.map_or("", |n| word(s, n));
            let id = s.open(Kind::Type, Role::TypeParam, param);
            s.name(id, text);
            for clause in &clauses {
                let subject = of_kind(*clause, "identifier").first().copied();
                if subject.is_none_or(|n| word(s, n) != text) {
                    continue;
                }
                for bound in of_kind(*clause, "type_parameter_constraint") {
                    match bound.child_by_field_name("type") {
                        Some(ty) => written(s, ty, Role::Child),
                        // `class`, `struct`, `new()`…
                        None => {
                            let text = spell(s, bound);
                            s.leaf(Kind::Type, Role::Child, bound, &text);
                        }
                    }
                }
            }
            s.close();
        }
    }
}

fn class(s: &mut Scope<'_, '_>, node: ts::Node<'_>, op: Op, role: Role) {
    let id = s.open(Kind::Class, role, node);
    let name = node.child_by_field_name("name");
    label(s, id, name);
    s.op(id, op);
    let flags = flags(s, node, true);
    s.flag(id, flags);
    decorators(s, node);
    type_params(s, node);
    let mut parent = None;
    for bases in of_kind(node, "base_list") {
        for base in kids(bases) {
            match base.kind() {
                "argument_list" => parent = Some(base),
                "primary_constructor_base_type" => {
                    if let Some(ty) = base.child_by_field_name("type") {
                        written(s, ty, Role::Base);
                    }
                    parent = of_kind(base, "argument_list").first().copied();
                }
                _ => written(s, base, Role::Base),
            }
        }
    }
    let primary = of_kind(node, "parameter_list").first().copied();
    let cases = node.child_by_field_name("cases");
    let body = code(s, node, "body");
    let env = Env {
        hidden: op != Op::Interface,
        extended: None,
        function: None,
        ..s.env
    };
    if let Some(at) = body.or(primary).or(cases) {
        let s = &mut Scope { cx: s.cx, env };
        s.open(Kind::Block, Role::Body, at);
        if let Some(parameters) = primary {
            let id = s.open(Kind::Function, Role::Child, parameters);
            label(s, id, name);
            s.flag(id, flag::METHOD | flag::CONSTRUCTOR);
            params(s, parameters);
            match parent {
                Some(arguments_) => {
                    s.open(Kind::Block, Role::Body, arguments_);
                    delegated(s, arguments_, Kind::Super);
                    s.close();
                }
                None => s.flag(id, flag::DECLARATION),
            }
            s.close();
        }
        for case in cases.map(kids).unwrap_or_default() {
            written(s, case, Role::Child);
        }
        if let Some(body) = body {
            list(s, &all(body));
        }
        s.close();
    }
    s.close();
}

/// `: base(x)` and `: this(x)`.
fn delegated(s: &mut Scope<'_, '_>, list: ts::Node<'_>, target: Kind) {
    s.open(Kind::Call, Role::Child, list);
    s.open(target, Role::Callee, list);
    s.close();
    arguments(s, list, Role::Arg);
    s.close();
}

fn namespace(s: &mut Scope<'_, '_>, node: ts::Node<'_>, role: Role) {
    let id = s.open(Kind::Class, role, node);
    let name = node.child_by_field_name("name");
    let text = name.map_or(String::new(), |n| spell(s, n));
    s.name(id, &text);
    s.op(id, Op::Namespace);
    match node.child_by_field_name("body") {
        Some(body) => {
            s.open(Kind::Block, Role::Body, body);
            list(s, &all(body));
        }
        // `namespace N;` holds what follows it.
        None => {
            let start = name.map_or(node.start_byte(), |n| n.end_byte());
            s.b.open(Kind::Block, Role::Body, start, node.end_byte());
            let mut inside = all(node);
            inside.retain(|n| n.start_byte() >= start);
            list(s, &inside);
        }
    }
    s.close();
    s.close();
}

/// `extension(Receiver r) { … }`: an `impl` whose methods take the receiver.
fn extension(s: &mut Scope<'_, '_>, node: ts::Node<'_>, role: Role) {
    let id = s.open(Kind::Class, role, node);
    let receiver = of_kind(node, "receiver_parameter").first().copied();
    let ty = receiver.and_then(|r| r.child_by_field_name("type"));
    let text = ty.map_or(String::new(), |t| spell(s, t));
    s.name(id, &text);
    s.op(id, Op::Impl);
    decorators(s, node);
    type_params(s, node);
    for body in of_kind(node, "extension_body") {
        let env = Env {
            extended: receiver.filter(|r| r.child_by_field_name("name").is_some()),
            hidden: true,
            ..s.env
        };
        let s = &mut Scope { cx: s.cx, env };
        s.open(Kind::Block, Role::Body, body);
        list(s, &all(body));
        s.close();
    }
    s.close();
}

/// What the functions of the language have in common.
struct Head<'t> {
    node: ts::Node<'t>,
    name: String,
    flags: u16,
    /// Who carries the attributes.
    attributes: Option<ts::Node<'t>>,
    params: Option<ts::Node<'t>>,
    /// The implicit parameter `value` of a setter, with its type.
    value: Option<ts::Node<'t>>,
    returns: Option<ts::Node<'t>>,
    /// `: base(…)` or `: this(…)`.
    first: Option<(ts::Node<'t>, Kind)>,
    /// `=> e` gives a value.
    valued: bool,
}

fn function(s: &mut Scope<'_, '_>, head: &Head<'_>, body: Option<ts::Node<'_>>, role: Role) {
    let id = s.open(Kind::Function, role, head.node);
    if head.flags & flag::LAMBDA == 0 {
        s.name(id, &head.name);
    }
    s.flag(id, head.flags);
    if let Some(node) = head.attributes {
        decorators(s, node);
        type_params(s, node);
    }
    if head.flags & (flag::METHOD | flag::STATIC) == flag::METHOD {
        if let Some(receiver) = s.env.extended {
            let id = param(s, receiver, Role::Param);
            s.flag(id, flag::METHOD);
        }
    }
    if let Some(list) = head.params {
        params(s, list);
    }
    if let Some(ty) = head.value {
        let id = s.open(Kind::Param, Role::Param, ty);
        s.name(id, "value");
        written(s, ty, Role::Type);
        s.close();
    }
    if let Some(ty) = head.returns {
        written(s, ty, Role::Type);
    }
    let env = Env {
        function: Some(id),
        receiver: None,
        ..s.env
    };
    let s = &mut Scope { cx: s.cx, env };
    match (body, head.first) {
        (Some(body), None) if body.kind() == "block" => visit(s, body, Role::Body),
        (Some(body), first) => {
            let start = first.map_or(body.start_byte(), |f| f.0.start_byte());
            s.b.open(Kind::Block, Role::Body, start, body.end_byte());
            if let Some((node, target)) = first {
                delegated(s, node, target);
            }
            match body.kind() {
                "block" => list(s, &all(body)),
                "arrow_expression_clause" => {
                    for value in kids(body) {
                        result(s, value, head.valued);
                    }
                }
                _ => result(s, body, head.valued),
            }
            s.close();
        }
        (None, _) => s.flag(id, flag::DECLARATION),
    }
    s.close();
}

/// The expression after `=>`.
fn result(s: &mut Scope<'_, '_>, value: ts::Node<'_>, valued: bool) {
    if valued && value.kind() != "throw_expression" {
        s.open(Kind::Return, Role::Child, value);
        visit(s, value, Role::Value);
        s.close();
    } else {
        visit(s, value, Role::Child);
    }
}

/// Methods, constructors, operators and local functions.
fn define(s: &mut Scope<'_, '_>, node: ts::Node<'_>, role: Role) {
    let kind = node.kind();
    let local = kind == "local_function_statement";
    let mut flags = flags(s, node, !local);
    if !local {
        flags |= flag::METHOD;
    }
    let returns = node
        .child_by_field_name("returns")
        .or(node.child_by_field_name("type"));
    let name = node.child_by_field_name("name").map_or("", |n| word(s, n));
    let checked = if has_token(node, "checked") {
        "checked "
    } else {
        ""
    };
    let name = match kind {
        "constructor_declaration" => {
            flags |= flag::CONSTRUCTOR;
            name.to_owned()
        }
        "destructor_declaration" => format!("~{name}"),
        "operator_declaration" => {
            let sign = node
                .child_by_field_name("operator")
                .map_or("", |o| o.kind());
            format!("operator {checked}{sign}")
        }
        "conversion_operator_declaration" => {
            let ty = returns.map_or(String::new(), |t| spell(s, t));
            format!("operator {checked}{ty}")
        }
        _ => qualified(s, node, name),
    };
    let first = of_kind(node, "constructor_initializer")
        .first()
        .and_then(|n| {
            let target = if has_token(*n, "this") {
                Kind::This
            } else {
                Kind::Super
            };
            let list = of_kind(*n, "argument_list").first().copied()?;
            Some((list, target))
        });
    let silent = matches!(kind, "constructor_declaration" | "destructor_declaration")
        || returns.is_some_and(|t| s.text(t) == "void");
    let head = Head {
        node,
        name,
        flags,
        attributes: Some(node),
        params: node.child_by_field_name("parameters"),
        value: None,
        returns,
        first,
        valued: !silent,
    };
    let body = code(s, node, "body");
    function(s, &head, body, role);
}

/// `IShape.Area`: a member that implements `IShape` explicitly keeps its
/// interface, or `IEnumerable.GetEnumerator() => GetEnumerator()` would seem
/// to call itself.
fn qualified(s: &Scope<'_, '_>, node: ts::Node<'_>, name: &str) -> String {
    match of_kind(node, "explicit_interface_specifier").first() {
        Some(interface) => {
            let interface = kids(*interface)
                .first()
                .map_or(String::new(), |n| spell(s, *n));
            format!("{interface}.{name}")
        }
        None => name.to_owned(),
    }
}

/// Properties, indexers and events with accessors.
fn property(s: &mut Scope<'_, '_>, node: ts::Node<'_>, role: Role) {
    let ty = node.child_by_field_name("type");
    let name = node.child_by_field_name("name");
    let indexer = node.kind() == "indexer_declaration";
    let text = qualified(s, node, name.map_or("this[]", |n| word(s, n)));
    let value = code(s, node, "value");
    let accessors = code(s, node, "accessors")
        .map(|list| of_kind(list, "accessor_declaration"))
        .unwrap_or_default();
    let flags = flags(s, node, true);
    let mut attributes = Some(node);
    let mut head = Head {
        node,
        name: text,
        flags: flags | flag::METHOD | flag::ACCESSOR,
        attributes,
        params: node.child_by_field_name("parameters"),
        value: None,
        returns: ty,
        first: None,
        valued: true,
    };
    if let Some(arrow) = value.filter(|v| v.kind() == "arrow_expression_clause") {
        return function(s, &head, Some(arrow), role);
    }
    let bare = |a: &ts::Node<'_>| a.child_by_field_name("body").is_none();
    if !indexer && (value.is_some() || accessors.is_empty() || accessors.iter().any(bare)) {
        let id = s.open(Kind::Let, role, node);
        s.flag(id, flags);
        decorators(s, node);
        for accessor in accessors.iter().filter(|a| bare(a)) {
            decorators(s, *accessor);
        }
        attributes = None;
        let target = s.open(Kind::Name, Role::Target, name.unwrap_or(node));
        s.name(target, &head.name);
        s.close();
        if let Some(ty) = ty {
            written(s, ty, Role::Type);
        }
        if let Some(value) = value {
            valued(s, value, ty, Role::Value);
        }
        s.close();
    }
    let text = head.name.clone();
    for accessor in accessors.iter().filter(|a| indexer || !bare(a)) {
        let verb = accessor
            .child_by_field_name("name")
            .map_or("get", |n| s.text(n));
        let own = self::flags(s, *accessor, false);
        head.node = *accessor;
        head.name = match verb {
            "add" | "remove" => format!("{verb}_{text}"),
            _ => text.clone(),
        };
        head.flags |= own & flag::PRIVATE;
        head.attributes = attributes.take().or(Some(*accessor));
        let get = verb == "get";
        (head.value, head.returns) = if get { (None, ty) } else { (ty, None) };
        head.valued = get;
        function(s, &head, accessor.child_by_field_name("body"), role);
        head.flags = flags | flag::METHOD | flag::ACCESSOR;
    }
}

/// `delegate int Map(int x);` declares a type with one method, `Invoke`.
fn delegate(s: &mut Scope<'_, '_>, node: ts::Node<'_>, role: Role) {
    let id = s.open(Kind::Class, role, node);
    label(s, id, node.child_by_field_name("name"));
    s.op(id, Op::Alias);
    let flags = flags(s, node, true);
    s.flag(id, flags);
    decorators(s, node);
    type_params(s, node);
    s.open(Kind::Block, Role::Body, node);
    let head = Head {
        node,
        name: "Invoke".into(),
        flags: flag::METHOD,
        attributes: None,
        params: node.child_by_field_name("parameters"),
        value: None,
        returns: node.child_by_field_name("type"),
        first: None,
        valued: true,
    };
    function(s, &head, None, Role::Child);
    s.close();
    s.close();
}

fn params(s: &mut Scope<'_, '_>, list: ts::Node<'_>) {
    // `params int[] rest` has no node of its own.
    let mut ty = None;
    let mut cursor = list.walk();
    for (i, node) in list.children(&mut cursor).enumerate() {
        match node.kind() {
            "parameter" | "implicit_parameter" => {
                param(s, node, Role::Param);
            }
            _ if list.field_name_for_child(i as u32) == Some("type") => ty = Some(node),
            _ if list.field_name_for_child(i as u32) == Some("name") => {
                let start = ty.unwrap_or(node).start_byte();
                let id = s.b.open(Kind::Param, Role::Param, start, node.end_byte());
                label(s, id, Some(node));
                s.flag(id, flag::VARIADIC);
                if let Some(ty) = ty.take() {
                    written(s, ty, Role::Type);
                }
                s.close();
            }
            _ => {}
        }
    }
}

fn param(s: &mut Scope<'_, '_>, node: ts::Node<'_>, role: Role) -> NodeId {
    let id = s.open(Kind::Param, role, node);
    let name = node.child_by_field_name("name");
    label(
        s,
        id,
        name.or((node.kind() == "implicit_parameter").then_some(node)),
    );
    for word in modifiers(s, node) {
        match word {
            "ref" | "out" => s.op(id, Op::RefMut),
            "in" | "readonly" => s.op(id, Op::Ref),
            "this" => s.flag(id, flag::METHOD),
            _ => {}
        }
    }
    decorators(s, node);
    if let Some(ty) = node.child_by_field_name("type") {
        written(s, ty, Role::Type);
    }
    if let Some(value) = initial(node) {
        visit(s, value, Role::Default);
    }
    s.close();
    id
}

fn using(s: &mut Scope<'_, '_>, node: ts::Node<'_>, role: Role) {
    let id = s.open(Kind::Import, role, node);
    let alias = node.child_by_field_name("name");
    let path = kids(node).into_iter().rfind(|n| Some(*n) != alias);
    let text = path.map_or(String::new(), |n| spell(s, n));
    s.name(id, text.trim_start_matches("global::"));
    if has_token(node, "static") {
        s.flag(id, flag::STATIC);
    }
    let i = s.open(
        Kind::ImportName,
        Role::Child,
        alias.or(path).unwrap_or(node),
    );
    match alias {
        // `using X = A.B;` binds one name to the whole path.
        Some(alias) => {
            s.name(i, "");
            visit(s, alias, Role::Target);
        }
        None => s.name(i, "*"),
    }
    s.close();
    s.close();
}

// --------------------------------------------------------------------- types

/// A type as written: no white space, no comment, no name of a tuple element.
fn spell(s: &Scope<'_, '_>, node: ts::Node<'_>) -> String {
    let mut out = String::new();
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        if node.child_count() == 0 {
            out.push_str(s.text(node));
            continue;
        }
        let mut cursor = node.walk();
        let from = stack.len();
        let element = node.kind() == "tuple_element";
        let name = node.child_by_field_name("name").filter(|_| element);
        stack.extend(node.children(&mut cursor).filter(|n| {
            Some(*n) != name && !n.kind().contains("comment") && !n.kind().starts_with("preproc_")
        }));
        stack[from..].reverse();
    }
    out
}

/// A written type. `var` is no type: it asks for inference.
fn written(s: &mut Scope<'_, '_>, node: ts::Node<'_>, role: Role) {
    if node.kind() == "implicit_type" {
        return;
    }
    let env = s.env;
    s.cx.nested(role, node, |cx| {
        let s = &mut Scope { cx, env };
        let mut inner = node;
        let mut op = Op::None;
        while matches!(inner.kind(), "ref_type" | "scoped_type") {
            if inner.kind() == "ref_type" {
                op = if has_token(inner, "readonly") {
                    Op::Ref
                } else {
                    Op::RefMut
                };
            }
            let Some(next) = inner.child_by_field_name("type") else {
                break;
            };
            inner = next;
        }
        let id = s.open(Kind::Type, role, node);
        let spelled = spell(s, inner);
        s.name(id, &spelled);
        s.op(id, op);
        for part in type_parts(inner) {
            written(s, part, Role::Child);
        }
        s.close();
    });
}

/// The types a type is made of.
fn type_parts<'t>(node: ts::Node<'t>) -> Vec<ts::Node<'t>> {
    match node.kind() {
        "generic_name" => generics(node),
        "qualified_name" | "alias_qualified_name" => ["qualifier", "name"]
            .iter()
            .filter_map(|f| node.child_by_field_name(f))
            .flat_map(type_parts)
            .collect(),
        "array_type" | "nullable_type" | "pointer_type" => fields(node, "type"),
        "tuple_type" | "function_pointer_type" => kids(node)
            .into_iter()
            .filter_map(|n| match n.kind() {
                "tuple_element" | "function_pointer_parameter" => n.child_by_field_name("type"),
                "calling_convention" => None,
                _ => Some(n),
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The type arguments of `F<A, B>`, or of the last name of `a.F<A, B>`.
fn generics<'t>(node: ts::Node<'t>) -> Vec<ts::Node<'t>> {
    if node.kind() == "generic_name" {
        let lists = of_kind(node, "type_argument_list");
        return lists.into_iter().flat_map(kids).collect();
    }
    match node.child_by_field_name("name") {
        Some(name) if name.kind() == "generic_name" => generics(name),
        _ => Vec::new(),
    }
}

// --------------------------------------------------------------- expressions

/// What is called, then the type arguments of the call.
fn callee(s: &mut Scope<'_, '_>, node: ts::Node<'_>) {
    let mut inner = node;
    while matches!(inner.kind(), "nullable_type" | "ref_type") {
        let Some(next) = inner.child_by_field_name("type") else {
            break;
        };
        inner = next;
    }
    if matches!(inner.kind(), "array_type" | "pointer_type" | "tuple_type") {
        let text = spell(s, inner);
        s.leaf(Kind::Name, Role::Callee, node, &text);
    } else {
        visit(s, inner, Role::Callee);
    }
    // `a?.F<int>()`: the last link of the chain holds the arguments.
    while inner.kind() == "conditional_access_expression" {
        let Some(last) = kids(inner).last().copied() else {
            break;
        };
        inner = last;
    }
    for ty in generics(inner) {
        written(s, ty, Role::Type);
    }
}

fn arguments(s: &mut Scope<'_, '_>, list: ts::Node<'_>, role: Role) {
    let env = Env {
        receiver: None,
        ..s.env
    };
    let s = &mut Scope { cx: s.cx, env };
    for argument in kids(list) {
        visit(s, argument, role);
    }
}

/// First byte of a chain: a link of `a?.b.c` starts where `a` does.
fn chain_start(s: &Scope<'_, '_>, node: ts::Node<'_>) -> usize {
    let start = node.start_byte();
    let mut left = node;
    while let Some(first) = left.child(0) {
        left = first;
        if left.kind().ends_with("_binding_expression") {
            return s.env.receiver.map_or(start, |r| r.start);
        }
    }
    start
}

fn open_link(s: &mut Scope<'_, '_>, kind: Kind, node: ts::Node<'_>, role: Role) -> NodeId {
    let start = match s.env.receiver {
        Some(_) => chain_start(s, node),
        None => node.start_byte(),
    };
    s.b.open(kind, role, start, node.end_byte())
}

/// `a?.b.c()`: the links are read with `a` waiting for the innermost one.
fn optional(s: &mut Scope<'_, '_>, node: ts::Node<'_>, role: Role) {
    let Some(condition) = node.child_by_field_name("condition") else {
        return;
    };
    let link = kids(node).into_iter().rfind(|n| *n != condition);
    let Some(link) = link else {
        return visit(s, condition, role);
    };
    let receiver = Receiver {
        node: condition,
        outer: s.env.receiver,
        start: chain_start(s, condition),
    };
    let env = Env {
        receiver: Some(&receiver),
        ..s.env
    };
    visit(&mut Scope { cx: s.cx, env }, link, role);
}

/// The object a link of a chain applies to.
fn received(s: &mut Scope<'_, '_>) {
    if let Some(receiver) = s.env.receiver {
        let env = Env {
            receiver: receiver.outer,
            ..s.env
        };
        visit(&mut Scope { cx: s.cx, env }, receiver.node, Role::Object);
    }
}

/// `new T(a) { X = 1 }`; `ty` is the declared type of a bare `new(a)`.
fn creation(s: &mut Scope<'_, '_>, node: ts::Node<'_>, ty: Option<ts::Node<'_>>, role: Role) {
    let ty = node.child_by_field_name("type").or(ty);
    let list = of_kind(node, "argument_list").first().copied();
    let values = of_kind(node, "initializer_expression").first().copied();
    let empty = list.is_none_or(|l| kids(l).is_empty());
    if let Some(values) = values {
        s.open(Kind::Composite, role, node);
        if empty {
            if let Some(ty) = ty {
                written(s, ty, Role::Type);
            }
        } else {
            s.open(Kind::Spread, Role::Child, node);
            construct(s, node, ty, list, Role::Value);
            s.close();
        }
        members(s, values);
        s.close();
    } else {
        construct(s, node, ty, list, role);
    }
}

fn construct(
    s: &mut Scope<'_, '_>,
    node: ts::Node<'_>,
    ty: Option<ts::Node<'_>>,
    list: Option<ts::Node<'_>>,
    role: Role,
) {
    let id = s.open(Kind::Call, role, node);
    s.flag(id, flag::NEW);
    match ty {
        Some(ty) => callee(s, ty),
        None => {
            s.leaf(Kind::Name, Role::Callee, node, "");
        }
    }
    if let Some(list) = list {
        arguments(s, list, Role::Arg);
    }
    s.close();
}

/// `{ X = 1, ["k"] = 2, { key, value }, item }`
fn members(s: &mut Scope<'_, '_>, node: ts::Node<'_>) {
    for item in kids(node) {
        match item.kind() {
            "assignment_expression" if has_token(item, "=") => {
                let id = s.open(Kind::Entry, Role::Child, item);
                if let Some(left) = item.child_by_field_name("left") {
                    if left.kind() == "identifier" {
                        label(s, id, Some(left));
                    } else {
                        for key in kids(left) {
                            visit(s, key, Role::Key);
                        }
                    }
                }
                match item.child_by_field_name("right") {
                    Some(value) if value.kind() == "initializer_expression" => {
                        nest(s, value, Role::Value)
                    }
                    value => given(s, item, value),
                }
                s.close();
            }
            // `Add(key, value)`
            "initializer_expression" => match kids(item).as_slice() {
                [key, value] => {
                    s.open(Kind::Entry, Role::Child, item);
                    visit(s, *key, Role::Key);
                    visit(s, *value, Role::Value);
                    s.close();
                }
                [only] => visit(s, *only, Role::Child),
                many => {
                    s.open(Kind::Tuple, Role::Child, item);
                    for part in many {
                        visit(s, *part, Role::Child);
                    }
                    s.close();
                }
            },
            _ => visit(s, item, Role::Child),
        }
    }
}

fn nest(s: &mut Scope<'_, '_>, node: ts::Node<'_>, role: Role) {
    let env = s.env;
    s.cx.nested(role, node, |cx| {
        let s = &mut Scope { cx, env };
        s.open(Kind::Composite, role, node);
        members(s, node);
        s.close();
    });
}

/// `new int[n]` is a call, `new int[] { 1, 2 }` a list of values.
fn array(s: &mut Scope<'_, '_>, node: ts::Node<'_>, role: Role) {
    let Some(ty) = node.child_by_field_name("type") else {
        return;
    };
    if let Some(values) = of_kind(node, "initializer_expression").first() {
        s.open(Kind::Composite, role, node);
        written(s, ty, Role::Type);
        for value in kids(*values) {
            visit(s, value, Role::Child);
        }
        s.close();
        return;
    }
    let mut sizes = Vec::new();
    let mut ranks = String::new();
    let mut element = ty;
    while element.kind() == "array_type" {
        if let Some(rank) = element.child_by_field_name("rank") {
            let commas = s.text(rank).matches(',').count();
            ranks.insert_str(0, &format!("[{}]", ",".repeat(commas)));
            sizes.splice(0..0, kids(rank));
        }
        let Some(next) = element.child_by_field_name("type") else {
            break;
        };
        element = next;
    }
    let id = s.open(Kind::Call, role, node);
    s.flag(id, flag::NEW);
    let spelled = spell(s, element) + &ranks;
    s.leaf(Kind::Name, Role::Callee, ty, &spelled);
    for size in sizes {
        visit(s, size, Role::Arg);
    }
    s.close();
}

/// `from x in xs where p(x) select f(x)`. `into y` feeds the query before it
/// to the one after.
fn query(s: &mut Scope<'_, '_>, node: ts::Node<'_>, parts: &[ts::Node<'_>], role: Role) {
    let Some(end) = parts.last().map(|n| n.end_byte()) else {
        return;
    };
    let id = s.b.open(Kind::Comp, role, node.start_byte(), end);
    s.op(id, Op::Generator);
    let mut parts = parts;
    let mut open = false;
    if let Some(into) = parts.iter().rposition(|n| n.kind() == "identifier") {
        s.b.open(
            Kind::Clause,
            Role::Child,
            node.start_byte(),
            parts[into].end_byte(),
        );
        visit(s, parts[into], Role::Target);
        let env = s.env;
        s.cx.nested(Role::Iter, node, |cx| {
            query(&mut Scope { cx, env }, node, &parts[..into], Role::Iter)
        });
        parts = &parts[into + 1..];
        open = true;
    }
    for part in parts {
        let name = part.child_by_field_name("name");
        let ty = part.child_by_field_name("type");
        let mut rest = kids(*part);
        rest.retain(|n| Some(*n) != name && Some(*n) != ty);
        if open && !matches!(part.kind(), "where_clause") {
            s.close();
            open = false;
        }
        match part.kind() {
            "from_clause" => {
                s.open(Kind::Clause, Role::Child, *part);
                open = true;
                if let Some(ty) = ty {
                    written(s, ty, Role::Type);
                }
                field(s, *part, "name", Role::Target);
                for value in rest {
                    visit(s, value, Role::Iter);
                }
            }
            "where_clause" => {
                if !open {
                    s.open(Kind::Clause, Role::Child, *part);
                    open = true;
                }
                for test in rest {
                    visit(s, test, Role::Guard);
                }
            }
            "let_clause" => {
                s.open(Kind::Let, Role::Child, *part);
                field(s, *part, "name", Role::Target);
                for value in rest {
                    visit(s, value, Role::Value);
                }
                s.close();
            }
            "join_clause" => join(s, *part, &rest),
            "order_by_clause" => {
                let id = s.open(Kind::Call, Role::Child, *part);
                s.flag(id, flag::MACRO);
                s.leaf(Kind::Name, Role::Callee, *part, "orderby");
                for key in rest {
                    let down = key.next_sibling().is_some_and(|n| n.kind() == "descending");
                    if down {
                        let id = s.open(Kind::NamedArg, Role::Arg, key);
                        s.name(id, "descending");
                        visit(s, key, Role::Value);
                        s.close();
                    } else {
                        visit(s, key, Role::Arg);
                    }
                }
                s.close();
            }
            "group_clause" => {
                if let [value, key] = rest.as_slice() {
                    visit(s, *value, Role::Value);
                    visit(s, *key, Role::Key);
                }
            }
            "select_clause" => {
                for value in rest {
                    visit(s, value, Role::Value);
                }
            }
            _ => visit(s, *part, Role::Child),
        }
    }
    if open {
        s.close();
    }
    s.close();
}

/// `join y in ys on a equals b`: a guarded clause. With `into g`, `g` is the
/// query of the matching `y`.
fn join(s: &mut Scope<'_, '_>, node: ts::Node<'_>, rest: &[ts::Node<'_>]) {
    let into = of_kind(node, "join_into_clause").first().copied();
    if let Some(into) = into {
        s.open(Kind::Let, Role::Child, node);
        field(s, into, "name", Role::Target);
        let id = s.open(Kind::Comp, Role::Value, node);
        s.op(id, Op::Generator);
    }
    s.open(Kind::Clause, Role::Child, node);
    if let Some(ty) = node.child_by_field_name("type") {
        written(s, ty, Role::Type);
    }
    field(s, node, "name", Role::Target);
    if let [source, left, right, ..] = rest {
        visit(s, *source, Role::Iter);
        let id = s.b.open(
            Kind::Binary,
            Role::Guard,
            left.start_byte(),
            right.end_byte(),
        );
        s.op(id, Op::Eq);
        visit(s, *left, Role::Left);
        visit(s, *right, Role::Right);
        s.close();
    }
    s.close();
    if into.is_some() {
        field(s, node, "name", Role::Value);
        s.close();
        s.close();
    }
}

fn template(s: &mut Scope<'_, '_>, node: ts::Node<'_>, role: Role) {
    let holes = of_kind(node, "interpolation");
    if holes.is_empty() {
        s.literal(role, node, Op::Str);
        return;
    }
    let id = s.open(Kind::Template, role, node);
    let text = s.text(node);
    s.name(id, text);
    for hole in holes {
        let inner = kids(hole)
            .into_iter()
            .find(|n| !n.kind().starts_with("interpolation_"));
        if let Some(value) = inner {
            visit(s, value, Role::Part);
        }
    }
    s.close();
}

// ------------------------------------------------------------------ patterns

/// `x is p`: a type test, or a comparison with a pattern.
fn test(s: &mut Scope<'_, '_>, node: ts::Node<'_>, role: Role) {
    let (Some(left), Some(right)) = (
        node.child_by_field_name("expression")
            .or(node.child_by_field_name("left")),
        node.child_by_field_name("pattern")
            .or(node.child_by_field_name("right")),
    ) else {
        return;
    };
    let mut pattern = right;
    let mut not = false;
    if node.kind() == "is_pattern_expression" && right.kind() == "negated_pattern" {
        if let Some(inner) = kids(right).first() {
            pattern = plain(*inner);
            not = true;
        }
    }
    let is_type = node.kind() == "is_expression"
        || matches!(pattern.kind(), "type_pattern" | "declaration_pattern")
        || pattern.kind() == "recursive_pattern" && pattern.child_by_field_name("type").is_some();
    if not && is_type {
        let id = s.open(Kind::Unary, role, node);
        s.op(id, Op::Not);
    }
    let inner = if not && is_type { Role::Value } else { role };
    let id = s.open(Kind::Binary, inner, node);
    s.op(
        id,
        match (is_type, not) {
            (true, _) => Op::InstanceOf,
            (false, true) => Op::IsNot,
            (false, false) => Op::Is,
        },
    );
    visit(s, left, Role::Left);
    if node.kind() == "is_expression" {
        written(s, pattern, Role::Right);
    } else {
        visit(s, pattern, Role::Right);
    }
    s.close();
    if not && is_type {
        s.close();
    }
}

fn plain(mut pattern: ts::Node<'_>) -> ts::Node<'_> {
    while pattern.kind() == "parenthesized_pattern" {
        match kids(pattern).first() {
            Some(inner) => pattern = *inner,
            None => break,
        }
    }
    pattern
}

/// The name or names a pattern binds.
fn designation<'t>(node: ts::Node<'t>) -> Option<ts::Node<'t>> {
    let names =
        |n: &ts::Node<'_>| matches!(n.kind(), "discard" | "parenthesized_variable_designation");
    node.child_by_field_name("name")
        .or(kids(node).into_iter().rfind(names))
}

/// `pattern name` is an `Item`: what is matched, then what it binds.
fn bound(
    s: &mut Scope<'_, '_>,
    node: ts::Node<'_>,
    role: Role,
    inner: impl FnOnce(&mut Scope<'_, '_>, Role),
) {
    match designation(node) {
        Some(name) => {
            s.open(Kind::Item, role, node);
            inner(s, Role::Value);
            visit(s, name, Role::Target);
            s.close();
        }
        None => inner(s, role),
    }
}

/// `Point(0, _) { Z: 1 } p`
fn recursive(s: &mut Scope<'_, '_>, node: ts::Node<'_>, role: Role) {
    bound(s, node, role, |s, role| {
        let ty = node.child_by_field_name("type");
        let places = of_kind(node, "positional_pattern_clause");
        let properties = of_kind(node, "property_pattern_clause");
        if places.is_empty() && properties.is_empty() {
            // `(pattern) name`
            for inner in kids(node).into_iter().take(1) {
                visit(s, inner, role);
            }
            return;
        }
        let tuple = ty.is_none() && properties.is_empty();
        s.open(
            if tuple { Kind::Tuple } else { Kind::Composite },
            role,
            node,
        );
        if let Some(ty) = ty {
            written(s, ty, Role::Type);
        }
        for clause in places.into_iter().chain(properties) {
            for part in kids(clause) {
                visit(s, part, Role::Child);
            }
        }
        s.close();
    });
}

/// `A or B or C` is one set.
fn choices(s: &mut Scope<'_, '_>, node: ts::Node<'_>) {
    let mut stack = vec![node];
    while let Some(next) = stack.pop() {
        if next.kind() == "or_pattern" {
            stack.extend(next.child_by_field_name("right"));
            stack.extend(next.child_by_field_name("left"));
        } else {
            visit(s, next, Role::Child);
        }
    }
}

// ------------------------------------------------------------------ dispatch

fn dispatch(s: &mut Scope<'_, '_>, node: ts::Node<'_>, role: Role) {
    let one = |s: &mut Scope<'_, '_>, kind: Kind, each: Role| {
        let id = s.open(kind, role, node);
        for child in kids(node) {
            visit(s, child, each);
        }
        s.close();
        id
    };
    let unary = |s: &mut Scope<'_, '_>, op: Op| {
        let id = one(s, Kind::Unary, Role::Value);
        s.op(id, op);
    };
    // `checked(e)`, `default(T)`: a call of a keyword.
    let keyword = |s: &mut Scope<'_, '_>, name: &str| {
        let id = s.open(Kind::Call, role, node);
        s.flag(id, flag::MACRO);
        s.leaf(Kind::Name, Role::Callee, node, name);
        let ty = node.child_by_field_name("type");
        for child in kids(node).into_iter().filter(|n| Some(*n) != ty) {
            visit(s, child, Role::Arg);
        }
        if let Some(ty) = ty {
            written(s, ty, Role::Type);
        }
        s.close();
    };
    let typed = |s: &mut Scope<'_, '_>, op: Op| {
        let id = s.open(Kind::Unary, role, node);
        s.op(id, op);
        match node.child_by_field_name("type") {
            Some(ty) if ty.kind() != "implicit_type" => written(s, ty, Role::Value),
            _ => given(s, node, None),
        }
        s.close();
    };
    match node.kind() {
        // Transparent wrappers.
        "expression_statement"
        | "parenthesized_expression"
        | "parenthesized_pattern"
        | "global_statement"
        | "collection_element"
        | "expression_element"
        // Loose pieces of a broken file.
        | "accessor_declaration"
        | "accessor_list"
        | "argument_list"
        | "arrow_expression_clause"
        | "attribute_argument_list"
        | "base_list"
        | "bracketed_argument_list"
        | "bracketed_parameter_list"
        | "catch_declaration"
        | "declaration_list"
        | "enum_member_declaration_list"
        | "explicit_interface_specifier"
        | "finally_clause"
        | "from_clause"
        | "function_pointer_parameter"
        | "group_clause"
        | "interpolation"
        | "join_clause"
        | "join_into_clause"
        | "let_clause"
        | "order_by_clause"
        | "parameter_list"
        | "positional_pattern_clause"
        | "property_pattern_clause"
        | "receiver_parameter"
        | "tuple_element"
        | "type_argument_list"
        | "type_parameter"
        | "type_parameter_constraint"
        | "type_parameter_constraints_clause"
        | "type_parameter_list"
        | "variable_declarator"
        | "when_clause"
        | "where_clause" => {
            for child in kids(node) {
                visit(s, child, role);
            }
        }
        "empty_statement" | "modifier" | "calling_convention" | "constructor_constraint"
        | "attribute_target_specifier" | "escape_sequence" => {}
        kind if kind.starts_with("interpolation_") || kind.ends_with("_content") => {}
        "raw_string_start" | "raw_string_end" => {}
        "block" => {
            s.open(Kind::Block, role, node);
            list(s, &all(node));
            s.close();
        }

        // Declarations.
        "using_directive" => using(s, node, role),
        "extern_alias_directive" => {
            let id = s.open(Kind::Import, role, node);
            label(s, id, node.child_by_field_name("name"));
            s.close();
        }
        "global_attribute" | "attribute_list" => {
            for attribute in of_kind(node, "attribute") {
                visit(s, attribute, role);
            }
        }
        "attribute" => decorator(s, node, role),
        "namespace_declaration" | "file_scoped_namespace_declaration" => namespace(s, node, role),
        "class_declaration" | "struct_declaration" => class(s, node, Op::Struct, role),
        "interface_declaration" => class(s, node, Op::Interface, role),
        "record_declaration" => class(s, node, Op::Record, role),
        "union_declaration" => class(s, node, Op::Union, role),
        "enum_declaration" => class(s, node, Op::Enum, role),
        "enum_member_declaration" => {
            let id = s.open(Kind::Let, role, node);
            s.flag(id, flag::VALUED);
            decorators(s, node);
            field(s, node, "name", Role::Target);
            field(s, node, "value", Role::Value);
            s.close();
        }
        "extension_declaration" => extension(s, node, role),
        "delegate_declaration" => delegate(s, node, role),
        "method_declaration"
        | "constructor_declaration"
        | "destructor_declaration"
        | "operator_declaration"
        | "conversion_operator_declaration"
        | "local_function_statement" => define(s, node, role),
        "property_declaration" | "indexer_declaration" | "event_declaration" => {
            property(s, node, role)
        }
        "field_declaration" | "event_field_declaration" | "local_declaration_statement" => {
            let member = node.kind() != "local_declaration_statement";
            let flags = flags(s, node, member) | constant(s, node);
            for declaration in of_kind(node, "variable_declaration") {
                variables(s, declaration, node, role, flags);
            }
        }
        "variable_declaration" => variables(s, node, node, role, 0),
        "parameter" => {
            param(s, node, role);
        }

        // Control.
        "if_statement" => {
            s.open(Kind::If, role, node);
            field(s, node, "condition", Role::Cond);
            branch(s, node, "consequence", Role::Then);
            match node.child_by_field_name("alternative") {
                Some(other) if other.kind() == "if_statement" => visit(s, other, Role::Else),
                Some(other) => suite(s, other, Role::Else),
                None => {}
            }
            s.close();
        }
        "conditional_expression" => {
            let id = s.open(Kind::If, role, node);
            s.flag(id, flag::VALUED);
            field(s, node, "condition", Role::Cond);
            field(s, node, "consequence", Role::Then);
            field(s, node, "alternative", Role::Else);
            s.close();
        }
        "while_statement" | "do_statement" => {
            let id = s.open(Kind::Loop, role, node);
            let last = node.kind() == "do_statement";
            s.op(id, if last { Op::DoWhile } else { Op::While });
            field(s, node, "condition", Role::Cond);
            branch(s, node, "body", Role::Body);
            s.close();
        }
        "for_statement" => {
            let id = s.open(Kind::Loop, role, node);
            s.op(id, Op::ForC);
            for (name, role) in [
                ("initializer", Role::Init),
                ("condition", Role::Cond),
                ("update", Role::Step),
            ] {
                for part in fields(node, name) {
                    visit(s, part, role);
                }
            }
            branch(s, node, "body", Role::Body);
            s.close();
        }
        "foreach_statement" => {
            let id = s.open(Kind::Loop, role, node);
            s.op(id, Op::ForEach);
            if has_token(node, "await") {
                s.flag(id, flag::ASYNC);
            }
            if let Some(ty) = node.child_by_field_name("type") {
                written(s, ty, Role::Type);
            }
            if let Some(left) = node.child_by_field_name("left") {
                targets(s, left);
            }
            field(s, node, "right", Role::Iter);
            branch(s, node, "body", Role::Body);
            s.close();
        }
        "break_statement" | "continue_statement" => {
            let leave = node.kind() == "break_statement";
            let id = s.open(if leave { Kind::Break } else { Kind::Continue }, role, node);
            if let Some(name) = node.child_by_field_name("label") {
                label(s, id, Some(name));
            }
            s.close();
        }
        "return_statement" => {
            one(s, Kind::Return, Role::Value);
        }
        "throw_statement" | "throw_expression" => {
            one(s, Kind::Throw, Role::Value);
        }
        "yield_statement" => {
            // `yield break` ends the iterator.
            let ends = has_token(node, "break");
            one(s, if ends { Kind::Return } else { Kind::Yield }, Role::Value);
            if let Some(function) = s.env.function {
                s.flag(function, flag::GENERATOR);
            }
        }
        "goto_statement" => {
            let id = s.open(Kind::Goto, role, node);
            let place = kids(node).first().map_or("", |n| s.text(*n));
            match token(node, &["case", "default"]) {
                Some("case") => s.name(id, &format!("case {place}")),
                Some(_) => s.name(id, "default"),
                None => s.name(id, place.trim_start_matches('@')),
            }
            s.close();
        }
        "labeled_statement" => {
            let id = s.open(Kind::Label, role, node);
            let inner = kids(node);
            label(s, id, inner.first().copied());
            for body in inner.into_iter().skip(1) {
                suite(s, body, Role::Body);
            }
            s.close();
        }
        "try_statement" => {
            s.open(Kind::Try, role, node);
            branch(s, node, "body", Role::Body);
            for clause in kids(node) {
                match clause.kind() {
                    "catch_clause" => visit(s, clause, Role::Catch),
                    "finally_clause" => {
                        for body in of_kind(clause, "block") {
                            visit(s, body, Role::Finally);
                        }
                    }
                    _ => {}
                }
            }
            s.close();
        }
        "catch_clause" => {
            s.open(Kind::Catch, role, node);
            for declaration in of_kind(node, "catch_declaration") {
                if let Some(ty) = declaration.child_by_field_name("type") {
                    written(s, ty, Role::Type);
                }
                field(s, declaration, "name", Role::Target);
            }
            for filter in of_kind(node, "catch_filter_clause") {
                for test in kids(filter) {
                    visit(s, test, Role::Guard);
                }
            }
            branch(s, node, "body", Role::Body);
            s.close();
        }
        "using_statement" | "lock_statement" | "fixed_statement" | "unsafe_statement"
        | "checked_statement" => {
            let id = s.open(Kind::With, role, node);
            let words = ["using", "lock", "fixed", "unsafe", "checked", "unchecked"];
            let word = token(node, &words).unwrap_or("");
            s.op(
                id,
                match word {
                    "using" | "fixed" => Op::Using,
                    "lock" => Op::Lock,
                    "unsafe" => Op::Unsafe,
                    _ => Op::None,
                },
            );
            if matches!(word, "fixed" | "checked" | "unchecked") {
                s.name(id, word);
            }
            if has_token(node, "await") {
                s.flag(id, flag::ASYNC);
            }
            items(s, node);
            let mut inner = kids(node);
            let body = inner.pop();
            inner.retain(|n| n.kind() != "variable_declaration");
            for value in inner {
                s.open(Kind::Item, Role::Item, value);
                visit(s, value, Role::Value);
                s.close();
            }
            suite(s, body.unwrap_or(node), Role::Body);
            s.close();
        }
        "switch_statement" => {
            s.open(Kind::Switch, role, node);
            field(s, node, "value", Role::Subject);
            if let Some(body) = node.child_by_field_name("body") {
                sections(s, &of_kind(body, "switch_section"));
            }
            s.close();
        }
        "switch_expression" => {
            let id = s.open(Kind::Switch, role, node);
            s.flag(id, flag::VALUED);
            for (i, child) in kids(node).into_iter().enumerate() {
                visit(s, child, if i == 0 { Role::Subject } else { Role::Case });
            }
            s.close();
        }
        "switch_expression_arm" => {
            let id = s.open(Kind::Case, role, node);
            let mut parts = kids(node);
            let value = parts.pop();
            if let [only] = parts.as_slice() {
                if only.kind() == "discard" {
                    s.flag(id, flag::DEFAULT);
                }
            }
            for part in parts {
                if part.kind() == "when_clause" {
                    for test in kids(part) {
                        visit(s, test, Role::Guard);
                    }
                } else {
                    visit(s, part, Role::Pattern);
                }
            }
            if let Some(value) = value {
                visit(s, value, Role::Body);
            }
            s.close();
        }

        // Names and access.
        "identifier" | "implicit_parameter" => {
            let text = word(s, node);
            s.leaf(Kind::Name, role, node, text);
        }
        "discard" => {
            s.leaf(Kind::Name, role, node, "_");
        }
        "predefined_type" => {
            let text = s.text(node);
            s.leaf(Kind::Name, role, node, text);
        }
        "this" => {
            s.open(Kind::This, role, node);
            s.close();
        }
        "base" => {
            s.open(Kind::Super, role, node);
            s.close();
        }
        // `List<int>.Empty` names a type; `F<int>` alone a chosen generic.
        "generic_name" if role == Role::Object => written(s, node, role),
        "generic_name" => {
            let name = of_kind(node, "identifier").first().copied().unwrap_or(node);
            let text = word(s, name);
            if role == Role::Callee {
                s.leaf(Kind::Name, role, name, text);
            } else {
                s.open(Kind::Index, role, node);
                s.leaf(Kind::Name, Role::Object, name, text);
                for ty in generics(node) {
                    written(s, ty, Role::Index);
                }
                s.close();
            }
        }
        "member_access_expression"
        | "member_binding_expression"
        | "qualified_name"
        | "alias_qualified_name" => {
            let id = open_link(s, Kind::Member, node, role);
            if let Some(name) = node.child_by_field_name("name") {
                let plain = match name.kind() {
                    "generic_name" => of_kind(name, "identifier").first().copied(),
                    _ => None,
                };
                label(s, id, Some(plain.unwrap_or(name)));
            }
            if node.kind() == "member_binding_expression" {
                s.flag(id, flag::OPTIONAL);
                received(s);
            }
            for name in ["expression", "qualifier", "alias"] {
                field(s, node, name, Role::Object);
            }
            if role != Role::Callee {
                for ty in generics(node) {
                    written(s, ty, Role::Type);
                }
            }
            s.close();
        }
        // `[x]` without a chain: an attribute or a list cut short.
        "element_binding_expression" if s.env.receiver.is_none() => {
            one(s, Kind::List, Role::Child);
        }
        "element_access_expression" | "element_binding_expression" => {
            let id = open_link(s, Kind::Index, node, role);
            if node.kind() == "element_binding_expression" {
                s.flag(id, flag::OPTIONAL);
                received(s);
                arguments(s, node, Role::Index);
            } else {
                field(s, node, "expression", Role::Object);
                if let Some(list) = node.child_by_field_name("subscript") {
                    arguments(s, list, Role::Index);
                }
            }
            s.close();
        }
        "conditional_access_expression" => optional(s, node, role),

        // Calls.
        "invocation_expression" => {
            open_link(s, Kind::Call, node, role);
            if let Some(function) = node.child_by_field_name("function") {
                callee(s, function);
            }
            if let Some(list) = node.child_by_field_name("arguments") {
                arguments(s, list, Role::Arg);
            }
            s.close();
        }
        "argument" | "attribute_argument" => {
            let name = node.child_by_field_name("name");
            let mut inner = role;
            if let Some(name) = name {
                let id = s.open(Kind::NamedArg, role, node);
                label(s, id, Some(name));
                inner = Role::Value;
            }
            let passed = token(node, &["ref", "out", "in"]);
            if let Some(word) = passed {
                let id = s.open(Kind::Unary, inner, node);
                s.op(id, if word == "in" { Op::Ref } else { Op::RefMut });
                inner = Role::Value;
            }
            for value in kids(node).into_iter().filter(|n| Some(*n) != name) {
                visit(s, value, inner);
            }
            if passed.is_some() {
                s.close();
            }
            if name.is_some() {
                s.close();
            }
        }
        "declaration_expression" => {
            s.open(Kind::Let, role, node);
            // `var (a, b)` or one name.
            match declared(s, node) {
                Some(names) => names.into_iter().for_each(|n| visit(s, n, Role::Target)),
                None => field(s, node, "name", Role::Target),
            }
            if let Some(ty) = node.child_by_field_name("type") {
                written(s, ty, Role::Type);
            }
            s.close();
        }
        "object_creation_expression" | "implicit_object_creation_expression" => {
            creation(s, node, None, role)
        }
        "array_creation_expression" | "stackalloc_expression" => array(s, node, role),
        "implicit_array_creation_expression" | "implicit_stackalloc_expression" => {
            s.open(Kind::List, role, node);
            for values in of_kind(node, "initializer_expression") {
                for value in kids(values) {
                    visit(s, value, Role::Child);
                }
            }
            s.close();
        }
        "anonymous_object_creation_expression" => {
            s.open(Kind::Composite, role, node);
            let inner = kids(node);
            let mut i = 0;
            while let Some(value) = inner.get(i) {
                let named = value.next_sibling().is_some_and(|n| n.kind() == "=");
                let (name, value) = match inner.get(i + 1) {
                    Some(next) if named => (Some(*value), *next),
                    // `new { user.Name }`: the member names the entry.
                    _ => {
                        let last = value.child_by_field_name("name");
                        (last.or(Some(*value)).filter(|n| n.kind() == "identifier"), *value)
                    }
                };
                i += if named { 2 } else { 1 };
                let id = s.open(Kind::Entry, Role::Child, value);
                if name.is_some() {
                    label(s, id, name);
                }
                visit(s, value, Role::Value);
                s.close();
            }
            s.close();
        }
        "with_expression" => {
            s.open(Kind::Composite, role, node);
            for (i, child) in kids(node).into_iter().enumerate() {
                if i == 0 {
                    s.open(Kind::Spread, Role::Child, child);
                    visit(s, child, Role::Value);
                } else {
                    let id = s.open(Kind::Entry, Role::Child, child);
                    label(s, id, kids(child).first().copied());
                    given(s, child, initial(child));
                }
                s.close();
            }
            s.close();
        }
        "lambda_expression" | "anonymous_method_expression" => {
            let list = node.child_by_field_name("parameters");
            let bare = list.filter(|l| l.kind() == "implicit_parameter");
            let body = node
                .child_by_field_name("body")
                .or(of_kind(node, "block").first().copied());
            let head = Head {
                node,
                name: String::new(),
                flags: flags(s, node, false) | flag::LAMBDA,
                attributes: Some(node),
                // `(ref x) => …` lists its parameters on the lambda itself.
                params: list.map(|l| if bare.is_some() { node } else { l }),
                value: None,
                returns: node.child_by_field_name("type"),
                first: None,
                valued: true,
            };
            function(s, &head, body, role);
        }

        // Operators.
        "assignment_expression" => assign(s, node, role),
        "binary_expression" => {
            let id = s.open(Kind::Binary, role, node);
            let op = node.child_by_field_name("operator").map_or("", |o| o.kind());
            s.op(id, operator(op));
            field(s, node, "left", Role::Left);
            field(s, node, "right", Role::Right);
            s.close();
        }
        "prefix_unary_expression" | "postfix_unary_expression" | "unary_expression" => {
            let words = ["++", "--", "!", "-", "+", "~", "^", "&", "*"];
            match token(node, &words) {
                Some("++") => step(s, node, Op::Add, role),
                Some("--") => step(s, node, Op::Sub, role),
                Some("!") if node.kind() == "postfix_unary_expression" => {
                    let id = open_link(s, Kind::Unary, node, role);
                    s.op(id, Op::NonNull);
                    for child in kids(node) {
                        visit(s, child, Role::Value);
                    }
                    s.close();
                }
                Some("!") => unary(s, Op::Not),
                // `^1` counts from the end, as `-1` in Python.
                Some("-" | "^") => unary(s, Op::Neg),
                Some("~") => unary(s, Op::BitNot),
                Some("&") => unary(s, Op::Ref),
                Some("*") => unary(s, Op::Deref),
                _ => unary(s, Op::Pos),
            }
        }
        "await_expression" => unary(s, Op::Await),
        "ref_expression" => unary(s, Op::RefMut),
        "typeof_expression" => typed(s, Op::TypeOf),
        "sizeof_expression" => typed(s, Op::SizeOf),
        "is_expression" | "is_pattern_expression" => test(s, node, role),
        "as_expression" | "cast_expression" => {
            let id = s.open(Kind::Cast, role, node);
            let soft = node.kind() == "as_expression";
            if soft {
                s.flag(id, flag::OPTIONAL);
            }
            let (ty, value) = if soft { ("right", "left") } else { ("type", "value") };
            match node.child_by_field_name(ty) {
                Some(ty) if ty.kind() != "implicit_type" => written(s, ty, Role::Type),
                ty => {
                    s.leaf(Kind::Type, Role::Type, ty.unwrap_or(node), "var");
                }
            }
            field(s, node, value, Role::Value);
            s.close();
        }
        "checked_expression" | "unsafe_expression" => {
            let word = token(node, &["checked", "unchecked", "unsafe"]);
            keyword(s, word.unwrap_or(""))
        }
        "makeref_expression" => keyword(s, "__makeref"),
        "reftype_expression" => keyword(s, "__reftype"),
        "refvalue_expression" => keyword(s, "__refvalue"),
        "default_expression" if node.child_by_field_name("type").is_some() => {
            keyword(s, "default")
        }
        "default_expression" => {
            s.literal(role, node, Op::Null);
        }
        "with_element" => {
            s.open(Kind::Call, role, node);
            s.leaf(Kind::Name, Role::Callee, node, "with");
            if let Some(list) = node.child_by_field_name("arguments") {
                arguments(s, list, Role::Arg);
            }
            s.close();
        }
        "range_expression" => {
            // `xs[1..n]` is the slice other languages write `xs[1:n]`.
            let kind = if role == Role::Index { Kind::Slice } else { Kind::Range };
            s.open(kind, role, node);
            let mut cursor = node.walk();
            let mut slot = Role::Lo;
            for child in node.children(&mut cursor) {
                if child.kind() == ".." {
                    slot = Role::Hi;
                } else if kids(node).contains(&child) {
                    visit(s, child, slot);
                }
            }
            s.close();
        }
        "query_expression" => query(s, node, &kids(node), role),

        // Containers.
        "collection_expression" | "initializer_expression" => {
            one(s, Kind::List, Role::Child);
        }
        "tuple_expression" | "parenthesized_variable_designation" => {
            one(s, Kind::Tuple, Role::Child);
        }
        "spread_element" => {
            one(s, Kind::Spread, Role::Value);
        }

        // Literals.
        "integer_literal" => {
            s.literal(role, node, Op::Int);
        }
        "real_literal" => {
            s.literal(role, node, Op::Float);
        }
        "boolean_literal" => {
            s.literal(role, node, Op::Bool);
        }
        "null_literal" => {
            s.literal(role, node, Op::Null);
        }
        "character_literal" => {
            s.literal(role, node, Op::Char);
        }
        "string_literal" | "verbatim_string_literal" | "raw_string_literal" => {
            let bytes = s.text(node).ends_with(['8']);
            s.literal(role, node, if bytes { Op::Bytes } else { Op::Str });
        }
        "interpolated_string_expression" => template(s, node, role),

        // Patterns.
        "constant_pattern" => {
            for child in kids(node) {
                // `List<int> =>` can only be a type.
                if child.kind() == "generic_name" {
                    written(s, child, role);
                } else {
                    visit(s, child, role);
                }
            }
        }
        "type_pattern" => {
            if let Some(ty) = node.child_by_field_name("type") {
                written(s, ty, role);
            }
        }
        "declaration_pattern" => {
            let ty = node.child_by_field_name("type");
            match ty.filter(|t| t.kind() != "implicit_type") {
                Some(ty) => bound(s, node, role, |s, role| written(s, ty, role)),
                None => {
                    if let Some(name) = designation(node) {
                        visit(s, name, role);
                    }
                }
            }
        }
        "var_pattern" => {
            if let Some(name) = designation(node) {
                visit(s, name, role);
            }
        }
        "recursive_pattern" => recursive(s, node, role),
        "subpattern" => {
            let mut parts = kids(node);
            let value = parts.pop();
            let Some(value) = value else { return };
            match parts.first() {
                Some(key) => {
                    let id = s.open(Kind::Entry, role, node);
                    if key.kind() == "identifier" {
                        label(s, id, Some(*key));
                    } else {
                        visit(s, *key, Role::Key);
                    }
                    visit(s, value, Role::Value);
                    s.close();
                }
                None => visit(s, value, role),
            }
        }
        "list_pattern" => {
            let name = designation(node);
            bound(s, node, role, |s, role| {
                s.open(Kind::List, role, node);
                for part in kids(node).into_iter().filter(|n| Some(*n) != name) {
                    visit(s, part, Role::Child);
                }
                s.close();
            });
        }
        "slice_pattern" => {
            s.open(Kind::Spread, role, node);
            match kids(node).first() {
                Some(inner) => visit(s, *inner, Role::Value),
                None => {
                    s.leaf(Kind::Name, Role::Value, node, "_");
                }
            }
            s.close();
        }
        "negated_pattern" => unary(s, Op::Not),
        "relational_pattern" => {
            let op = token(node, &["<", "<=", ">", ">="]).map_or(Op::None, operator);
            unary(s, op);
        }
        "and_pattern" => {
            let id = s.open(Kind::Binary, role, node);
            s.op(id, Op::And);
            field(s, node, "left", Role::Left);
            field(s, node, "right", Role::Right);
            s.close();
        }
        "or_pattern" => {
            s.open(Kind::Set, role, node);
            choices(s, node);
            s.close();
        }

        // Types met where an expression is expected.
        "array_type" | "nullable_type" | "pointer_type" | "tuple_type" | "ref_type"
        | "scoped_type" | "function_pointer_type" => written(s, node, role),
        "implicit_type" => {
            s.leaf(Kind::Name, role, node, "var");
        }

        _ => {
            let env = s.env;
            s.cx.opaque(role, node, |cx| {
                list(&mut Scope { cx, env }, &all(node))
            });
        }
    }
}
