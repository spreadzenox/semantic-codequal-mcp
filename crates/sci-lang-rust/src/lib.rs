//! Rust for the universal tree. Macros are in [`macros`].
mod macros;

use sci_uast::{flag, has_token, ts, Adapter, Cx, Kind, Lang, NodeId, Op, Role, Tree};

pub struct Rust;

impl Adapter for Rust {
    fn grammar(&self) -> ts::Language {
        tree_sitter_rust::LANGUAGE.into()
    }

    fn lang(&self) -> Lang {
        Lang::Rust
    }

    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>) {
        AsWritten.module(cx, root);
    }

    fn read(&self, source: &str) -> Tree {
        let mut best = AsWritten.read(source);
        if best.unread.is_empty() || STAND_INS.iter().any(|(_, letter)| source.contains(letter)) {
            return best;
        }
        let mut code = source.to_owned();
        // One patch may uncover the next error of the same pattern.
        for _ in 0..4 {
            if best.unread.is_empty() {
                break;
            }
            let Some(easier) = easier(&code, &best.unread) else {
                break;
            };
            let other = AsWritten.read(&easier);
            if unread_bytes(&other) >= unread_bytes(&best) {
                break;
            }
            (best, code) = (other, easier);
        }
        if code != source {
            for text in &mut best.strings {
                for (word, stand_in) in STAND_INS {
                    if text.contains(stand_in) {
                        *text = text.replace(stand_in, word);
                    }
                }
            }
        }
        best
    }
}

/// A missing token spans no byte, and is an error all the same.
fn unread_bytes(tree: &Tree) -> usize {
    let spans = tree.unread.iter().map(|(start, end)| end - start + 1);
    spans.sum::<u32>() as usize
}

struct AsWritten;

impl Adapter for AsWritten {
    fn grammar(&self) -> ts::Language {
        Rust.grammar()
    }

    fn lang(&self) -> Lang {
        Lang::Rust
    }

    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>) {
        macros::prepare(cx.source, root);
        if root.has_error() {
            broken(cx, root);
        } else {
            statements(cx, root, Tail::Drop, Owner::None);
        }
    }
}

/// An unclosed brace swallows the items after it. Where an item of the root
/// holds an error and what looks like the start of other items, each of them is
/// read on its own.
fn broken(cx: &mut Cx<'_>, root: ts::Node<'_>) {
    let items = kids(root);
    let mut healthy = 0;
    let mut i = 0;
    while i < items.len() {
        let from = items[i].start_byte();
        let bad = items[i].is_error() || items[i].has_error();
        let starts = if bad {
            starts(cx.source, from, items[i].end_byte())
        } else {
            Vec::new()
        };
        if starts.is_empty() {
            i += 1;
            continue;
        }
        statements_of(cx, root, &items[healthy..i], Tail::Drop, Owner::None);
        i += 1;
        // The last piece may go on in the next, equally lost, items.
        while i < items.len() && (items[i].is_error() || items[i].has_error()) {
            i += 1;
        }
        healthy = i;
        let end = items.get(i).map_or(cx.source.len(), ts::Node::start_byte);
        let mut edges = vec![from];
        edges.extend(self::starts(cx.source, from, end));
        edges.push(end);
        for pair in edges.windows(2) {
            if let Some(tree) = macros::parse_apart(pair[0]..pair[1]) {
                statements(cx, tree.root_node(), Tail::Drop, Owner::None);
            }
        }
    }
    statements_of(cx, root, &items[healthy..], Tail::Drop, Owner::None);
}

/// Lines after `from` where an item starts: at the margin, after a blank line or
/// a closing brace.
fn starts(source: &str, from: usize, end: usize) -> Vec<usize> {
    const WORDS: [&str; 18] = [
        "fn ",
        "pub ",
        "pub(",
        "impl",
        "struct ",
        "enum ",
        "trait ",
        "mod ",
        "use ",
        "const ",
        "static ",
        "type ",
        "unsafe ",
        "async ",
        "extern ",
        "macro_rules!",
        "#[",
        "///",
    ];
    let mut out = Vec::new();
    let (mut at, mut free) = (from, false);
    for line in source.get(from..end).unwrap_or("").split_inclusive('\n') {
        if free && WORDS.iter().any(|word| line.starts_with(word)) {
            out.push(at);
        }
        free = line.trim().is_empty() || line.starts_with('}');
        at += line.len();
    }
    out
}

/// Words the grammar takes for something else, and a letter of as many bytes to
/// parse in their place: a variable named `raw` (`&raw const x`), macros named
/// like a type or a keyword (`str![…]`, `try!(…)`).
const STAND_INS: [(&str, &str); 8] = [
    ("raw", "\u{16a0}"),
    ("try", TRY),
    ("str", "\u{16a6}"),
    ("u16", "\u{16a8}"),
    ("u32", "\u{16b1}"),
    ("u64", "\u{16b2}"),
    ("i32", "\u{16b7}"),
    ("i64", "\u{16b9}"),
];
pub(crate) const TRY: &str = "\u{16a2}";

/// The same file, byte for byte in place, without what the grammar trips on:
/// the words above, `unsafe extern "C" {` and `safe fn` of the 2024 edition,
/// `pub type T;` of foreign types, attributes inside the `unread` regions.
fn easier(source: &str, unread: &[(u32, u32)]) -> Option<String> {
    let mut code = source.as_bytes().to_vec();
    for (start, end) in unread {
        let (start, end) = (*start as usize, *end as usize);
        let mut at = start;
        let mut end = end;
        // The error may stop right before the attribute.
        if source[end..].trim_start().starts_with("#[") {
            end = source[end..].find(']').map_or(end, |close| end + close + 1);
        }
        while let Some(found) = source.get(at..end).and_then(|text| text.find("#[")) {
            let from = at + found;
            let mut depth = 0;
            let close = source[from..].bytes().position(|b| {
                depth += i32::from(b == b'[') - i32::from(b == b']');
                b == b']' && depth == 0
            });
            let Some(close) = close else { break };
            code[from..=from + close].fill(b' ');
            at = from + close + 1;
        }
    }
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let (mut at, mut before) = (0, ' ');
    while let Some(c) = source[at..].chars().next() {
        let rest = &source[at..];
        let length = rest.find(|c| !word(c)).unwrap_or(rest.len());
        let (token, next) = rest.split_at(length.max(c.len_utf8()));
        let follows = |words: &[&str]| words.iter().any(|w| next.trim_start().starts_with(w));
        let gone = match token {
            "unsafe" => {
                let abi = next
                    .trim_start()
                    .strip_prefix("extern")
                    .map(str::trim_start);
                let body = abi.map(|abi| {
                    let named = abi.strip_prefix('"').and_then(|a| a.split_once('"'));
                    named.map_or(abi, |(_, body)| body.trim_start())
                });
                body.is_some_and(|body| body.starts_with('{'))
            }
            "safe" => follows(&["fn ", "static "]),
            "pub" => {
                let declared = next.trim_start().strip_prefix("type ");
                declared.is_some_and(|d| d.trim_start().trim_start_matches(word).starts_with(';'))
            }
            _ => false,
        };
        let stand_in = STAND_INS.iter().find(|(name, _)| {
            *name == token
                && if token == "raw" {
                    before != '#' && !follows(&["const ", "mut ", "\"", "#"])
                } else {
                    next.starts_with('!') && !next.starts_with("!=")
                }
        });
        let place = at..at + token.len();
        if gone {
            code[place].fill(b' ');
        } else if let Some((_, letter)) = stand_in {
            code[place].copy_from_slice(letter.as_bytes());
        }
        before = c;
        at += token.len();
    }
    let code = String::from_utf8(code).ok()?;
    (code != source).then_some(code)
}

