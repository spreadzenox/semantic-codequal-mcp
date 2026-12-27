//! Types and declarators.
use crate::{declare, walk};
use sci_uast::{fields, named, ts, Cx, Kind, Role};

/// Longest declarator followed: `****…x` in generated code.
const LONGEST: usize = 100;

/// Adds a word; a space stays only where two words would become one.
pub fn glue(out: &mut String, text: &str) {
    let wordy = |c: char| c == '_' || c.is_alphanumeric();
    for word in text.split_whitespace() {
        if out.ends_with(wordy) && word.starts_with(wordy) {
            out.push(' ');
        }
        out.push_str(word);
    }
}

/// The leaves of `node`, without comments, blanked macros and useless spaces.
pub fn spelled(cx: &Cx<'_>, node: ts::Node<'_>) -> String {
    let mut out = String::new();
    let mut cursor = node.walk();
    loop {
        let node = cursor.node();
        let skip = node.kind() == "comment";
        if !skip && cursor.goto_first_child() {
            continue;
        }
        if !skip {
            glue(&mut out, cx.text(node));
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return out;
            }
        }
    }
}

/// A type without its body, its tag word and its declarator.
pub fn base(cx: &Cx<'_>, node: ts::Node<'_>) -> String {
    match node.kind() {
        "struct_specifier" | "union_specifier" | "enum_specifier" | "class_specifier" => {
            match node.child_by_field_name("name") {
                Some(name) => spelled(cx, name),
                None => node.kind().trim_end_matches("_specifier").to_owned(),
            }
        }
        "dependent_type" => named(node).first().map_or(String::new(), |n| base(cx, *n)),
        "type_descriptor" => whole(cx, node, 0),
        "type_identifier" => untagged(cx.text(node)),
        _ => spelled(cx, node),
    }
}

/// `struct point *` → `point*`
pub fn untagged(text: &str) -> String {
    let text = text.trim_start();
    let bare = ["struct", "union", "enum", "class", "typename"]
        .iter()
        .find_map(|t| text.strip_prefix(t));
    let bare = bare.filter(|b| b.starts_with(char::is_whitespace));
    let mut out = String::new();
    glue(&mut out, bare.unwrap_or(text));
    out
}

/// A declared name and what surrounds it.
#[derive(Default)]
pub struct Declared<'t> {
    pub name: Option<ts::Node<'t>>,
    /// The function declarator directly around the name.
    pub function: Option<ts::Node<'t>>,
    /// `*`, `[3]`, `(*)(int)`: what the declarator adds to the type.
    pub suffix: String,
    pub sizes: Vec<ts::Node<'t>>,
    pub variadic: bool,
    pub binding: Option<ts::Node<'t>>,
}

