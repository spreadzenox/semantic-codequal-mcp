//! The top of a file: imports, exports, `require`.
use crate::declare::{declaration, is_declaration, Lead};
use crate::walk::visit;
use sci_uast::{fields, flag, has_token, named, ts, Cx, Kind, Role};
use std::collections::HashSet;

pub fn module(cx: &mut Cx<'_>, root: ts::Node<'_>) {
    let top = named(root);
    let exports: Vec<_> = top
        .iter()
        .filter(|n| n.kind() == "export_statement")
        .collect();
    let modular = !exports.is_empty() || top.iter().any(|n| n.kind() == "import_statement");
    // Names exported apart from their declaration.
    let mut public = HashSet::new();
    for export in exports {
        for part in named(*export) {
            match part.kind() {
                "identifier" => {
                    public.insert(cx.text(part));
                }
                "export_clause" => {
                    public.extend(fields_of(part, "name").map(|n| cx.text(n)));
                }
                _ => {}
            }
        }
    }
    for node in top {
        if modular && is_declaration(node) {
            let mut lead = Lead::new(node);
            let mut names = declared(node).into_iter();
            // `declare module "m"` describes something else than this file.
            if names.all(|n| n.kind() != "string" && !public.contains(cx.text(n))) {
                lead.flags |= flag::PRIVATE;
            }
            declaration(cx, node, Role::Child, &lead);
        } else {
            visit(cx, node, Role::Child);
        }
    }
}

/// The names a top-level declaration binds, destructured ones included.
fn declared<'t>(node: ts::Node<'t>) -> Vec<ts::Node<'t>> {
    let mut out = Vec::new();
    let mut stack = fields(node, "name");
    for part in named(node) {
        match part.kind() {
            "variable_declarator" => stack.extend(fields(part, "name")),
            "identifier" if node.kind() == "import_alias" && stack.is_empty() => stack.push(part),
            _ if node.kind() == "ambient_declaration" => out.extend(declared(part)),
            _ => {}
        }
    }
    while let Some(next) = stack.pop() {
        if next.kind().contains("pattern") && next.named_child_count() > 0 {
            stack.extend(named(next));
        } else {
            out.push(next);
        }
    }
    out
}

fn fields_of<'t>(list: ts::Node<'t>, name: &'static str) -> impl Iterator<Item = ts::Node<'t>> {
    named(list)
        .into_iter()
        .filter_map(move |n| n.child_by_field_name(name))
}

fn unquoted(text: &str) -> &str {
    text.trim_matches(['"', '\'', '`'])
}

/// `lodash/fp` is `lodash.fp`; files, aliases of files and URLs stay as written.
fn path(text: &str) -> String {
    let text = unquoted(text);
    if text.starts_with(['.', '/', '~', '#']) || text.starts_with("@/") || text.contains(':') {
        text.to_owned()
    } else {
        text.replace('/', ".")
    }
}

fn open_import(cx: &mut Cx<'_>, role: Role, node: ts::Node<'_>, source: ts::Node<'_>) {
    let id = cx.open(Kind::Import, role, node);
    let path = path(cx.text(source));
    cx.name(id, &path);
}

fn import_name(cx: &mut Cx<'_>, at: ts::Node<'_>, name: &str, alias: Option<ts::Node<'_>>) {
    let id = cx.open(Kind::ImportName, Role::Child, at);
    cx.name(id, name);
    if let Some(alias) = alias {
        visit(cx, alias, Role::Target);
    }
    cx.close();
}

/// `{ a, b as c }` of an import or of a re-export.
fn specifiers(cx: &mut Cx<'_>, list: ts::Node<'_>) {
    for part in named(list) {
        if let Some(name) = part.child_by_field_name("name") {
            let text = unquoted(cx.text(name));
            import_name(cx, part, text, part.child_by_field_name("alias"));
        }
    }
}

pub fn import(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let kids = named(node);
    let require = kids.iter().find(|n| n.kind() == "import_require_clause");
    let source = require.unwrap_or(&node).child_by_field_name("source");
    let Some(source) = source else {
        return cx.opaque(role, node, |_| {});
    };
    open_import(cx, role, node, source);
    if let Some(require) = require {
        import_name(cx, *require, "*", named(*require).first().copied());
    }
    for clause in kids.iter().filter(|n| n.kind() == "import_clause") {
        for part in named(*clause) {
            match part.kind() {
                "namespace_import" => import_name(cx, part, "*", named(part).first().copied()),
                "named_imports" => specifiers(cx, part),
                _ => import_name(cx, part, "default", Some(part)),
            }
        }
    }
    cx.close();
}