/// What the last expression of a block is for.
#[derive(Clone, Copy, PartialEq)]
enum Tail {
    Drop,
    Value,
    Return,
}

/// Where a declaration stands. Members of traits have no visibility of their own.
#[derive(Clone, Copy, PartialEq)]
enum Owner {
    None,
    Type,
    Trait,
}

/// Named children and `_`, which the grammar leaves anonymous.
fn kids<'t>(node: ts::Node<'t>) -> Vec<ts::Node<'t>> {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .filter(|n| (n.is_named() && !n.kind().ends_with("comment")) || n.kind() == "_")
        .collect()
}

fn child<'t>(node: ts::Node<'t>, kind: &str) -> Option<ts::Node<'t>> {
    kids(node).into_iter().find(|n| n.kind() == kind)
}

fn visit(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    cx.nested(role, node, |cx| dispatch(cx, node, role, true));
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

/// A child the contract requires: a hole in a broken file is `Unread`.
fn must(cx: &mut Cx<'_>, node: ts::Node<'_>, found: Option<ts::Node<'_>>, role: Role) {
    match found {
        Some(child) => visit(cx, child, role),
        None => {
            cx.open(Kind::Unread, role, node);
            cx.close();
        }
    }
}

fn need(cx: &mut Cx<'_>, node: ts::Node<'_>, name: &str, role: Role) {
    must(cx, node, node.child_by_field_name(name), role);
}

fn block(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, tail: Tail) {
    let id = cx.open(Kind::Block, role, node);
    if tail == Tail::Value {
        cx.flag(id, flag::VALUED);
    }
    statements(cx, node, tail, Owner::None);
    cx.close();
}

fn need_block(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, tail: Tail) {
    match child(node, "block") {
        Some(body) => block(cx, body, role, tail),
        None => must(cx, node, None, role),
    }
}

/// The last expression of a block, when no `;` drops its value.
fn tail_of<'t>(cx: &Cx<'_>, node: ts::Node<'t>) -> Option<ts::Node<'t>> {
    let last = *kids(node).last()?;
    match last.kind() {
        "expression_statement" if cx.text(last).ends_with(';') => None,
        "expression_statement" => kids(last).first().copied(),
        "let_declaration"
        | "use_declaration"
        | "empty_statement"
        | "macro_definition"
        | "associated_type"
        | "extern_crate_declaration"
        | "label" => None,
        kind if kind.ends_with("_item") => None,
        _ => Some(last),
    }
}

/// Does this tail give a value, or only leave?
fn yields(cx: &Cx<'_>, node: ts::Node<'_>, depth: usize) -> bool {
    if depth > 40 {
        return true;
    }
    let inside = |n: ts::Node<'_>| tail_of(cx, n).is_some_and(|t| yields(cx, t, depth + 1));
    match node.kind() {
        "return_expression"
        | "break_expression"
        | "continue_expression"
        | "for_expression"
        | "while_expression"
        | "loop_expression" => false,
        "block" => inside(node),
        "unsafe_block" => child(node, "block").is_some_and(inside),
        "if_expression" => {
            node.child_by_field_name("consequence").is_some_and(inside)
                || child_else(node).is_some_and(|e| yields(cx, e, depth + 1))
        }
        "match_expression" => node.child_by_field_name("body").is_some_and(|body| {
            kids(body)
                .iter()
                .filter_map(|arm| arm.child_by_field_name("value"))
                .any(|value| yields(cx, value, depth + 1))
        }),
        "macro_invocation" => !node.child_by_field_name("macro").is_some_and(|name| {
            matches!(
                cx.text(name),
                "panic" | "unreachable" | "todo" | "unimplemented"
            )
        }),
        _ => true,
    }
}

fn child_else(node: ts::Node<'_>) -> Option<ts::Node<'_>> {
    kids(node.child_by_field_name("alternative")?)
        .into_iter()
        .next()
}

fn statements(cx: &mut Cx<'_>, node: ts::Node<'_>, tail: Tail, owner: Owner) {
    statements_of(cx, node, &kids(node), tail, owner);
}

fn statements_of(
    cx: &mut Cx<'_>,
    node: ts::Node<'_>,
    all: &[ts::Node<'_>],
    tail: Tail,
    owner: Owner,
) {
    let last = tail_of(cx, node).map(|n| n.end_byte());
    let mut attributes = Vec::new();
    for child in all.iter().copied() {
        match child.kind() {
            "attribute_item" => attributes.push(child),
            "inner_attribute_item" => decorator(cx, child, Role::Child),
            "label" => {}
            _ => {
                let mut mode = Tail::Drop;
                if last == Some(child.end_byte())
                    && (tail == Tail::Value || (tail == Tail::Return && yields_tail(cx, node)))
                {
                    mode = tail;
                }
                item(cx, child, &attributes, Role::Child, mode, owner);
                attributes.clear();
            }
        }
    }
    for left in attributes {
        decorator(cx, left, Role::Child);
    }
}

fn yields_tail(cx: &Cx<'_>, node: ts::Node<'_>) -> bool {
    tail_of(cx, node).is_some_and(|t| yields(cx, t, 0))
}

/// One element of a list with the attributes written before it. A declaration
/// carries them; anything else under `cfg` is a conditional region.
fn item(
    cx: &mut Cx<'_>,
    node: ts::Node<'_>,
    attributes: &[ts::Node<'_>],
    role: Role,
    tail: Tail,
    owner: Owner,
) {
    let declares = match node.kind() {
        "function_item"
        | "function_signature_item"
        | "struct_item"
        | "enum_item"
        | "union_item"
        | "trait_item"
        | "impl_item"
        | "foreign_mod_item"
        | "const_item"
        | "static_item"
        | "type_item"
        | "associated_type"
        | "macro_definition"
        | "let_declaration" => true,
        "mod_item" => node.child_by_field_name("body").is_some(),
        _ => false,
    };
    if declares {
        return cx.nested(role, node, |cx| {
            declaration(cx, node, attributes, role, owner)
        });
    }
    if let Some((first, rest)) = attributes.split_first() {
        let Some(test) = cfg(cx, *first) else {
            if role == Role::Child {
                decorator(cx, *first, role);
            }
            return item(cx, node, rest, role, tail, owner);
        };
        let id =
            cx.b.open(Kind::If, role, first.start_byte(), node.end_byte());
        cx.op(id, Op::Preproc);
        macros::arguments(cx, test, Role::Cond, false);
        cx.open(Kind::Block, Role::Then, node);
        item(cx, node, rest, Role::Child, tail, owner);
        cx.close();
        return cx.close();
    }
    if tail == Tail::Return {
        cx.open(Kind::Return, role, node);
        visit(cx, node, Role::Value);
        return cx.close();
    }
    cx.nested(role, node, |cx| {
        dispatch(cx, node, role, tail == Tail::Value)
    });
}

/// The condition of `#[cfg(…)]`.
fn cfg<'t>(cx: &Cx<'_>, item: ts::Node<'t>) -> Option<ts::Node<'t>> {
    let attribute = child(item, "attribute")?;
    let name = *kids(attribute).first()?;
    let test = attribute.child_by_field_name("arguments")?;
    (cx.text(name) == "cfg" && cx.text(test).len() > 2).then_some(test)
}

/// Elements of `(…)`, `[…]` or `{…}`, each with its attributes.
fn elements(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let mut attributes = Vec::new();
    for child in kids(node) {
        if child.kind() == "attribute_item" {
            attributes.push(child);
        } else {
            // `P { #[cfg(x)] a: 1 }`: here the attribute is inside.
            if child.kind().ends_with("_initializer") {
                let own = kids(child).into_iter();
                attributes.extend(own.filter(|n| n.kind() == "attribute_item"));
            }
            item(cx, child, &attributes, role, Tail::Value, Owner::None);
            attributes.clear();
        }
    }
}

fn decorator(cx: &mut Cx<'_>, item: ts::Node<'_>, role: Role) {
    let Some(attribute) = child(item, "attribute") else {
        return must(cx, item, None, role);
    };
    let id = cx.open(Kind::Decorator, role, item);
    let name = kids(attribute).into_iter().next();
    let spelled = name.map(|n| cx.spelled(n)).unwrap_or_default();
    cx.name(id, &spelled);
    match name {
        Some(name) => path(cx, name, Role::Callee),
        None => must(cx, attribute, None, Role::Callee),
    }
    if let Some(arguments) = attribute.child_by_field_name("arguments") {
        macros::arguments(cx, arguments, Role::Arg, false);
    }
    field(cx, attribute, "value", Role::Arg);
    cx.close();
}

fn operator(text: &str) -> Op {
    match text {
        "==" => Op::Eq,
        "!=" => Op::Ne,
        "<" => Op::Lt,
        "<=" => Op::Le,
        ">" => Op::Gt,
        ">=" => Op::Ge,
        "&&" => Op::And,
        "||" => Op::Or,
        _ => match text.trim_end_matches('=') {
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
            _ => Op::None,
        },
    }
}

fn dispatch(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, valued: bool) {
    let tail = if valued { Tail::Value } else { Tail::Drop };
    let unary = |cx: &mut Cx<'_>, op: Op| {
        let id = cx.open(Kind::Unary, role, node);
        cx.op(id, op);
        let value = kids(node)
            .into_iter()
            .find(|n| n.kind() != "mutable_specifier");
        must(cx, node, value, Role::Value);
        cx.close();
    };
    // `'a: loop {}`, `'a: {}`: the label holds the statement.
    let labelled = matches!(
        node.kind(),
        "loop_expression" | "while_expression" | "for_expression" | "block"
    );
    if let Some(label) = labelled.then(|| child(node, "label")).flatten() {
        let id = cx.open(Kind::Label, role, node);
        let name = cx.text(label).trim_start_matches('\'');
        cx.name(id, name);
        if node.kind() == "block" {
            block(cx, node, Role::Body, tail);
        } else {
            looped(cx, node, Role::Body);
        }
        return cx.close();
    }
    match node.kind() {
        // Transparent wrappers.
        "expression_statement" => {
            for inner in kids(node) {
                cx.nested(role, inner, |cx| dispatch(cx, inner, role, valued));
            }
        }
        "parenthesized_expression" | "mut_pattern" | "match_pattern" | "const_block" => {
            let inner = kids(node)
                .into_iter()
                .find(|n| n.kind() != "mutable_specifier");
            must(cx, node, inner, role);
        }
        "empty_statement"
        | "shebang"
        | "visibility_modifier"
        | "mutable_specifier"
        | "lifetime"
        | "label"
        | "where_clause"
        | "type_parameters"
        | "function_modifiers" => {}
        "block" => block(cx, node, role, tail),

        // Declarations.
        "function_item"
        | "function_signature_item"
        | "struct_item"
        | "enum_item"
        | "union_item"
        | "trait_item"
        | "impl_item"
        | "foreign_mod_item"
        | "mod_item"
        | "const_item"
        | "static_item"
        | "type_item"
        | "associated_type"
        | "macro_definition"
        | "let_declaration" => declaration(cx, node, &[], role, Owner::None),
        "attribute_item" | "inner_attribute_item" => decorator(cx, node, role),
        "closure_expression" => closure(cx, node, role),
        "use_declaration" => {
            if let Some(tree) = node.child_by_field_name("argument") {
                imports(cx, node, tree, String::new(), role);
            }
        }
        "extern_crate_declaration" => {
            let id = cx.open(Kind::Import, role, node);
            let name = node.child_by_field_name("name").map_or("", |n| cx.text(n));
            cx.name(id, name);
            hidden(cx, id, node, Owner::None);
            if let Some(alias) = node.child_by_field_name("alias") {
                let i = cx.open(Kind::ImportName, Role::Child, alias);
                cx.name(i, "");
                visit(cx, alias, Role::Target);
                cx.close();
            }
            cx.close();
        }

        // Assignments.
        "assignment_expression" => {
            let id = cx.open(Kind::Assign, role, node);
            if role == Role::Value {
                cx.flag(id, flag::VALUED);
            }
            targets(cx, node, "left");
            need(cx, node, "right", Role::Value);
            cx.close();
        }
        "compound_assignment_expr" => {
            let id = cx.open(Kind::Assign, role, node);
            let op = node.child_by_field_name("operator");
            let op = op.map_or(Op::None, |o| operator(cx.text(o)));
            cx.op(id, op);
            need(cx, node, "left", Role::Target);
            need(cx, node, "right", Role::Value);
            cx.close();
        }
        "let_condition" => bound(cx, node, role),
        "let_chain" => {
            let terms = kids(node);
            let Some((first, rest)) = terms.split_first() else {
                return must(cx, node, None, role);
            };
            for (i, last) in rest.iter().rev().enumerate() {
                let role = if i == 0 { role } else { Role::Left };
                let id =
                    cx.b.open(Kind::Binary, role, first.start_byte(), last.end_byte());
                cx.op(id, Op::And);
            }
            visit(cx, *first, if rest.is_empty() { role } else { Role::Left });
            for term in rest {
                visit(cx, *term, Role::Right);
                cx.close();
            }
        }

        // Control.
        "if_expression" => {
            let id = cx.open(Kind::If, role, node);
            if valued {
                cx.flag(id, flag::VALUED);
            }
            need(cx, node, "condition", Role::Cond);
            branch(
                cx,
                node,
                node.child_by_field_name("consequence"),
                Role::Then,
                valued,
            );
            if let Some(other) = child_else(node) {
                branch(cx, node, Some(other), Role::Else, valued);
            }
            cx.close();
        }
        "match_expression" => {
            let id = cx.open(Kind::Switch, role, node);
            if valued {
                cx.flag(id, flag::VALUED);
            }
            field(cx, node, "value", Role::Subject);
            if let Some(body) = node.child_by_field_name("body") {
                for arm in kids(body) {
                    if arm.kind() == "match_arm" {
                        case(cx, arm, tail);
                    }
                }
            }
            cx.close();
        }
        "loop_expression" | "while_expression" | "for_expression" => looped(cx, node, role),
        "break_expression" | "continue_expression" => {
            let kind = if node.kind() == "break_expression" {
                Kind::Break
            } else {
                Kind::Continue
            };
            let id = cx.open(kind, role, node);
            for part in kids(node) {
                if part.kind() == "label" {
                    let label = cx.text(part).trim_start_matches('\'');
                    cx.name(id, label);
                } else {
                    visit(cx, part, Role::Value);
                }
            }
            cx.close();
        }
        "return_expression" | "yield_expression" => {
            let returns = node.kind() == "return_expression";
            cx.open(if returns { Kind::Return } else { Kind::Yield }, role, node);
            all(cx, kids(node), Role::Value);
            cx.close();
        }
        "unsafe_block" | "async_block" | "gen_block" => {
            let id = cx.open(Kind::With, role, node);
            cx.op(
                id,
                match node.kind() {
                    "unsafe_block" => Op::Unsafe,
                    "async_block" => Op::Async,
                    _ => Op::Generator,
                },
            );
            let ends = if node.kind() == "unsafe_block" {
                tail
            } else {
                Tail::Value
            };
            need_block(cx, node, Role::Body, ends);
            cx.close();
        }
        "try_block" => {
            cx.open(Kind::Try, role, node);
            need_block(cx, node, Role::Body, Tail::Value);
            cx.close();
        }

        // Names and access.
        "self" => {
            cx.open(Kind::This, role, node);
            cx.close();
        }
        "identifier"
        | "metavariable"
        | "crate"
        | "super"
        | "_"
        | "field_identifier"
        | "shorthand_field_identifier"
        | "scoped_identifier" => path(cx, node, role),
        "field_expression" => {
            let id = cx.open(Kind::Member, role, node);
            let name = node.child_by_field_name("field").map_or("", |n| cx.text(n));
            cx.name(id, name);
            field(cx, node, "value", Role::Object);
            cx.close();
        }
        "index_expression" => {
            cx.open(Kind::Index, role, node);
            let parts = kids(node);
            must(cx, node, parts.first().copied(), Role::Object);
            for index in parts.iter().skip(1) {
                if index.kind() == "range_expression" {
                    range(cx, *index, Role::Index, Kind::Slice);
                } else {
                    visit(cx, *index, Role::Index);
                }
            }
            cx.close();
        }
        "range_expression" | "range_pattern" => range(cx, node, role, Kind::Range),

        // Calls.
        "call_expression" => {
            cx.open(Kind::Call, role, node);
            match node.child_by_field_name("function") {
                Some(callee) if callee.kind() == "generic_function" => {
                    need(cx, callee, "function", Role::Callee);
                    if let Some(types) = callee.child_by_field_name("type_arguments") {
                        generics(cx, types, Role::Type);
                    }
                }
                callee => must(cx, node, callee, Role::Callee),
            }
            if let Some(arguments) = node.child_by_field_name("arguments") {
                elements(cx, arguments, Role::Arg);
            }
            cx.close();
        }
        // `parse::<u8>` not called: an instance, `f[T]`.
        "generic_function" => {
            cx.open(Kind::Index, role, node);
            need(cx, node, "function", Role::Object);
            if let Some(types) = node.child_by_field_name("type_arguments") {
                generics(cx, types, Role::Index);
            }
            cx.close();
        }
        "macro_invocation" => macros::invocation(cx, node, role),

        // Operators.
        "binary_expression" => {
            let id = cx.open(Kind::Binary, role, node);
            let op = node.child_by_field_name("operator");
            let op = op.map_or(Op::None, |o| operator(cx.text(o)));
            cx.op(id, op);
            need(cx, node, "left", Role::Left);
            need(cx, node, "right", Role::Right);
            cx.close();
        }
        "unary_expression" | "negative_literal" => {
            let text = cx.text(node);
            unary(
                cx,
                match text.as_bytes().first() {
                    Some(b'!') => Op::Not,
                    Some(b'*') => Op::Deref,
                    _ => Op::Neg,
                },
            );
        }
        "reference_expression" | "reference_pattern" | "ref_pattern" => {
            let mutable = child(node, "mutable_specifier").is_some() || has_token(node, "mut");
            unary(cx, if mutable { Op::RefMut } else { Op::Ref });
        }
        "await_expression" => unary(cx, Op::Await),
        "try_expression" => unary(cx, Op::Try),
        "type_cast_expression" => {
            cx.open(Kind::Cast, role, node);
            need(cx, node, "value", Role::Value);
            need(cx, node, "type", Role::Type);
            cx.close();
        }

        // Containers.
        "array_expression" => array(cx, node, role),
        "slice_pattern" => {
            cx.open(Kind::List, role, node);
            elements(cx, node, Role::Child);
            cx.close();
        }
        "tuple_expression" | "tuple_pattern" | "unit_expression" => {
            cx.open(Kind::Tuple, role, node);
            elements(cx, node, Role::Child);
            cx.close();
        }
        "struct_expression" => {
            cx.open(Kind::Composite, role, node);
            field(cx, node, "name", Role::Type);
            if let Some(body) = node.child_by_field_name("body") {
                elements(cx, body, Role::Child);
            }
            cx.close();
        }
        "field_initializer" | "field_pattern" => {
            let id = cx.open(Kind::Entry, role, node);
            let name = node
                .child_by_field_name("field")
                .or_else(|| node.child_by_field_name("name"));
            let text = name.map_or("", |n| cx.text(n));
            cx.name(id, text);
            let value = node
                .child_by_field_name("value")
                .or_else(|| node.child_by_field_name("pattern"));
            must(cx, node, value.or(name), Role::Value);
            cx.close();
        }
        "shorthand_field_initializer" => {
            let id = cx.open(Kind::Entry, role, node);
            let name = child(node, "identifier");
            let text = name.map_or("", |n| cx.text(n));
            cx.name(id, text);
            must(cx, node, name, Role::Value);
            cx.close();
        }
        "base_field_initializer" => {
            cx.open(Kind::Spread, role, node);
            must(cx, node, kids(node).first().copied(), Role::Value);
            cx.close();
        }

        // Literals.
        "integer_literal" => {
            cx.literal(role, node, Op::Int);
        }
        "float_literal" => {
            cx.literal(role, node, Op::Float);
        }
        "boolean_literal" => {
            cx.literal(role, node, Op::Bool);
        }
        "char_literal" => {
            cx.literal(role, node, Op::Char);
        }
        "string_literal" | "raw_string_literal" => {
            let bytes = cx.text(node).starts_with('b');
            cx.literal(role, node, if bytes { Op::Bytes } else { Op::Str });
        }

        // Patterns.
        "or_pattern" => {
            cx.open(Kind::Set, role, node);
            all(cx, alternatives(node), Role::Child);
            cx.close();
        }
        // `name @ pattern`: the value comes first.
        "captured_pattern" => {
            cx.open(Kind::Item, role, node);
            let parts = kids(node);
            must(cx, node, parts.get(1).copied(), Role::Value);
            must(cx, node, parts.first().copied(), Role::Target);
            cx.close();
        }
        "remaining_field_pattern" => {
            cx.open(Kind::Spread, role, node);
            cx.leaf(Kind::Name, Role::Value, node, "_");
            cx.close();
        }
        "tuple_struct_pattern" | "struct_pattern" => {
            cx.open(Kind::Composite, role, node);
            for (i, part) in kids(node).into_iter().enumerate() {
                if i == 0 {
                    ty(cx, part, Role::Type);
                } else {
                    visit(cx, part, Role::Child);
                }
            }
            cx.close();
        }
        "generic_pattern" => ty(cx, node, role),

        // Types.
        "type_identifier"
        | "primitive_type"
        | "abstract_type"
        | "array_type"
        | "bounded_type"
        | "dynamic_type"
        | "function_type"
        | "generic_type"
        | "generic_type_with_turbofish"
        | "never_type"
        | "pointer_type"
        | "reference_type"
        | "removed_trait_bound"
        | "scoped_type_identifier"
        | "tuple_type"
        | "unit_type"
        | "bracketed_type"
        | "qualified_type"
        | "use_bounds"
        | "higher_ranked_trait_bound" => ty(cx, node, role),

        // Loose pieces of a broken file.
        "parameters"
        | "closure_parameters"
        | "arguments"
        | "declaration_list"
        | "match_block"
        | "match_arm"
        | "else_clause"
        | "field_initializer_list"
        | "field_declaration_list"
        | "field_declaration"
        | "ordered_field_declaration_list"
        | "enum_variant_list"
        | "enum_variant"
        | "parameter"
        | "self_parameter"
        | "type_arguments"
        | "trait_bounds"
            if !node.is_error() =>
        {
            all(cx, kids(node), role)
        }

        _ => cx.opaque(role, node, |cx| all(cx, kids(node), Role::Child)),
    }
}

/// `a | b | c`, left to right.
fn alternatives<'t>(node: ts::Node<'t>) -> Vec<ts::Node<'t>> {
    let (mut out, mut stack) = (Vec::new(), vec![node]);
    while let Some(next) = stack.pop() {
        if next.kind() == "or_pattern" {
            stack.extend(kids(next).into_iter().rev());
        } else {
            out.push(next);
        }
    }
    out
}

/// `let (a, b) = …`: one target each. `let (a,) = …` keeps its tuple: one bare
/// target would not say that it unpacks.
fn targets(cx: &mut Cx<'_>, node: ts::Node<'_>, name: &str) {
    let pattern = node.child_by_field_name(name);
    match pattern.filter(|p| matches!(p.kind(), "tuple_pattern" | "tuple_expression")) {
        Some(tuple) if kids(tuple).len() > 1 => all(cx, kids(tuple), Role::Target),
        _ => must(cx, node, pattern, Role::Target),
    }
}

/// `let p = e` as a condition.
fn bound(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Let, role, node);
    cx.flag(id, flag::VALUED);
    targets(cx, node, "pattern");
    field(cx, node, "type", Role::Type);
    need(cx, node, "value", Role::Value);
    cx.close();
}

