//! Declarations: variables, functions, classes, aliases, macros.
use crate::branches::shouts;
use crate::types::{self, Declared};
use crate::walk;
use sci_uast::{fields, flag, has_token, named, ts, Cx, Kind, Op, Role};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Place {
    File,
    Class,
    Code,
}

/// Where a declaration stands.
#[derive(Clone, Copy)]
pub struct Scope<'a> {
    pub place: Place,
    /// Under `private:` or `protected:`.
    pub hidden: bool,
    class: &'a str,
    bases: &'a [String],
    /// The `template <…>` in front.
    templates: &'a [ts::Node<'a>],
}

impl Scope<'_> {
    pub fn file() -> Self {
        Self {
            place: Place::File,
            hidden: false,
            class: "",
            bases: &[],
            templates: &[],
        }
    }

    pub fn code() -> Self {
        Self {
            place: Place::Code,
            ..Self::file()
        }
    }
}

fn has_word(cx: &Cx<'_>, node: ts::Node<'_>, kind: &str, word: &str) -> bool {
    let parts = named(node).into_iter();
    parts
        .filter(|n| n.kind() == kind)
        .any(|n| cx.text(n) == word)
}

/// `[[nodiscard]]`, `__attribute__((packed))`, `__declspec(dllexport)`.
fn attributes(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    for part in named(node) {
        match part.kind() {
            "attribute_declaration" => {
                for attribute in named(part) {
                    let name = attribute.child_by_field_name("name");
                    let list = named(attribute)
                        .into_iter()
                        .find(|n| n.kind() == "argument_list");
                    decorator(
                        cx,
                        attribute,
                        name.unwrap_or(attribute),
                        &list.map_or(Vec::new(), named),
                    );
                }
            }
            "attribute_specifier" => {
                let lists = named(part).into_iter().flat_map(named);
                let mut queue: Vec<_> = lists.collect();
                queue.reverse();
                while let Some(next) = queue.pop() {
                    match next.kind() {
                        "parenthesized_expression" | "comma_expression" | "argument_list" => {
                            queue.extend(named(next).into_iter().rev());
                        }
                        "call_expression" => {
                            let list = next
                                .child_by_field_name("arguments")
                                .map_or(Vec::new(), named);
                            let name = next.child_by_field_name("function").unwrap_or(next);
                            decorator(cx, next, name, &list);
                        }
                        _ => decorator(cx, next, next, &[]),
                    }
                }
            }
            "ms_declspec_modifier" => {
                if let Some(name) = named(part).first() {
                    decorator(cx, part, *name, &[]);
                }
            }
            _ => {}
        }
    }
}

fn decorator(cx: &mut Cx<'_>, at: ts::Node<'_>, name: ts::Node<'_>, arguments: &[ts::Node<'_>]) {
    let id = cx.open(Kind::Decorator, Role::Decorator, at);
    let text = types::spelled(cx, name);
    cx.name(id, &text);
    walk::visit(cx, name, Role::Callee);
    for argument in arguments {
        walk::visit(cx, *argument, Role::Arg);
    }
    cx.close();
}

/// `static`, `extern`, `const`, access: the flags of a declaration.
fn storage(cx: &Cx<'_>, node: ts::Node<'_>, scope: Scope<'_>) -> u16 {
    let mut out = 0;
    if has_word(cx, node, "storage_class_specifier", "static") {
        // Of a file: not visible outside. Elsewhere: one for all.
        out |= if scope.place == Place::File {
            flag::PRIVATE
        } else {
            flag::STATIC
        };
    }
    if scope.hidden {
        out |= flag::PRIVATE;
    }
    out
}