/// `export …`: the declaration itself, an import for a re-export, a scope
/// declaration for a list of names, `let default = …` for a default value.
pub fn export(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let kids = named(node);
    if let Some(inner) = node.child_by_field_name("declaration") {
        let mut lead = Lead::new(node);
        lead.decorators = fields(node, "decorator");
        if has_token(node, "default") {
            lead.flags |= flag::DEFAULT;
        }
        return declaration(cx, inner, role, &lead);
    }
    if let Some(source) = node.child_by_field_name("source") {
        open_import(cx, role, node, source);
        for part in kids {
            match part.kind() {
                "namespace_export" => {
                    // `* as default` has no named child.
                    import_name(cx, part, "*", named(part).first().copied());
                }
                "export_clause" => specifiers(cx, part),
                _ => {}
            }
        }
        if has_token(node, "*") {
            import_name(cx, node, "*", None);
        }
        return cx.close();
    }
    if let Some(clause) = kids.iter().find(|n| n.kind() == "export_clause") {
        cx.open(Kind::ScopeDecl, role, node);
        for part in named(*clause) {
            let Some(name) = part.child_by_field_name("name") else {
                visit(cx, part, Role::Child);
                continue;
            };
            if let Some(alias) = part.child_by_field_name("alias") {
                let id = cx.open(Kind::Entry, Role::Child, part);
                let text = unquoted(cx.text(alias));
                cx.name(id, text);
                visit(cx, name, Role::Value);
                cx.close();
            } else {
                visit(cx, name, Role::Child);
            }
        }
        return cx.close();
    }
    if has_token(node, "namespace") {
        cx.open(Kind::ScopeDecl, role, node);
        kids.iter().for_each(|n| visit(cx, *n, Role::Child));
        return cx.close();
    }
    // `export default e`, `export = e`.
    let id = cx.open(Kind::Let, role, node);
    cx.flag(id, flag::DEFAULT);
    cx.leaf(Kind::Name, Role::Target, node, "default");
    kids.iter().for_each(|n| visit(cx, *n, Role::Value));
    cx.close();
}

/// The module of `require('x')` or `import('x')`.
fn required<'t>(cx: &Cx<'_>, call: ts::Node<'t>) -> Option<ts::Node<'t>> {
    let callee = call.child_by_field_name("function")?;
    if call.kind() != "call_expression" || !matches!(cx.text(callee), "require" | "import") {
        return None;
    }
    let arguments = named(call.child_by_field_name("arguments")?);
    let first = arguments.first().filter(|n| n.kind() == "string")?;
    (arguments.len() == 1).then_some(*first)
}

/// `require('x')` as a value.
pub fn require(cx: &mut Cx<'_>, call: ts::Node<'_>, role: Role) -> bool {
    let Some(source) = required(cx, call) else {
        return false;
    };
    open_import(cx, role, call, source);
    cx.close();
    true
}

/// `const x = require('m')`, `const { a, b: c } = require('m')`: plain imports.
pub fn require_declaration(cx: &mut Cx<'_>, declarator: ts::Node<'_>, role: Role) -> bool {
    let (Some(name), Some(value)) = (
        declarator.child_by_field_name("name"),
        declarator.child_by_field_name("value"),
    ) else {
        return false;
    };
    let Some(source) = required(cx, value).filter(|_| cx.text(value).starts_with("require")) else {
        return false;
    };
    let parts = named(name);
    let simple = |n: &ts::Node<'_>| match n.kind() {
        "shorthand_property_identifier_pattern" => true,
        "pair_pattern" => ["key", "value"].iter().all(|f| {
            n.child_by_field_name(f)
                .is_some_and(|c| matches!(c.kind(), "property_identifier" | "identifier"))
        }),
        _ => false,
    };
    match name.kind() {
        "identifier" => {}
        "object_pattern" if parts.iter().all(simple) => {}
        _ => return false,
    }
    open_import(cx, role, declarator, source);
    if name.kind() == "identifier" {
        import_name(cx, name, "*", Some(name));
    }
    for part in parts {
        let key = part.child_by_field_name("key").unwrap_or(part);
        let text = cx.text(key);
        import_name(cx, part, text, part.child_by_field_name("value"));
    }
    cx.close();
    true
}

/// `import A = B.C`.
pub fn alias(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, lead: &Lead<'_>) {
    let id = cx.open(Kind::Let, role, node);
    cx.flag(id, lead.flags | flag::VALUED);
    let kids = named(node);
    for (i, part) in kids.into_iter().enumerate() {
        visit(cx, part, if i == 0 { Role::Target } else { Role::Value });
    }
    cx.close();
}

/// `declare module.exports: T`.
pub fn exports(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let id = cx.open(Kind::Let, role, node);
    cx.flag(id, flag::DECLARATION | flag::DEFAULT);
    cx.leaf(Kind::Name, Role::Target, node, "default");
    if let Some(written) = named(node).last() {
        crate::types::written(cx, *written, Role::Type);
    }
    cx.close();
}