/// A branch of an `if`. As a value, `{ e }` is the plain `e` of `c ? e : f`.
fn branch(
    cx: &mut Cx<'_>,
    parent: ts::Node<'_>,
    node: Option<ts::Node<'_>>,
    role: Role,
    valued: bool,
) {
    let Some(node) = node else {
        return must(cx, parent, None, role);
    };
    if node.kind() != "block" {
        return visit_as(cx, node, role, valued);
    }
    match tail_of(cx, node) {
        Some(only) if valued && kids(node).len() == 1 => visit(cx, only, role),
        _ => block(
            cx,
            node,
            role,
            if valued { Tail::Value } else { Tail::Drop },
        ),
    }
}

fn visit_as(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, valued: bool) {
    cx.nested(role, node, |cx| dispatch(cx, node, role, valued));
}

/// `node` as the body of an arm: always a block.
fn arm_body(cx: &mut Cx<'_>, node: ts::Node<'_>, tail: Tail) {
    if node.kind() == "block" && child(node, "label").is_none() {
        return block(cx, node, Role::Body, tail);
    }
    let id = cx.open(Kind::Block, Role::Body, node);
    if tail == Tail::Value {
        cx.flag(id, flag::VALUED);
    }
    visit_as(cx, node, Role::Child, tail == Tail::Value);
    cx.close();
}