/// One `Let` or prototype per declarator, after the class the type defines.
pub fn declaration(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, scope: Scope<'_>) {
    let kind = node.child_by_field_name("type");
    let declarators = fields(node, "declarator");
    let defines = kind.is_some_and(|k| {
        k.kind().ends_with("_specifier") && k.child_by_field_name("body").is_some()
    });
    if let Some(kind) = kind.filter(|_| defines || declarators.is_empty()) {
        if kind.kind().ends_with("_specifier") && kind.kind() != "sized_type_specifier" {
            let templates = if declarators.is_empty() {
                scope.templates
            } else {
                &[]
            };
            class(cx, kind, role, Scope { templates, ..scope }, None);
        } else if kind.kind() == "type_identifier" {
            // `Q_OBJECT;`
            let text = cx.text(kind);
            cx.leaf(Kind::Name, role, kind, text);
        } else if declarators.is_empty() {
            // `int;`
            types::ty(cx, kind, role);
        }
    }
    let base = types::head(cx, node);
    let flags = storage(cx, node, scope);
    let external = has_word(cx, node, "storage_class_specifier", "extern");
    let fixed = ["const", "constexpr", "constinit"]
        .iter()
        .any(|w| has_word(cx, node, "type_qualifier", w));
    let mut cursor = node.walk();
    let children: Vec<_> = node
        .children(&mut cursor)
        .enumerate()
        .map(|(i, n)| (n, node.field_name_for_child(i as u32)))
        .collect();
    for (at, (part, field)) in children.iter().enumerate() {
        if *field != Some("declarator") {
            continue;
        }
        let start = part
            .child_by_field_name("declarator")
            .filter(|_| part.kind() == "init_declarator");
        let bound = types::declared(cx, Some(start.unwrap_or(*part)), 0);
        let mut value = part
            .child_by_field_name("value")
            .filter(|_| start.is_some());
        let mut bits = None;
        for (next, field) in &children[at + 1..] {
            match (field, next.kind()) {
                (Some("declarator"), _) | (_, "," | ";") => break,
                (Some("default_value" | "value"), _) if next.is_named() => value = Some(*next),
                (_, "bitfield_clause") => bits = named(*next).first().copied(),
                _ => {}
            }
        }
        if let Some(function) = bound.function {
            let arguments = function
                .child_by_field_name("parameters")
                .map_or(Vec::new(), named);
            let local = scope.place == Place::Code && crate::walk::is_cpp(node) && kind.is_some();
            let simple = kind.is_some_and(|k| {
                matches!(k.kind(), "primitive_type" | "placeholder_type_specifier")
            });
            let fits = if simple {
                arguments.len() == 1
            } else {
                !arguments.is_empty()
            };
            if local && fits && arguments.iter().all(|a| bare(*a)) {
                // `Lock guard(mutex);` reads as a prototype.
                let id = cx.open(Kind::Let, role, node);
                cx.flag(id, flags);
                walk::targets(cx, &bound, *part, Role::Target);
                typed(cx, node, &format!("{base}{}", bound.suffix), &bound);
                if !simple {
                    let id = cx.open(Kind::Call, Role::Value, function);
                    cx.flag(id, flag::NEW);
                    walk::constructed(cx, kind, node, Role::Callee);
                }
                for argument in arguments {
                    let last = argument.child_by_field_name("declarator");
                    let role = if simple { Role::Value } else { Role::Arg };
                    value_of(cx, argument, last, role);
                }
                if !simple {
                    cx.close();
                }
                cx.close();
            } else {
                self::function(cx, node, role, scope, &bound, None);
            }
            continue;
        }
        let id = cx.open(Kind::Let, role, node);
        cx.flag(id, flags);
        if external && value.is_none() {
            cx.flag(id, flag::DECLARATION);
        }
        if fixed && !bound.suffix.starts_with('*') {
            cx.flag(id, flag::VALUED);
        }
        attributes(cx, node);
        walk::targets(cx, &bound, *part, Role::Target);
        let text = format!("{base}{}", bound.suffix);
        match (kind, bits) {
            (Some(kind), Some(bits)) => {
                let text = format!("{text}:{}", types::spelled(cx, bits));
                types::written(cx, Role::Type, kind, &text, None, &[bits]);
            }
            (Some(_), None) => typed(cx, node, &text, &bound),
            _ => {}
        }
        if let Some(value) = value {
            initial(cx, kind, value, &bound);
        }
        cx.close();
    }
}

/// The type of a declaration; the class it defines has its own node.
pub fn typed(cx: &mut Cx<'_>, node: ts::Node<'_>, text: &str, bound: &Declared<'_>) {
    let Some(kind) = node.child_by_field_name("type") else {
        return;
    };
    let defined = kind.child_by_field_name("body").is_some();
    types::written(
        cx,
        Role::Type,
        kind,
        text,
        (!defined).then_some(kind),
        &bound.sizes,
    );
}

/// A parameter that reads as a value: `mutex`, `A::b`, `f()` or `a[1]` in `Lock guard(mutex);`.
fn bare(node: ts::Node<'_>) -> bool {
    let named_type = node.child_by_field_name("type").is_some_and(|t| {
        t.kind() == "type_identifier"
            || t.kind() == "qualified_identifier"
                && !named(t).iter().any(|p| p.kind() == "template_type")
    });
    let mut now = node.child_by_field_name("declarator");
    let count = 1 + usize::from(now.is_some());
    while let Some(part) = now {
        let fits = match part.kind() {
            "abstract_array_declarator" => part.child_by_field_name("size").is_some(),
            "abstract_function_declarator" => part
                .child_by_field_name("parameters")
                .is_some_and(|l| named(l).iter().all(|a| bare(*a))),
            _ => false,
        };
        if !fits {
            return false;
        }
        now = part.child_by_field_name("declarator");
    }
    node.kind() == "parameter_declaration" && named_type && node.named_child_count() == count
}