fn next(node: ts::Node<'_>) -> Option<ts::Node<'_>> {
    if let Some(inner) = node.child_by_field_name("declarator") {
        return Some(inner);
    }
    match node.kind() {
        "qualified_identifier" => node
            .child_by_field_name("name")
            .filter(|n| n.kind() == "pointer_type_declarator" || next(*n).is_some()),
        "reference_declarator"
        | "parenthesized_declarator"
        | "attributed_declarator"
        | "abstract_reference_declarator"
        | "abstract_parenthesized_declarator"
        | "variadic_declarator" => named(node).into_iter().find(|n| {
            n.kind().ends_with("declarator")
                || n.kind().ends_with("identifier")
                || matches!(
                    n.kind(),
                    "operator_name" | "destructor_name" | "primitive_type" | "template_function"
                )
        }),
        _ => None,
    }
}

pub fn declared<'t>(cx: &Cx<'_>, node: Option<ts::Node<'t>>, depth: usize) -> Declared<'t> {
    let mut out = Declared::default();
    let mut chain = Vec::new();
    let mut now = node;
    while let Some(node) = now {
        if node.kind() == "operator_cast" {
            // `A::operator T()`
            let outer = chain
                .iter()
                .rev()
                .take_while(|n: &&ts::Node<'t>| n.kind() == "qualified_identifier");
            out.name = outer.last().copied().or(Some(node));
            let mut inner = node.child_by_field_name("declarator");
            while let Some(part) = inner.filter(|p| p.kind() != "abstract_function_declarator") {
                inner = next(part);
            }
            out.function = inner;
            return out;
        }
        if chain.len() < LONGEST {
            chain.push(node);
        }
        now = next(node);
        if now.is_none() && !node.kind().starts_with("abstract_") {
            match node.kind() {
                "structured_binding_declarator" => out.binding = Some(node),
                "variadic_declarator" | "function_declarator" | "pointer_declarator" => {}
                _ => out.name = Some(node),
            }
        }
    }
    let mut direct = true;
    for node in chain.into_iter().rev() {
        let suffix = &mut out.suffix;
        match node.kind() {
            "function_declarator" | "abstract_function_declarator"
                if direct && out.name.is_some() =>
            {
                out.function = Some(node);
                direct = false;
            }
            "function_declarator" | "abstract_function_declarator" => {
                direct = false;
                suffix.push_str(&parameters(cx, node, depth));
            }
            kind if kind.ends_with("pointer_declarator") || kind == "pointer_type_declarator" => {
                direct = false;
                let mut mark = "*".to_owned();
                for part in named(node)
                    .into_iter()
                    .filter(|n| n.kind() == "type_qualifier")
                {
                    glue(&mut mark, cx.text(part));
                }
                suffix.insert_str(0, &mark);
            }
            "qualified_identifier" if Some(node) != out.name => {
                let scope = node
                    .child_by_field_name("scope")
                    .map_or(String::new(), |s| spelled(cx, s));
                suffix.insert_str(0, &format!("{scope}::"));
            }
            "reference_declarator" | "abstract_reference_declarator" => {
                direct = false;
                let double = node.child(0).is_some_and(|c| c.kind() == "&&");
                suffix.insert_str(0, if double { "&&" } else { "&" });
            }
            "array_declarator" | "abstract_array_declarator" => {
                direct = false;
                let size = node.child_by_field_name("size");
                let text = size.map_or(String::new(), |s| spelled(cx, s));
                suffix.push_str(&format!("[{text}]"));
                out.sizes.extend(size.filter(|s| s.is_named()));
            }
            "parenthesized_declarator" | "abstract_parenthesized_declarator"
                if !suffix.is_empty() =>
            {
                *suffix = format!("({suffix})");
            }
            "variadic_declarator" => out.variadic = true,
            _ => {}
        }
    }
    out
}

fn parameters(cx: &Cx<'_>, node: ts::Node<'_>, depth: usize) -> String {
    let list = node
        .child_by_field_name("parameters")
        .map_or(Vec::new(), named);
    let types: Vec<_> = list.iter().map(|p| whole(cx, *p, depth + 1)).collect();
    format!("({})", types.join(","))
}

/// `const` and the like, which are part of a type.
fn qualifies(text: &str) -> bool {
    matches!(
        text,
        "const" | "volatile" | "_Atomic" | "restrict" | "__restrict__"
    )
}

/// The type a declaration, a parameter or a type descriptor writes.
pub fn whole(cx: &Cx<'_>, node: ts::Node<'_>, depth: usize) -> String {
    if depth > 8 {
        return String::new();
    }
    let suffix = declared(cx, node.child_by_field_name("declarator"), depth).suffix;
    let mut out = head(cx, node);
    out.push_str(&suffix);
    if out.is_empty() {
        out = spelled(cx, node);
    }
    out
}

/// The specifiers of a declaration that belong to the type.
pub fn head(cx: &Cx<'_>, node: ts::Node<'_>) -> String {
    let kind = node.child_by_field_name("type");
    let mut out = String::new();
    for part in named(node) {
        if Some(part) == kind {
            glue(&mut out, &base(cx, part));
        } else if part.kind() == "type_qualifier" && qualifies(cx.text(part)) {
            glue(&mut out, cx.text(part));
        } else if part.kind().ends_with("declarator") {
            break;
        }
    }
    out
}

/// One `Type`: its text, then the types, sizes and bodies written inside.
pub fn written(
    cx: &mut Cx<'_>,
    role: Role,
    at: ts::Node<'_>,
    text: &str,
    kind: Option<ts::Node<'_>>,
    sizes: &[ts::Node<'_>],
) {
    let id = cx.open(Kind::Type, role, at);
    cx.name(id, text);
    if let Some(kind) = kind {
        parts(cx, kind);
    }
    for size in sizes {
        walk::visit(cx, *size, Role::Child);
    }
    cx.close();
}

/// A type that stands alone: a cast, a template argument, a base.
pub fn ty(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    if node.kind() == "type_descriptor" {
        let text = whole(cx, node, 0);
        let declared = declared(cx, node.child_by_field_name("declarator"), 0);
        written(
            cx,
            role,
            node,
            &text,
            node.child_by_field_name("type"),
            &declared.sizes,
        );
    } else {
        let text = base(cx, node);
        written(cx, role, node, &text, Some(node), &[]);
    }
}

/// What a type holds: template arguments, a body, the operand of `decltype`.
fn parts(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    match node.kind() {
        "template_type" | "template_function" | "template_method" => {
            if let Some(list) = node.child_by_field_name("arguments") {
                arguments(cx, list, Role::Child);
            }
        }
        "qualified_identifier"
        | "dependent_type"
        | "dependent_name"
        | "type_descriptor"
        | "placeholder_type_specifier" => {
            for part in named(node) {
                cx.nested(Role::Child, part, |cx| parts(cx, part));
            }
        }
        "struct_specifier" | "union_specifier" | "enum_specifier" | "class_specifier" => {
            if node.child_by_field_name("body").is_some() {
                walk::visit(cx, node, Role::Child);
            } else if let Some(name) = node.child_by_field_name("name") {
                parts(cx, name);
            }
        }
        // Covered by the repair: read what it holds.
        "type_identifier" if cx.text(node).ends_with(')') => {
            let text = cx.text(node);
            let open = text.find('(').map_or(text.len(), |o| o + 1);
            let word = text[..open].trim_end_matches('(').trim_end();
            if matches!(word, "decltype" | "typeof" | "__typeof__" | "__typeof") {
                let inner = &text[open..text.len() - 1];
                if let Some(tree) = walk::expression(inner, walk::is_cpp(node), cx.depth) {
                    walk::graft(cx, &tree, node.start_byte() + open, Role::Child);
                }
            }
        }
        "decltype" => {
            for part in named(node).into_iter().filter(|n| n.kind() != "auto") {
                walk::visit(cx, part, Role::Child);
            }
        }
        _ => {}
    }
}

/// Template arguments: types, or expressions.
pub fn arguments(cx: &mut Cx<'_>, list: ts::Node<'_>, role: Role) {
    for argument in named(list) {
        walk::visit(cx, argument, role);
    }
}

/// `A::B<T>::m` → `A.B.m`
pub fn dotted(cx: &Cx<'_>, node: ts::Node<'_>) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut now = Some(node);
    while let Some(node) = now {
        now = None;
        match node.kind() {
            "qualified_identifier" => {
                if let Some(scope) = node.child_by_field_name("scope") {
                    parts.push(dotted(cx, scope));
                }
                now = fields(node, "name").into_iter().next();
            }
            "nested_namespace_specifier" => {
                let inner = named(node);
                parts.extend(inner.iter().map(|n| dotted(cx, *n)));
            }
            "template_type" | "template_function" | "template_method" => {
                now = node.child_by_field_name("name");
            }
            "dependent_name" => now = named(node).into_iter().next(),
            "operator_cast" => parts.push(declare::conversion(cx, node)),
            "operator_name" => {
                let text = spelled(cx, node);
                let word = text["operator".len().min(text.len())..]
                    .starts_with(|c: char| c.is_alphabetic());
                parts.push(if word && !text.starts_with("operator ") {
                    text.replacen("operator", "operator ", 1)
                } else {
                    text
                });
            }
            _ => parts.push(spelled(cx, node)),
        }
    }
    parts.join(".")
}