fn case(cx: &mut Cx<'_>, arm: ts::Node<'_>, tail: Tail) {
    let id = cx.open(Kind::Case, Role::Case, arm);
    if let Some(pattern) = arm.child_by_field_name("pattern") {
        patterns(cx, id, pattern);
    }
    // `#[cfg(unix)] p => …`: the arm exists only if the test holds.
    for attribute in kids(arm) {
        if let Some(test) = cfg(cx, attribute).filter(|_| attribute.kind() == "attribute_item") {
            macros::arguments(cx, test, Role::Guard, false);
        }
    }
    match arm.child_by_field_name("value") {
        Some(value) => arm_body(cx, value, tail),
        None => must(cx, arm, None, Role::Body),
    }
    cx.close();
}

/// `a | b if guard` of the case `id`.
fn patterns(cx: &mut Cx<'_>, id: NodeId, node: ts::Node<'_>) {
    let guard = node.child_by_field_name("condition");
    for part in kids(node)
        .into_iter()
        .filter(|n| Some(n.id()) != guard.map(|g| g.id()))
    {
        // `_` and a plain binding take everything.
        let text = cx.text(part);
        let takes_all = part.kind() == "_"
            || (part.kind() == "identifier"
                && text.starts_with(|c: char| c.is_lowercase() || c == '_'));
        if takes_all && guard.is_none() {
            cx.flag(id, flag::DEFAULT);
        }
        all(cx, alternatives(part), Role::Pattern);
    }
    if let Some(guard) = guard {
        visit(cx, guard, Role::Guard);
    }
}