/// The value a `bare` parameter is.
fn value_of(cx: &mut Cx<'_>, node: ts::Node<'_>, last: Option<ts::Node<'_>>, role: Role) {
    let Some(last) = last else {
        let name = node.child_by_field_name("type").unwrap_or(node);
        if name.kind() == "qualified_identifier" {
            return walk::visit(cx, name, role);
        }
        let text = cx.text(name);
        cx.leaf(Kind::Name, role, name, text);
        return;
    };
    let inner = last.child_by_field_name("declarator");
    if last.kind() == "abstract_array_declarator" {
        cx.open(Kind::Index, role, node);
        value_of(cx, node, inner, Role::Object);
        walk::field(cx, last, "size", Role::Index);
    } else {
        cx.open(Kind::Call, role, node);
        value_of(cx, node, inner, Role::Callee);
        for argument in last
            .child_by_field_name("parameters")
            .map_or(Vec::new(), named)
        {
            value_of(
                cx,
                argument,
                argument.child_by_field_name("declarator"),
                Role::Arg,
            );
        }
    }
    cx.close();
}

/// `= v`, `(v)`, `{v}` after a declared name.
fn initial(cx: &mut Cx<'_>, kind: Option<ts::Node<'_>>, value: ts::Node<'_>, bound: &Declared<'_>) {
    let list = named(value);
    let plain = kind.is_some_and(|k| {
        matches!(
            k.kind(),
            "primitive_type" | "sized_type_specifier" | "placeholder_type_specifier"
        )
    }) || bound.suffix.starts_with('*');
    let direct = value.prev_sibling().is_none_or(|p| p.kind() != "=");
    match (value.kind(), list.as_slice()) {
        ("argument_list" | "initializer_list", [only])
            if plain
                && direct
                && only.kind() != "initializer_pair"
                && !bound.suffix.ends_with(']') =>
        {
            walk::visit(cx, *only, Role::Value);
        }
        ("argument_list", _) => {
            let id = cx.open(Kind::Call, Role::Value, value);
            cx.flag(id, flag::NEW);
            walk::constructed(cx, kind, value, Role::Callee);
            for argument in list {
                walk::visit(cx, argument, Role::Arg);
            }
            cx.close();
        }
        ("initializer_list", _) if direct && !plain && bound.suffix.is_empty() => {
            walk::composite(cx, value, Role::Value, kind, Some(value));
        }
        _ => walk::visit(cx, value, Role::Value),
    }
}

/// A function with its body, or `= default`, `= delete`, `= 0`.
pub fn definition(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, scope: Scope<'_>) {
    if let Some(kind) = node
        .child_by_field_name("type")
        .filter(|k| k.child_by_field_name("body").is_some())
    {
        class(
            cx,
            kind,
            role,
            Scope {
                templates: &[],
                ..scope
            },
            None,
        );
    }
    let bound = types::declared(cx, node.child_by_field_name("declarator"), 0);
    let list = named(node);
    let attempt = list
        .iter()
        .find(|n| matches!(n.kind(), "constructor_try_statement" | "try_statement"));
    let body = node.child_by_field_name("body").or(attempt.copied());
    function(cx, node, role, scope, &bound, body);
}

/// `operator bool` from its cast.
pub fn conversion(cx: &Cx<'_>, node: ts::Node<'_>) -> String {
    let mut kind = types::head(cx, node);
    let mut now = node.child_by_field_name("declarator");
    while let Some(part) = now.filter(|p| p.kind() != "abstract_function_declarator") {
        kind.push(if part.kind() == "abstract_reference_declarator" {
            '&'
        } else {
            '*'
        });
        now = part.child_by_field_name("declarator").or_else(|| {
            named(part)
                .into_iter()
                .find(|n| n.kind().ends_with("declarator"))
        });
    }
    format!("operator {kind}")
}