fn looped(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Loop, role, node);
    match node.kind() {
        "while_expression" => {
            cx.op(id, Op::While);
            need(cx, node, "condition", Role::Cond);
        }
        "for_expression" => {
            cx.op(id, Op::ForEach);
            targets(cx, node, "pattern");
            need(cx, node, "value", Role::Iter);
        }
        _ => cx.op(id, Op::Infinite),
    }
    match node.child_by_field_name("body") {
        Some(body) => block(cx, body, Role::Body, Tail::Drop),
        None => must(cx, node, None, Role::Body),
    }
    cx.close();
}

/// `a..b`, or `x[a..b]` where it is a slice.
fn range(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, kind: Kind) {
    let id = cx.open(kind, role, node);
    let mut side = Role::Lo;
    let mut cursor = node.walk();
    for part in node.children(&mut cursor) {
        match part.kind() {
            ".." => side = Role::Hi,
            "..=" | "..." => {
                side = Role::Hi;
                cx.flag(id, flag::INCLUSIVE);
            }
            _ if part.is_named() && !part.kind().ends_with("comment") => visit(cx, part, side),
            _ => {}
        }
    }
    cx.close();
}

/// `[a, b]`; `[x; n]` is `[x] * n`, as Python writes it.
fn array(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let length = node.child_by_field_name("length");
    let Some(length) = length else {
        cx.open(Kind::List, role, node);
        elements(cx, node, Role::Child);
        return cx.close();
    };
    let id = cx.open(Kind::Binary, role, node);
    cx.op(id, Op::Mul);
    cx.open(Kind::List, Role::Left, node);
    let values = kids(node).into_iter().filter(|n| n.id() != length.id());
    all(cx, values.collect(), Role::Child);
    cx.close();
    visit(cx, length, Role::Right);
    cx.close();
}