fn function(
    cx: &mut Cx<'_>,
    node: ts::Node<'_>,
    role: Role,
    scope: Scope<'_>,
    bound: &Declared<'_>,
    body: Option<ts::Node<'_>>,
) {
    let id = cx.open(Kind::Function, role, node);
    let kind = node.child_by_field_name("type");
    let mut name = bound.name.map_or(String::new(), |n| types::dotted(cx, n));
    let mut flags = storage(cx, node, scope);
    // `TEST(a)` cut into a type and a name: see `Shop::split`.
    let halves = kind.zip(bound.name).filter(|(k, n)| {
        k.end_byte() + 1 == n.start_byte()
            && cx
                .source
                .as_bytes()
                .get(k.end_byte())
                .is_some_and(|b| crate::tokens::wordy(*b))
    });
    if let Some((k, n)) = halves {
        name = cx
            .source
            .get(k.start_byte()..n.end_byte())
            .unwrap_or("")
            .to_owned();
    }
    // `void *MACRO(copy)(void *dst, …)`: the macro gives the name, and the
    // parameters are in the second pair of parentheses.
    let mut declarators: Vec<ts::Node<'_>> = Vec::new();
    let mut part = node.child_by_field_name("declarator");
    while let Some(p) = part {
        declarators.push(p);
        part = p.child_by_field_name("declarator");
    }
    let given: Option<(ts::Node<'_>, ts::Node<'_>)> = {
        let fns: Vec<ts::Node<'_>> = declarators.iter().copied().filter(|p| p.kind() == "function_declarator").collect();
        if fns.len() == 2 {
            let (outer, inner) = (fns[0], fns[1]);
            let macro_name = inner.child_by_field_name("declarator").filter(|n| n.kind() == "identifier");
            let real = inner.child_by_field_name("parameters").map(named).and_then(|args| match args.as_slice() {
                [one] if one.kind() == "identifier" => Some(*one),
                [one] if one.kind() == "parameter_declaration" && one.child_by_field_name("declarator").is_none() => {
                    one.child_by_field_name("type").filter(|n| matches!(n.kind(), "identifier" | "type_identifier" | "primitive_type"))
                }
                [one] if one.kind() == "parameter_declaration" && one.child_by_field_name("type").is_none() => {
                    one.child_by_field_name("declarator").filter(|n| n.kind() == "identifier")
                }
                _ => None,
            });
            macro_name.zip(real).map(|(_, real)| (real, outer))
        } else { None }
    };
    if let Some((real, _)) = given {
        name = cx.text(real).to_owned();
    }
    let untyped = kind.is_none() || halves.is_some();
    let mut parameters = bound
        .function
        .and_then(|f| f.child_by_field_name("parameters"));
    if let Some((_, outer)) = given {
        parameters = outer.child_by_field_name("parameters");
    }
    let last = name.rsplit('.').next().unwrap_or("").to_owned();
    let owner = name
        .len()
        .checked_sub(last.len() + 1)
        .map(|e| name[..e].to_owned());
    let class = match &owner {
        Some(owner) => owner.rsplit('.').next().unwrap_or("").to_owned(),
        None => scope.class.to_owned(),
    };
    if scope.place == Place::Class || owner.is_some() {
        flags |= flag::METHOD;
    }
    if untyped && !class.is_empty() && last == class {
        flags |= flag::CONSTRUCTOR;
    }
    let invoked = untyped
        && flags & flag::CONSTRUCTOR == 0
        && owner.is_none()
        && shouts(name.as_bytes())
        && !name.starts_with('~');
    if invoked {
        flags |= flag::MACRO;
        let list = parameters.map_or(String::new(), |p| types::spelled(cx, p));
        let callee = name.clone();
        name.push_str(&list);
        let at = bound.name.unwrap_or(node);
        let d = cx.open(Kind::Decorator, Role::Decorator, at);
        cx.name(d, &callee);
        cx.leaf(Kind::Name, Role::Callee, at, &callee);
        for parameter in parameters.map_or(Vec::new(), named) {
            let kind = parameter.child_by_field_name("type").unwrap_or(parameter);
            if bare(parameter) && cx.text(kind).bytes().all(crate::tokens::wordy) {
                let text = cx.text(kind);
                cx.leaf(Kind::Name, Role::Arg, kind, text);
            } else if bare(parameter) {
                walk::visit(cx, kind, Role::Arg);
            } else if parameter.kind() == "identifier" {
                walk::visit(cx, parameter, Role::Arg);
            } else {
                let text = types::whole(cx, parameter, 0);
                types::written(cx, Role::Arg, parameter, &text, Some(kind), &[]);
            }
        }
        cx.close();
    }
    cx.name(id, &name);
    attributes(cx, node);
    generics(cx, scope);
    if !invoked {
        if let Some(list) = parameters {
            self::parameters(cx, id, list, &old_style(cx, node));
        }
    }
    let from = given.map_or(bound.function, |(_, outer)| Some(outer));
    let result = from.and_then(|f| {
        named(f)
            .into_iter()
            .find(|n| n.kind() == "trailing_return_type")
    });
    let result = result.and_then(|r| named(r).into_iter().next());
    if let Some(result) = result {
        types::ty(cx, result, Role::Type);
    } else if !untyped {
        let text = if let Some((_, outer)) = given {
            let list = outer.child_by_field_name("parameters").map_or(String::new(), |p| {
                let args: Vec<String> = named(p).into_iter().map(|a| types::whole(cx, a, 1)).collect();
                format!("({})", args.join(","))
            });
            let suffix = bound.suffix.strip_suffix(&list).unwrap_or(&bound.suffix);
            format!("{}{}", types::head(cx, node), suffix)
        } else {
            format!("{}{}", types::head(cx, node), bound.suffix)
        };
        typed(cx, node, &text, bound);
    }
    if let Some(function) = from {
        for clause in named(function)
            .into_iter()
            .filter(|n| n.kind() == "requires_clause")
        {
            constraint(cx, clause);
        }
    }
    match body {
        Some(body) => {
            let inits = named(node).into_iter().chain(named(body));
            let inits = inits
                .filter(|n| n.kind() == "field_initializer_list")
                .flat_map(named)
                .collect::<Vec<_>>();
            let start = inits
                .first()
                .map_or(body.start_byte(), |n| n.start_byte().min(body.start_byte()));
            cx.b.open(Kind::Block, Role::Body, start, body.end_byte());
            for init in inits
                .into_iter()
                .filter(|n| n.kind() == "field_initializer")
            {
                member_init(cx, init, &class, scope);
            }
            if body.kind() == "compound_statement" {
                walk::items(cx, &named(body), Scope::code());
            } else {
                walk::visit(cx, body, Role::Child);
            }
            cx.close();
        }
        None => flags |= flag::DECLARATION,
    }
    cx.flag(id, flags);
    cx.close();
}

/// `f(a, b) int a; char *b; { … }`: the declarations between.
fn old_style<'t>(cx: &Cx<'_>, node: ts::Node<'t>) -> Vec<(String, ts::Node<'t>, ts::Node<'t>)> {
    let mut out = Vec::new();
    if node.kind() == "function_definition" {
        for declaration in named(node)
            .into_iter()
            .filter(|n| n.kind() == "declaration")
        {
            for declarator in fields(declaration, "declarator") {
                let name = types::declared(cx, Some(declarator), 0).name;
                let name = name.map_or(String::new(), |n| cx.text(n).to_owned());
                out.push((name, declaration, declarator));
            }
        }
    }
    out
}

type Old<'t> = (String, ts::Node<'t>, ts::Node<'t>);

pub fn parameters(cx: &mut Cx<'_>, function: u32, list: ts::Node<'_>, old: &[Old<'_>]) {
    let mut cursor = list.walk();
    if list
        .children(&mut cursor)
        .any(|n| n.kind() == "..." || n.kind() == "variadic_parameter")
    {
        cx.flag(function, flag::VARIADIC);
    }
    for node in named(list) {
        if node.kind() == "variadic_parameter" {
            continue;
        }
        if node.kind() == "identifier" {
            let id = cx.open(Kind::Param, Role::Param, node);
            let name = cx.text(node);
            cx.name(id, name);
            if let Some((_, declaration, declarator)) = old.iter().find(|o| o.0 == name) {
                let bound = types::declared(cx, Some(*declarator), 0);
                let text = format!("{}{}", types::head(cx, *declaration), bound.suffix);
                typed(cx, *declaration, &text, &bound);
            }
            cx.close();
            continue;
        }
        let kind = node.child_by_field_name("type");
        let bound = types::declared(cx, node.child_by_field_name("declarator"), 0);
        let none = bound.name.is_none() && bound.suffix.is_empty() && !bound.variadic;
        if none && named(list).len() == 1 && kind.is_some_and(|k| cx.text(k) == "void") {
            continue; // `f(void)`
        }
        let id = cx.open(Kind::Param, Role::Param, node);
        if let Some(name) = bound.name {
            let name = types::dotted(cx, name);
            cx.name(id, &name);
        }
        if bound.variadic || node.kind().starts_with("variadic") {
            cx.flag(id, flag::VARIADIC);
        }
        attributes(cx, node);
        if let Some(kind) = kind {
            let text = format!("{}{}", types::head(cx, node), full_suffix(cx, &bound));
            types::written(cx, Role::Type, kind, &text, Some(kind), &bound.sizes);
        }
        walk::field(cx, node, "default_value", Role::Default);
        cx.close();
    }
}

/// A parameter `int f(int)` is a pointer to a function.
fn full_suffix(cx: &Cx<'_>, bound: &Declared<'_>) -> String {
    let list = bound
        .function
        .and_then(|f| f.child_by_field_name("parameters"));
    let list = list.map_or(String::new(), |l| {
        let types: Vec<_> = named(l).iter().map(|p| types::whole(cx, *p, 1)).collect();
        format!("({})", types.join(","))
    });
    format!("{}{list}", bound.suffix)
}

/// `a(1)` → `this->a = 1`; `Base(x)` → the call of `Base`.
fn member_init(cx: &mut Cx<'_>, init: ts::Node<'_>, class: &str, scope: Scope<'_>) {
    let list = named(init);
    let (Some(name), Some(values)) = (list.first(), list.get(1)) else {
        return;
    };
    let text = types::dotted(cx, *name);
    let base = name.kind() != "field_identifier"
        || text == class
        || scope.bases.contains(&text)
        // The class is elsewhere: a guess by the look of the name.
        || scope.place != Place::Class
            && scope.bases.is_empty()
            && text.starts_with(|c: char| c.is_uppercase())
            && !shouts(text.as_bytes());
    let arguments = named(*values);
    if base {
        let id = cx.open(Kind::Call, Role::Child, init);
        cx.flag(id, flag::CONSTRUCTOR);
        walk::constructed(cx, Some(*name), init, Role::Callee);
        for argument in arguments {
            walk::visit(cx, argument, Role::Arg);
        }
        cx.close();
        return;
    }
    cx.open(Kind::Assign, Role::Child, init);
    let id = cx.open(Kind::Member, Role::Target, *name);
    cx.name(id, &text);
    cx.open(Kind::This, Role::Object, *name);
    cx.close();
    cx.close();
    match arguments.as_slice() {
        [only] => walk::visit(cx, *only, Role::Value),
        _ => walk::composite(cx, *values, Role::Value, None, Some(*values)),
    }
    cx.close();
}

pub fn lambda(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Function, role, node);
    cx.flag(id, flag::LAMBDA);
    if let Some(declarator) = node.child_by_field_name("declarator") {
        if let Some(list) = declarator.child_by_field_name("parameters") {
            parameters(cx, id, list, &[]);
        }
        let result = named(declarator)
            .into_iter()
            .find(|n| n.kind() == "trailing_return_type");
        if let Some(result) = result.and_then(|r| named(r).into_iter().next()) {
            types::ty(cx, result, Role::Type);
        }
    }
    if let Some(body) = node.child_by_field_name("body") {
        cx.open(Kind::Block, Role::Body, body);
        // `[x = f()]` names a value: a variable of the body.
        let captures = node
            .child_by_field_name("captures")
            .map_or(Vec::new(), named);
        for capture in captures
            .into_iter()
            .filter(|c| c.kind() == "lambda_capture_initializer")
        {
            cx.open(Kind::Let, Role::Child, capture);
            walk::must(
                cx,
                capture.child_by_field_name("left"),
                capture,
                Role::Target,
            );
            walk::field(cx, capture, "right", Role::Value);
            cx.close();
        }
        walk::items(cx, &named(body), Scope::code());
        cx.close();
    }
    cx.close();
}