/// `a`, `a::b`, `Vec::<u8>::new`, `<T as Trait>::f`.
fn path(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    if !matches!(node.kind(), "scoped_identifier" | "scoped_type_identifier") {
        let text = cx.text(node);
        cx.leaf(Kind::Name, role, node, text);
        return;
    }
    cx.nested(role, node, |cx| {
        let id = cx.open(Kind::Member, role, node);
        let name = node.child_by_field_name("name").map_or("", |n| cx.text(n));
        cx.name(id, name);
        if let Some(object) = node.child_by_field_name("path") {
            match object.kind() {
                "generic_type" | "generic_type_with_turbofish" => {
                    if let Some(name) = object.child_by_field_name("type") {
                        path(cx, name, Role::Object);
                    }
                    if let Some(types) = object.child_by_field_name("type_arguments") {
                        generics(cx, types, Role::Type);
                    }
                }
                "bracketed_type" => {
                    for (i, part) in bracketed(object).into_iter().enumerate() {
                        ty(cx, part, if i == 0 { Role::Object } else { Role::Type });
                    }
                }
                _ => path(cx, object, Role::Object),
            }
        }
        cx.close();
    });
}

/// `<T>` and `<T as Trait>`: the types inside.
fn bracketed<'t>(node: ts::Node<'t>) -> Vec<ts::Node<'t>> {
    match kids(node).as_slice() {
        [only] if only.kind() == "qualified_type" => kids(*only),
        other => other.to_vec(),
    }
}

/// One `Type`, spelled without spaces, its generic arguments below.
fn ty(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    if node.is_error() || node.is_missing() {
        return cx.opaque(role, node, |_| {});
    }
    cx.nested(role, node, |cx| {
        let id = cx.open(Kind::Type, role, node);
        let text = cx.spelled(node);
        cx.name(id, &text);
        type_parts(cx, node);
        cx.close();
    });
}

fn type_parts(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    match node.kind() {
        "generic_type" | "generic_type_with_turbofish" | "generic_pattern" => {
            if let Some(arguments) = node.child_by_field_name("type_arguments") {
                generics(cx, arguments, Role::Child);
            }
        }
        // `&mut Vec<u8>` has the arguments of `Vec<u8>`.
        "reference_type"
        | "pointer_type"
        | "dynamic_type"
        | "abstract_type"
        | "higher_ranked_trait_bound"
        | "removed_trait_bound" => {
            for part in kids(node) {
                if !matches!(part.kind(), "type_parameters") {
                    cx.nested(Role::Child, part, |cx| type_parts(cx, part));
                }
            }
        }
        "tuple_type" | "bounded_type" | "qualified_type" | "bracketed_type" => {
            for part in kids(node) {
                type_argument(cx, part, Role::Child);
            }
        }
        "array_type" => {
            if let Some(element) = node.child_by_field_name("element") {
                ty(cx, element, Role::Child);
            }
            field(cx, node, "length", Role::Child);
        }
        "function_type" => {
            if let Some(list) = node.child_by_field_name("parameters") {
                for part in kids(list) {
                    let part = part.child_by_field_name("type").unwrap_or(part);
                    type_argument(cx, part, Role::Child);
                }
            }
            if let Some(result) = node.child_by_field_name("return_type") {
                ty(cx, result, Role::Child);
            }
        }
        "scoped_type_identifier" | "scoped_identifier" => {
            if let Some(object) = node.child_by_field_name("path") {
                cx.nested(Role::Child, object, |cx| type_parts(cx, object));
            }
        }
        "macro_invocation" => visit(cx, node, Role::Child),
        _ => {}
    }
}

/// `<T: A, const N: usize> … where T: B`: one per type or constant, with every
/// bound written about it. Lifetimes are not types.
fn type_params(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let Some(list) = node.child_by_field_name("type_parameters") else {
        return;
    };
    let predicates = child(node, "where_clause").map_or_else(Vec::new, kids);
    for one in kids(list) {
        let constant = one.kind() == "const_parameter";
        let Some(name) = one
            .child_by_field_name("name")
            .filter(|_| constant || one.kind() == "type_parameter")
        else {
            continue;
        };
        let text = cx.text(name);
        let id = cx.open(Kind::Type, Role::TypeParam, one);
        cx.name(id, text);
        if constant {
            field(cx, one, "type", Role::Child);
        }
        let about = predicates.iter().filter(|w| {
            w.child_by_field_name("left")
                .is_some_and(|l| cx.text(l) == text)
        });
        for bounds in std::iter::once(&one)
            .chain(about)
            .filter_map(|w| w.child_by_field_name("bounds"))
            .collect::<Vec<_>>()
        {
            generics(cx, bounds, Role::Child);
        }
        cx.close();
    }
}

fn generics(cx: &mut Cx<'_>, arguments: ts::Node<'_>, role: Role) {
    for part in kids(arguments) {
        type_argument(cx, part, role);
    }
}

fn type_argument(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    match node.kind() {
        "lifetime" | "attribute_item" | "variadic_parameter" => {}
        // `Item = u8`, `Item: Debug`.
        "type_binding" => {
            if let Some(value) = node.child_by_field_name("type") {
                ty(cx, value, role);
            }
        }
        "trait_bounds" => generics(cx, node, role),
        "block" | "integer_literal" | "boolean_literal" | "char_literal" | "string_literal"
        | "negative_literal" => visit(cx, node, role),
        _ => ty(cx, node, role),
    }
}

fn hidden(cx: &mut Cx<'_>, id: NodeId, node: ts::Node<'_>, owner: Owner) {
    if owner != Owner::Trait && child(node, "visibility_modifier").is_none() {
        cx.flag(id, flag::PRIVATE);
    }
}