/// `requires (T a) { a + 1; }`: a function that is never run.
pub fn requires(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Function, role, node);
    cx.flag(id, flag::LAMBDA);
    if let Some(list) = node.child_by_field_name("parameters") {
        parameters(cx, id, list, &[]);
    }
    if let Some(body) = node.child_by_field_name("requirements") {
        cx.open(Kind::Block, Role::Body, body);
        walk::items(cx, &named(body), Scope::code());
        cx.close();
    }
    cx.close();
}

fn constraint(cx: &mut Cx<'_>, clause: ts::Node<'_>) {
    let id = cx.open(Kind::Decorator, Role::Decorator, clause);
    cx.name(id, "requires");
    cx.leaf(Kind::Name, Role::Callee, clause, "requires");
    walk::visit(cx, clause, Role::Arg);
    cx.close();
}

/// The declaration under `template <…>`, which takes the parameters.
pub fn template(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, scope: Scope<'_>) {
    let templates = [scope.templates, &[node]].concat();
    let scope = Scope {
        templates: &templates,
        ..scope
    };
    let list = node.child_by_field_name("parameters");
    for inner in named(node) {
        if Some(inner) != list && inner.kind() != "requires_clause" {
            walk::item(cx, inner, role, scope);
        }
    }
}

/// `class T`, `int N`, `std::integral T`: a name and what bounds it.
fn generics(cx: &mut Cx<'_>, scope: Scope<'_>) {
    let parts = |kind: &str| {
        let all = scope.templates.iter().flat_map(|t| named(*t));
        all.filter(|n| n.kind() == kind).collect::<Vec<_>>()
    };
    for clause in parts("requires_clause") {
        constraint(cx, clause);
    }
    for node in parts("template_parameter_list").into_iter().flat_map(named) {
        let kind = node.child_by_field_name("type");
        let (name, bound, suffix) = if node.kind() == "template_template_parameter_declaration" {
            let inner = named(node)
                .into_iter()
                .next_back()
                .map_or(Vec::new(), named);
            (
                inner.into_iter().find(|n| n.kind() == "type_identifier"),
                None,
                String::new(),
            )
        } else if kind.is_none() {
            let inner = named(node)
                .into_iter()
                .find(|n| n.kind() == "type_identifier");
            let name = node.child_by_field_name("name").or(inner);
            // `class = enable_if_t<…>` has no name: it is a condition.
            let preset = node.child_by_field_name("default_type");
            let name = name.filter(|n| Some(*n) != preset);
            (name, preset.filter(|_| name.is_none()), String::new())
        } else {
            let declared = types::declared(cx, node.child_by_field_name("declarator"), 0);
            (declared.name, kind, declared.suffix)
        };
        let id = cx.open(Kind::Type, Role::TypeParam, node);
        let name = name.map_or("", |n| cx.text(n));
        cx.name(id, name);
        if let Some(bound) = bound {
            let text = types::base(cx, bound) + &suffix;
            types::written(cx, Role::Child, bound, &text, Some(bound), &[]);
        }
        cx.close();
    }
}

/// A class, structure, union or enumeration. `name` replaces the missing one.
pub fn class(
    cx: &mut Cx<'_>,
    node: ts::Node<'_>,
    role: Role,
    scope: Scope<'_>,
    name: Option<&str>,
) {
    let id = cx.open(Kind::Class, role, node);
    let own = node
        .child_by_field_name("name")
        .map(|n| types::dotted(cx, n));
    // `enum : int { … }`: see `Shop::small`.
    let nameless = own
        .as_ref()
        .and_then(|o| o.strip_prefix(':'))
        .map(str::to_owned);
    let own = own.filter(|_| nameless.is_none());
    let own = own.unwrap_or_else(|| name.unwrap_or("").to_owned());
    cx.name(id, &own);
    let op = match node.kind() {
        "enum_specifier" => Op::Enum,
        "union_specifier" => Op::Union,
        _ => Op::Struct,
    };
    cx.op(id, op);
    if scope.hidden {
        cx.flag(id, flag::PRIVATE);
    }
    attributes(cx, node);
    generics(cx, scope);
    let mut bases = Vec::new();
    for part in named(node) {
        if part.kind() == "base_class_clause" {
            for base in named(part) {
                if matches!(
                    base.kind(),
                    "type_identifier" | "template_type" | "qualified_identifier"
                ) {
                    bases.push(types::dotted(cx, base));
                    types::ty(cx, base, Role::Base);
                }
            }
        }
    }
    let under = node
        .child_by_field_name("base")
        .or_else(|| node.child_by_field_name("underlying_type"));
    if let Some(under) = under {
        types::ty(cx, under, Role::Base);
    }
    if let (Some(base), Some(at)) = (nameless, node.child_by_field_name("name")) {
        cx.leaf(Kind::Type, Role::Base, at, &base);
    }
    match node.child_by_field_name("body") {
        Some(body) => {
            cx.open(Kind::Block, Role::Body, body);
            let short = own.rsplit('.').next().unwrap_or("");
            let inner = Scope {
                templates: &[],
                place: Place::Class,
                hidden: node.kind() == "class_specifier",
                class: short,
                bases: &bases,
            };
            walk::items(cx, &named(body), inner);
            cx.close();
        }
        None => cx.flag(id, flag::DECLARATION),
    }
    cx.close();
}

pub fn enumerator(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let name = node.child_by_field_name("name");
    let plain = name.is_some_and(|n| cx.text(n).bytes().all(crate::tokens::wordy));
    if !plain {
        // `ENTRY(a, b)`, `#include "list.def"`
        return walk::must(cx, name, node, role);
    }
    let id = cx.open(Kind::Let, role, node);
    cx.flag(id, flag::VALUED);
    walk::must(cx, name, node, Role::Target);
    walk::field(cx, node, "value", Role::Value);
    cx.close();
}