fn declaration(
    cx: &mut Cx<'_>,
    node: ts::Node<'_>,
    attributes: &[ts::Node<'_>],
    role: Role,
    owner: Owner,
) {
    let start = attributes.first().unwrap_or(&node).start_byte();
    let kind = match node.kind() {
        "function_item" | "function_signature_item" | "macro_definition" => Kind::Function,
        "let_declaration" | "const_item" | "static_item" | "type_item" | "associated_type" => {
            Kind::Let
        }
        "mod_item" if node.child_by_field_name("body").is_none() => {
            return module_file(cx, node, role);
        }
        _ => Kind::Class,
    };
    if node.kind() == "let_declaration" && node.child_by_field_name("alternative").is_some() {
        return let_else(cx, node, attributes, role);
    }
    let id = cx.b.open(kind, role, start, node.end_byte());
    if node.kind() != "let_declaration" && node.kind() != "impl_item" {
        hidden(cx, id, node, owner);
    }
    let name = node.child_by_field_name("name");
    if kind != Kind::Let {
        let text = name.map_or("", |n| cx.text(n));
        cx.name(id, text);
    }
    for attribute in attributes {
        decorator(cx, *attribute, Role::Decorator);
    }
    if kind != Kind::Let {
        type_params(cx, node);
    }
    match node.kind() {
        "function_item" | "function_signature_item" => function(cx, id, node, owner),
        "macro_definition" => macros::definition(cx, node),
        "let_declaration" => {
            targets(cx, node, "pattern");
            field(cx, node, "type", Role::Type);
            field(cx, node, "value", Role::Value);
        }
        "const_item" | "static_item" => {
            let constant = node.kind() == "const_item";
            cx.flag(id, if constant { flag::VALUED } else { flag::STATIC });
            need(cx, node, "name", Role::Target);
            field(cx, node, "type", Role::Type);
            field(cx, node, "value", Role::Value);
        }
        "type_item" | "associated_type" => {
            match name {
                Some(name) => path(cx, name, Role::Target),
                None => must(cx, node, None, Role::Target),
            }
            if let Some(bounds) = node.child_by_field_name("bounds") {
                generics(cx, bounds, Role::Type);
            }
            field(cx, node, "type", Role::Value);
        }
        _ => class(cx, id, node),
    }
    cx.close();
}

/// `let P = e else { … }` is `unless let P = e { … }`.
fn let_else(cx: &mut Cx<'_>, node: ts::Node<'_>, attributes: &[ts::Node<'_>], role: Role) {
    if role == Role::Child {
        for attribute in attributes {
            decorator(cx, *attribute, role);
        }
    }
    cx.open(Kind::If, role, node);
    let not = cx.open(Kind::Unary, Role::Cond, node);
    cx.op(not, Op::Not);
    bound(cx, node, Role::Value);
    cx.close();
    match node.child_by_field_name("alternative") {
        Some(other) => block(cx, other, Role::Then, Tail::Drop),
        None => must(cx, node, None, Role::Then),
    }
    cx.close();
}

/// `mod foo;` brings in the file `foo.rs`, as `use self::foo` would.
fn module_file(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Import, role, node);
    cx.name(id, "self");
    hidden(cx, id, node, Owner::None);
    if let Some(name) = node.child_by_field_name("name") {
        let text = cx.text(name);
        cx.leaf(Kind::ImportName, Role::Child, name, text);
    }
    cx.close();
}

fn class(cx: &mut Cx<'_>, id: NodeId, node: ts::Node<'_>) {
    cx.op(
        id,
        match node.kind() {
            "enum_item" => Op::Enum,
            "union_item" => Op::Union,
            "trait_item" => Op::Trait,
            "impl_item" => Op::Impl,
            "mod_item" | "foreign_mod_item" => Op::Namespace,
            _ => Op::Struct,
        },
    );
    if let Some(abi) = child(node, "extern_modifier") {
        let text = cx.spelled(abi);
        cx.name(id, &text);
    }
    let mut owner = Owner::None;
    match node.kind() {
        "impl_item" => {
            owner = Owner::Type;
            if let Some(target) = node.child_by_field_name("type") {
                let name = target.child_by_field_name("type");
                let name = name.filter(|_| target.kind() == "generic_type");
                let text = cx.spelled(name.unwrap_or(target));
                cx.name(id, &text);
                ty(cx, target, Role::Type);
            }
            if let Some(base) = node.child_by_field_name("trait") {
                owner = Owner::Trait;
                ty(cx, base, Role::Base);
            }
        }
        "trait_item" => {
            owner = Owner::Trait;
            if let Some(bounds) = node.child_by_field_name("bounds") {
                generics(cx, bounds, Role::Base);
            }
        }
        _ => {}
    }
    if let Some(body) = node.child_by_field_name("body") {
        cx.open(Kind::Block, Role::Body, body);
        if body.kind() == "declaration_list" {
            statements(cx, body, Tail::Drop, owner);
        } else {
            members(cx, body);
        }
        cx.close();
    }
}

/// Fields and variants. A variant that holds data is a class of its own.
fn members(cx: &mut Cx<'_>, list: ts::Node<'_>) {
    let (mut attributes, mut position, mut public) = (Vec::new(), 0, false);
    for node in kids(list) {
        let start = attributes.first().unwrap_or(&node).start_byte();
        match node.kind() {
            "attribute_item" => {
                attributes.push(node);
                continue;
            }
            "visibility_modifier" => {
                public = true;
                continue;
            }
            "enum_variant" if node.child_by_field_name("body").is_some() => {
                let id = cx.b.open(Kind::Class, Role::Child, start, node.end_byte());
                cx.op(id, Op::Struct);
                let name = node.child_by_field_name("name").map_or("", |n| cx.text(n));
                cx.name(id, name);
                for attribute in &attributes {
                    decorator(cx, *attribute, Role::Decorator);
                }
                if let Some(body) = node.child_by_field_name("body") {
                    cx.open(Kind::Block, Role::Body, body);
                    members(cx, body);
                    cx.close();
                }
                cx.close();
            }
            "enum_variant" | "field_declaration" => {
                let id = cx.b.open(Kind::Let, Role::Child, start, node.end_byte());
                if node.kind() == "field_declaration" {
                    hidden(cx, id, node, Owner::Type);
                }
                for attribute in &attributes {
                    decorator(cx, *attribute, Role::Decorator);
                }
                need(cx, node, "name", Role::Target);
                field(cx, node, "type", Role::Type);
                field(cx, node, "value", Role::Value);
                cx.close();
            }
            "ERROR" => visit(cx, node, Role::Child),
            // A tuple field is named by its place: `p.0`.
            _ => {
                let id = cx.b.open(Kind::Let, Role::Child, start, node.end_byte());
                if !public && list.parent().is_none_or(|p| p.kind() != "enum_variant") {
                    cx.flag(id, flag::PRIVATE);
                }
                for attribute in &attributes {
                    decorator(cx, *attribute, Role::Decorator);
                }
                cx.leaf(Kind::Name, Role::Target, node, &position.to_string());
                ty(cx, node, Role::Type);
                cx.close();
                position += 1;
            }
        }
        attributes.clear();
        public = false;
    }
}

fn function(cx: &mut Cx<'_>, id: NodeId, node: ts::Node<'_>, owner: Owner) {
    if let Some(modifiers) = child(node, "function_modifiers") {
        if has_token(modifiers, "async") {
            cx.flag(id, flag::ASYNC);
        }
        if has_token(modifiers, "unsafe") {
            cx.op(id, Op::Unsafe);
        }
        // `extern "C"` is written like a decorator would be.
        if let Some(abi) = child(modifiers, "extern_modifier") {
            let d = cx.open(Kind::Decorator, Role::Decorator, abi);
            cx.name(d, "extern");
            cx.leaf(Kind::Name, Role::Callee, abi, "extern");
            all(cx, kids(abi), Role::Arg);
            cx.close();
        }
    }
    let mut method = false;
    if let Some(list) = node.child_by_field_name("parameters") {
        method = parameters(cx, list);
    }
    if method {
        cx.flag(id, flag::METHOD);
    } else if owner != Owner::None {
        cx.flag(id, flag::STATIC);
        if node.child_by_field_name("name").map(|n| cx.text(n)) == Some("new") {
            cx.flag(id, flag::CONSTRUCTOR);
        }
    }
    let result = node.child_by_field_name("return_type");
    if let Some(result) = result {
        ty(cx, result, Role::Type);
    }
    match node.child_by_field_name("body") {
        Some(body) => {
            let returns = result.is_some_and(|r| !matches!(r.kind(), "unit_type" | "never_type"));
            block(
                cx,
                body,
                Role::Body,
                if returns { Tail::Return } else { Tail::Drop },
            );
        }
        None => cx.flag(id, flag::DECLARATION),
    }
}

/// Is there a receiver?
fn parameters(cx: &mut Cx<'_>, list: ts::Node<'_>) -> bool {
    let (mut method, mut attributes) = (false, Vec::new());
    for node in kids(list) {
        if node.kind() == "attribute_item" {
            attributes.push(node);
            continue;
        }
        let start = attributes.first().unwrap_or(&node).start_byte();
        let id = cx.b.open(Kind::Param, Role::Param, start, node.end_byte());
        for attribute in attributes.drain(..) {
            decorator(cx, attribute, Role::Decorator);
        }
        let pattern = match node.kind() {
            "parameter" => node.child_by_field_name("pattern"),
            "variadic_parameter" => {
                cx.flag(id, flag::VARIADIC);
                node.child_by_field_name("pattern")
            }
            "self_parameter" => {
                if has_token(node, "&") {
                    let mutable = child(node, "mutable_specifier").is_some();
                    cx.op(id, if mutable { Op::RefMut } else { Op::Ref });
                }
                child(node, "self")
            }
            _ if list.kind() == "closure_parameters" => Some(node),
            // `fn f(u8);` of the 2015 edition: a type and no name.
            _ => {
                ty(cx, node, Role::Type);
                None
            }
        };
        match pattern.map(|p| (p, peel(p))) {
            Some((_, name))
                if matches!(name.kind(), "identifier" | "self" | "_" | "metavariable") =>
            {
                method |= name.kind() == "self";
                let text = cx.text(name);
                cx.name(id, text);
            }
            Some((pattern, _)) => visit(cx, pattern, Role::Pattern),
            None => {}
        }
        if let Some(written) = node.child_by_field_name("type") {
            if node.kind() == "parameter" {
                ty(cx, written, Role::Type);
            }
        }
        cx.close();
    }
    method
}

/// `mut x` names `x`.
fn peel(node: ts::Node<'_>) -> ts::Node<'_> {
    match kids(node).as_slice() {
        [_, name] if node.kind() == "mut_pattern" => *name,
        _ => node,
    }
}

fn closure(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Function, role, node);
    cx.flag(id, flag::LAMBDA);
    if has_token(node, "async") {
        cx.flag(id, flag::ASYNC);
    }
    if let Some(list) = node.child_by_field_name("parameters") {
        parameters(cx, list);
    }
    if let Some(result) = node.child_by_field_name("return_type") {
        ty(cx, result, Role::Type);
    }
    match node.child_by_field_name("body") {
        Some(body) if body.kind() == "block" && child(body, "label").is_none() => {
            block(cx, body, Role::Body, Tail::Return)
        }
        Some(body) => {
            cx.open(Kind::Block, Role::Body, body);
            let returns = yields(cx, body, 0);
            if returns {
                cx.open(Kind::Return, Role::Child, body);
            }
            visit(cx, body, if returns { Role::Value } else { Role::Child });
            if returns {
                cx.close();
            }
            cx.close();
        }
        None => {}
    }
    cx.close();
}

/// One `Import` per module of a `use` tree.
fn imports(cx: &mut Cx<'_>, whole: ts::Node<'_>, node: ts::Node<'_>, prefix: String, role: Role) {
    let join = |cx: &Cx<'_>, node: Option<ts::Node<'_>>| {
        let own = node.map(|n| cx.spelled(n).trim_start_matches(':').replace("::", "."));
        match own {
            Some(own) if prefix.is_empty() => own,
            Some(own) => format!("{prefix}.{own}"),
            None => prefix.clone(),
        }
    };
    let field = |name| node.child_by_field_name(name);
    match node.kind() {
        "scoped_use_list" => {
            let prefix = join(cx, field("path"));
            if let Some(list) = field("list") {
                cx.nested(role, list, |cx| imports(cx, whole, list, prefix, role));
            }
        }
        "use_list" => {
            // Names of this very module go together, deeper paths apart.
            let (near, far): (Vec<_>, Vec<_>) = kids(node).into_iter().partition(|n| {
                let path = n.child_by_field_name("path").unwrap_or(*n);
                !prefix.is_empty()
                    && match n.kind() {
                        "use_wildcard" => kids(*n).is_empty(),
                        "use_as_clause" => !matches!(path.kind(), "scoped_identifier" | "self"),
                        kind => matches!(kind, "identifier" | "metavariable" | "crate" | "super"),
                    }
            });
            if !near.is_empty() {
                let id = cx.open(Kind::Import, role, whole);
                cx.name(id, &prefix);
                hidden(cx, id, whole, Owner::None);
                for name in near {
                    let path = name.child_by_field_name("path").unwrap_or(name);
                    let text = cx.spelled(path);
                    imported(cx, name, &text);
                }
                cx.close();
            }
            for tree in far {
                cx.nested(role, tree, |cx| {
                    imports(cx, whole, tree, prefix.clone(), role)
                });
            }
        }
        "use_wildcard" => {
            let module = join(cx, kids(node).first().copied());
            import(cx, whole, node, &module, "*", role);
        }
        _ => {
            let target = field("path").filter(|_| node.kind() == "use_as_clause");
            let target = target.unwrap_or(node);
            // `a::b::{self}` is `a::b`.
            let full = if target.kind() == "self" && !prefix.is_empty() {
                prefix.clone()
            } else {
                join(cx, Some(target))
            };
            let (module, name) = full.rsplit_once('.').unwrap_or((&full, ""));
            import(cx, whole, node, module, name, role);
        }
    }
}

fn import(
    cx: &mut Cx<'_>,
    whole: ts::Node<'_>,
    node: ts::Node<'_>,
    module: &str,
    name: &str,
    role: Role,
) {
    let id = cx.open(Kind::Import, role, whole);
    cx.name(id, module);
    hidden(cx, id, whole, Owner::None);
    if !name.is_empty() || node.child_by_field_name("alias").is_some() {
        imported(cx, node, name);
    }
    cx.close();
}

fn imported(cx: &mut Cx<'_>, node: ts::Node<'_>, name: &str) {
    let id = cx.open(Kind::ImportName, Role::Child, node);
    cx.name(id, name);
    field(cx, node, "alias", Role::Target);
    cx.close();
}