pub fn alias(
    cx: &mut Cx<'_>,
    node: ts::Node<'_>,
    role: Role,
    scope: Scope<'_>,
    name: Option<ts::Node<'_>>,
    kind: impl FnOnce(&mut Cx<'_>),
) {
    let id = cx.open(Kind::Class, role, node);
    cx.op(id, Op::Alias);
    let name = name.map_or(String::new(), |n| types::dotted(cx, n));
    cx.name(id, &name);
    generics(cx, scope);
    kind(cx);
    cx.close();
}

/// `typedef struct { … } T;` is the class `T`; the other names are aliases.
pub fn typedef(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, scope: Scope<'_>) {
    let kind = node.child_by_field_name("type");
    let bounds: Vec<_> = fields(node, "declarator")
        .into_iter()
        .map(|d| types::declared(cx, Some(d), 0))
        .collect();
    let mut own = String::new();
    if let Some(kind) = kind.filter(|k| k.child_by_field_name("body").is_some()) {
        let first = bounds
            .iter()
            .find(|b| b.suffix.is_empty() && b.function.is_none());
        let first = first.and_then(|b| b.name).map(|n| cx.text(n));
        let tag = kind
            .child_by_field_name("name")
            .map(|n| cx.text(n))
            .filter(|t| !t.starts_with(':'));
        own = tag.or(first).unwrap_or("").to_owned();
        class(cx, kind, role, scope, first);
    }
    for bound in &bounds {
        let name = bound.name.map_or("", |n| cx.text(n));
        if bound.suffix.is_empty() && bound.function.is_none() && name == own {
            continue;
        }
        let head = if own.is_empty() {
            types::head(cx, node)
        } else {
            own.clone()
        };
        let text = format!("{head}{}", full_suffix(cx, bound));
        alias(cx, node, role, scope, bound.name, |cx| {
            if let Some(kind) = kind {
                let inner = Some(kind).filter(|k| k.child_by_field_name("body").is_none());
                types::written(cx, Role::Type, kind, &text, inner, &bound.sizes);
            }
        });
    }
}

/// `using namespace a::b;` imports `*`, `using a::b;` imports `b`.
pub fn using(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let Some(path) = named(node).into_iter().next() else {
        return;
    };
    let whole = types::dotted(cx, path);
    let all = has_token(node, "namespace") || has_token(node, "enum");
    let (module, name) = match whole.rsplit_once('.') {
        Some((module, name)) if !all => (module, name),
        _ => (whole.as_str(), if all { "*" } else { "" }),
    };
    let id = cx.open(Kind::Import, role, node);
    cx.name(id, module);
    cx.leaf(Kind::ImportName, Role::Child, path, name);
    cx.close();
}

/// `#define`: a constant, a type, or a function.
pub fn define(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let name = node.child_by_field_name("name");
    let list = node.child_by_field_name("parameters");
    let value = node.child_by_field_name("value");
    let text = value.map_or(String::new(), |v| replacement(cx.text(v)));
    let at = value.map_or(node.end_byte(), |v| v.start_byte());
    let cpp = walk::is_cpp(node);
    let blank = text.trim().is_empty();
    let read = |cx: &Cx<'_>| {
        (!blank)
            .then(|| walk::expression(&text, cpp, cx.depth))
            .flatten()
    };
    if list.is_none() {
        if !blank && crate::repair::is_type(text.trim().as_bytes()) {
            return alias(cx, node, role, Scope::file(), name, |cx| {
                let text = types::untagged(&text);
                let id = cx.b.open(Kind::Type, Role::Type, at, at + text.len());
                cx.name(id, &text);
                cx.close();
            });
        }
        let expression = read(cx);
        let block = match expression {
            None if !blank => walk::statements(&text, cpp, cx.depth),
            _ => None,
        };
        if block.is_none() {
            let id = cx.open(Kind::Let, role, node);
            cx.flag(id, flag::VALUED | flag::MACRO);
            walk::must(cx, name, node, Role::Target);
            if let Some(tree) = &expression {
                walk::graft(cx, tree, at, Role::Value);
            }
            cx.close();
            return;
        }
    }
    let id = cx.open(Kind::Function, role, node);
    cx.flag(id, flag::MACRO);
    let text_of_name = name.map_or("", |n| cx.text(n));
    cx.name(id, text_of_name);
    if let Some(list) = list {
        for parameter in named(list) {
            let id = cx.open(Kind::Param, Role::Param, parameter);
            let name = cx.text(parameter);
            cx.name(id, name);
            cx.close();
        }
        if has_token(list, "...") {
            cx.flag(id, flag::VARIADIC);
        }
    }
    let expression = read(cx);
    let block = match &expression {
        None if !blank => walk::statements(&text, cpp, cx.depth),
        _ => None,
    };
    if let Some(tree) = expression.as_ref().or(block.as_ref()) {
        let end = value.map_or(at, |v| v.end_byte());
        cx.b.open(Kind::Block, Role::Body, at, end);
        if expression.is_some() {
            cx.b.open(Kind::Return, Role::Child, at, end);
            walk::graft(cx, tree, at, Role::Value);
            cx.close();
        } else {
            walk::graft(cx, tree, at, Role::Child);
        }
        cx.close();
    } else {
        cx.flag(id, flag::DECLARATION);
    }
    cx.close();
}

/// A macro body the parser can read: `a##b` is one word, `#a` is `a`.
fn replacement(text: &str) -> String {
    let mut out = text.as_bytes().to_vec();
    // The word in front keeps a first `#` from being a directive.
    let line = [b"x ", text.as_bytes()].concat();
    let tokens = crate::tokens::scan(&line);
    for (i, token) in tokens.iter().enumerate().skip(1) {
        match &line[token.start..token.end] {
            b"##" => {
                let from = tokens[i - 1].end.max(2) - 2;
                let to = tokens.get(i + 1).map_or(token.end, |t| t.start) - 2;
                out[from..to].fill(b'_');
                // A pasted name, `acquire_##Item`, keeps this mark: no call
                // can say it, so it is given no name when the body is grafted.
                if to > from + 1 {
                    out[from..from + crate::PASTE.len()].copy_from_slice(crate::PASTE.as_bytes());
                }
            }
            b"#" => out[token.start - 2] = b' ',
            _ => {}
        }
    }
    String::from_utf8(out).unwrap_or_default()
}
