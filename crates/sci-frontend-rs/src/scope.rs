//! Lexical scopes, item collection and name resolution inputs.

use crate::types::{segments, Items, Receiver, Resolved, TraitDef, Ty, TypeDef, UseEntry};
use sci_ir::FnId;
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

pub(crate) fn children(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|child| !child.is_extra())
        .collect::<Vec<_>>()
        .into_iter()
}

pub(crate) fn all_children(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .filter(|child| !child.is_extra())
        .collect::<Vec<_>>()
        .into_iter()
}

pub(crate) fn text<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    source.get(node.byte_range()).unwrap_or_default()
}

pub(crate) fn has_token(node: Node<'_>, token: &str) -> bool {
    all_children(node).any(|child| !child.is_named() && child.kind() == token)
}

/// Syntax that starts a separately lowered function unit.
pub(crate) fn unit_boundary(kind: &str) -> bool {
    matches!(kind, "function_item" | "closure_expression" | "async_block")
}

/// Item syntax whose contents never execute in the enclosing body.
pub(crate) fn item_boundary(kind: &str) -> bool {
    matches!(
        kind,
        "function_item"
            | "impl_item"
            | "trait_item"
            | "mod_item"
            | "struct_item"
            | "enum_item"
            | "union_item"
            | "type_item"
            | "macro_definition"
            | "function_signature_item"
            | "foreign_mod_item"
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum UnitKind {
    Module,
    Function,
    Closure,
    Async,
}

pub(crate) struct Unit<'tree> {
    pub id: FnId,
    pub node: Node<'tree>,
    pub kind: UnitKind,
    pub name: String,
    pub short: String,
    pub module: Vec<String>,
    /// Item lookup scope: module segments plus enclosing function names.
    pub scope: Vec<String>,
    pub impl_idx: Option<usize>,
    pub trait_path: Option<String>,
    pub generic_nodes: Vec<(String, Vec<Node<'tree>>)>,
    pub generics: Vec<(String, Vec<String>)>,
    pub self_ty: Option<Ty>,
    pub parent: Option<FnId>,
    pub is_async: bool,
    pub is_unsafe: bool,
    pub is_move: bool,
    pub receiver: Receiver,
}

pub(crate) struct Units<'tree> {
    pub items: Vec<Unit<'tree>>,
    pub table: Items<'tree>,
    /// `mod name;` declarations whose contents live in another file.
    pub external_mods: Vec<(Vec<String>, Node<'tree>)>,
}

#[derive(Clone)]
struct Ctx<'tree> {
    module: Vec<String>,
    scope: Vec<String>,
    impl_idx: Option<usize>,
    trait_path: Option<String>,
    generics: Vec<(String, Vec<Node<'tree>>)>,
    parent: Option<FnId>,
}

impl<'tree> Units<'tree> {
    pub fn new(root: Node<'tree>, source: &'tree str) -> Self {
        let mut units = Self {
            items: vec![],
            table: Items {
                source,
                fns: BTreeMap::new(),
                types: BTreeMap::new(),
                traits: BTreeMap::new(),
                impls: vec![],
                uses: BTreeMap::new(),
                mods: BTreeSet::from(["crate".to_owned()]),
                consts: BTreeMap::new(),
                macros: BTreeSet::new(),
                variants: BTreeMap::new(),
            },
            external_mods: vec![],
        };
        units.items.push(Unit {
            id: 0,
            node: root,
            kind: UnitKind::Module,
            name: "crate".into(),
            short: "crate".into(),
            module: vec!["crate".into()],
            scope: vec!["crate".into()],
            impl_idx: None,
            trait_path: None,
            generic_nodes: vec![],
            generics: vec![],
            self_ty: None,
            parent: None,
            is_async: false,
            is_unsafe: false,
            is_move: false,
            receiver: Receiver::None,
        });
        let ctx = Ctx {
            module: vec!["crate".into()],
            scope: vec!["crate".into()],
            impl_idx: None,
            trait_path: None,
            generics: vec![],
            parent: Some(0),
        };
        for child in children(root) {
            units.visit(child, &ctx);
        }
        units.resolve();
        units
    }

    fn source(&self) -> &'tree str {
        self.table.source
    }

    fn visit(&mut self, node: Node<'tree>, ctx: &Ctx<'tree>) {
        let source = self.source();
        let name_of = |node: Node<'tree>| {
            node.child_by_field_name("name")
                .map(|name| text(name, source).to_owned())
        };
        match node.kind() {
            "mod_item" => {
                let Some(name) = name_of(node) else { return };
                let mut module = ctx.scope.clone();
                module.push(name);
                self.table.mods.insert(module.join("::"));
                match node.child_by_field_name("body") {
                    Some(body) => {
                        let inner = Ctx {
                            module: module.clone(),
                            scope: module,
                            impl_idx: None,
                            trait_path: None,
                            generics: vec![],
                            parent: ctx.parent,
                        };
                        for child in children(body) {
                            self.visit(child, &inner);
                        }
                    }
                    None => self.external_mods.push((module, node)),
                }
            }
            "use_declaration" => {
                if let Some(argument) = node.child_by_field_name("argument") {
                    let mut entries = vec![];
                    use_tree(argument, source, &[], &mut entries);
                    self.table
                        .uses
                        .entry(ctx.module.join("::"))
                        .or_default()
                        .extend(entries);
                }
            }
            "struct_item" | "enum_item" | "union_item" | "type_item" => {
                let Some(name) = name_of(node) else { return };
                let path = format!("{}::{name}", ctx.scope.join("::"));
                let mut fields = BTreeMap::new();
                if let Some(body) = node.child_by_field_name("body") {
                    match body.kind() {
                        "field_declaration_list" => {
                            for field in children(body).filter(|f| f.kind() == "field_declaration")
                            {
                                if let (Some(name), Some(ty)) = (
                                    field.child_by_field_name("name"),
                                    field.child_by_field_name("type"),
                                ) {
                                    fields.insert(text(name, source).to_owned(), ty);
                                }
                            }
                        }
                        "ordered_field_declaration_list" => {
                            let mut cursor = body.walk();
                            for (index, ty) in
                                body.children_by_field_name("type", &mut cursor).enumerate()
                            {
                                fields.insert(index.to_string(), ty);
                            }
                        }
                        "enum_variant_list" => {
                            let variants = children(body)
                                .filter(|v| v.kind() == "enum_variant")
                                .filter_map(name_of)
                                .collect();
                            self.table.variants.insert(path.clone(), variants);
                        }
                        _ => {}
                    }
                }
                let kind = match node.kind() {
                    "struct_item" => "struct",
                    "enum_item" => "enum",
                    "union_item" => "union",
                    _ => "alias",
                };
                self.table.types.insert(
                    path,
                    TypeDef {
                        kind,
                        module: ctx.module.clone(),
                        copy: derives(node, source, "Copy"),
                        fields,
                        alias: (kind == "alias")
                            .then(|| node.child_by_field_name("type"))
                            .flatten(),
                        drop_fn: None,
                    },
                );
            }
            "trait_item" => {
                let Some(name) = name_of(node) else { return };
                let path = format!("{}::{name}", ctx.scope.join("::"));
                let mut methods = BTreeMap::new();
                let inner = Ctx {
                    trait_path: Some(path.clone()),
                    impl_idx: None,
                    generics: ctx.generics.clone(),
                    ..ctx.clone()
                };
                if let Some(body) = node.child_by_field_name("body") {
                    for item in children(body) {
                        match item.kind() {
                            "function_item" => {
                                let id = self.function(item, &inner, false);
                                if let Some(name) = name_of(item) {
                                    methods.insert(name, Some(id));
                                }
                            }
                            "function_signature_item" => {
                                if let Some(name) = name_of(item) {
                                    methods.insert(name, None);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                self.table.traits.insert(path, TraitDef { methods });
            }
            "impl_item" => {
                let index = self.table.impls.len();
                let mut generics = ctx.generics.clone();
                generics.extend(type_parameters(node, source));
                self.table.impls.push(crate::types::ImplDef {
                    node,
                    module: ctx.module.clone(),
                    self_path: None,
                    trait_path: None,
                    methods: BTreeMap::new(),
                    generic: false,
                });
                let inner = Ctx {
                    impl_idx: Some(index),
                    trait_path: None,
                    generics,
                    ..ctx.clone()
                };
                if let Some(body) = node.child_by_field_name("body") {
                    for item in children(body) {
                        if item.kind() == "function_item" {
                            let id = self.function(item, &inner, false);
                            if let Some(name) = name_of(item) {
                                self.table.impls[index].methods.insert(name, id);
                            }
                        } else if item.kind() != "type_item" {
                            // Associated types are not module-level aliases.
                            self.visit(item, &inner);
                        }
                    }
                }
            }
            "function_item" => {
                self.function(node, ctx, true);
            }
            "const_item" | "static_item" => {
                if let Some(name) = name_of(node) {
                    let path = format!("{}::{name}", ctx.scope.join("::"));
                    let is_mut = children(node).any(|c| c.kind() == "mutable_specifier");
                    self.table
                        .consts
                        .insert(path, (is_mut, node.child_by_field_name("type")));
                }
                if let Some(value) = node.child_by_field_name("value") {
                    self.visit(value, ctx);
                }
            }
            "macro_definition" => {
                if let Some(name) = name_of(node) {
                    self.table.macros.insert(name);
                }
            }
            "closure_expression" | "async_block" => {
                let id = self.items.len() as FnId;
                let kind = if node.kind() == "async_block" {
                    UnitKind::Async
                } else {
                    UnitKind::Closure
                };
                self.items.push(Unit {
                    id,
                    node,
                    kind,
                    name: String::new(),
                    short: String::new(),
                    module: ctx.module.clone(),
                    scope: ctx.scope.clone(),
                    impl_idx: ctx.impl_idx,
                    trait_path: ctx.trait_path.clone(),
                    generic_nodes: ctx.generics.clone(),
                    generics: vec![],
                    self_ty: None,
                    parent: ctx.parent,
                    is_async: kind == UnitKind::Async,
                    is_unsafe: false,
                    is_move: has_token(node, "move"),
                    receiver: Receiver::None,
                });
                let inner = Ctx {
                    parent: Some(id),
                    ..ctx.clone()
                };
                for child in children(node) {
                    self.visit(child, &inner);
                }
            }
            _ => {
                for child in children(node) {
                    self.visit(child, ctx);
                }
            }
        }
    }

    fn function(&mut self, node: Node<'tree>, ctx: &Ctx<'tree>, free: bool) -> FnId {
        let source = self.source();
        let id = self.items.len() as FnId;
        let short = node
            .child_by_field_name("name")
            .map_or_else(String::new, |name| text(name, source).to_owned());
        let modifiers = children(node)
            .find(|child| child.kind() == "function_modifiers")
            .map(|m| text(m, source))
            .unwrap_or_default();
        let mut generics = ctx.generics.clone();
        generics.extend(type_parameters(node, source));
        let receiver = node
            .child_by_field_name("parameters")
            .and_then(|params| children(params).find(|p| p.kind() == "self_parameter"))
            .map_or(Receiver::None, |param| {
                let spelled = text(param, source);
                if spelled.starts_with('&') && spelled.contains("mut") {
                    Receiver::RefMut
                } else if spelled.starts_with('&') {
                    Receiver::Ref
                } else {
                    Receiver::Value
                }
            });
        if free {
            self.table
                .fns
                .insert(format!("{}::{short}", ctx.scope.join("::")), id);
        }
        self.items.push(Unit {
            id,
            node,
            kind: UnitKind::Function,
            name: String::new(),
            short: short.clone(),
            module: ctx.module.clone(),
            scope: ctx.scope.clone(),
            impl_idx: ctx.impl_idx,
            trait_path: ctx.trait_path.clone(),
            generic_nodes: generics.clone(),
            generics: vec![],
            self_ty: None,
            parent: ctx.parent,
            is_async: modifiers.split_whitespace().any(|m| m == "async"),
            is_unsafe: modifiers.split_whitespace().any(|m| m == "unsafe"),
            is_move: false,
            receiver,
        });
        let mut scope = ctx.scope.clone();
        scope.push(short);
        let inner = Ctx {
            module: ctx.module.clone(),
            scope,
            impl_idx: ctx.impl_idx,
            trait_path: ctx.trait_path.clone(),
            generics,
            parent: Some(id),
        };
        if let Some(body) = node.child_by_field_name("body") {
            for child in children(body) {
                self.visit(child, &inner);
            }
        }
        id
    }

    /// Resolve impl headers, `Drop` impls, generic bounds and qualified unit names.
    fn resolve(&mut self) {
        let source = self.source();
        for index in 0..self.table.impls.len() {
            let (node, module) = {
                let imp = &self.table.impls[index];
                (imp.node, imp.module.clone())
            };
            let params: BTreeSet<_> = type_parameters(node, source)
                .into_iter()
                .map(|(name, _)| name)
                .collect();
            let self_path = node.child_by_field_name("type").and_then(|ty| {
                let path = segments(ty, source);
                if path.len() == 1 && params.contains(&path[0]) {
                    return None;
                }
                match self.table.resolve(&module, &module, &path) {
                    Some(Resolved::Type(local)) => Some(local),
                    _ => None,
                }
            });
            let generic = node.child_by_field_name("type").is_some_and(|ty| {
                let path = segments(ty, source);
                path.len() == 1 && params.contains(&path[0])
            });
            let trait_path = node
                .child_by_field_name("trait")
                .map(|tr| self.table.trait_name(tr, &module, &module));
            let imp = &mut self.table.impls[index];
            imp.self_path = self_path.clone();
            imp.trait_path = trait_path.clone();
            imp.generic = generic;
            if let (Some(ty), Some(tr)) = (&self_path, &trait_path) {
                if tr == "Drop" || tr.ends_with("::Drop") {
                    let drop_fn = imp.methods.get("drop").copied();
                    if let Some(def) = self.table.types.get_mut(ty) {
                        def.drop_fn = drop_fn;
                    }
                }
            }
        }
        let mut closures: BTreeMap<FnId, usize> = BTreeMap::new();
        for index in 1..self.items.len() {
            let generics: Vec<_> = self.items[index]
                .generic_nodes
                .iter()
                .map(|(name, bounds)| {
                    let unit = &self.items[index];
                    (
                        name.clone(),
                        bounds
                            .iter()
                            .map(|b| self.table.trait_name(*b, &unit.scope, &unit.module))
                            .collect(),
                    )
                })
                .collect();
            let unit = &self.items[index];
            let self_ty = match (unit.impl_idx, &unit.trait_path) {
                (Some(imp), _) => {
                    let imp = &self.table.impls[imp];
                    Some(match &imp.self_path {
                        Some(path) => Ty::Local(path.clone()),
                        None => imp
                            .node
                            .child_by_field_name("type")
                            .map_or(Ty::Unknown, |ty| {
                                self.table
                                    .parse_type(ty, &imp.module, &imp.module, None, &generics)
                            }),
                    })
                }
                (None, Some(tr)) => Some(Ty::Generic {
                    name: "Self".into(),
                    bounds: vec![tr.clone()],
                }),
                _ => None,
            };
            let name = match unit.kind {
                UnitKind::Function => match (unit.impl_idx, &unit.trait_path) {
                    (Some(imp), _) => {
                        let imp = &self.table.impls[imp];
                        let owner = self_ty.as_ref().and_then(Ty::atom).unwrap_or_else(|| {
                            imp.node
                                .child_by_field_name("type")
                                .map_or("_".into(), |ty| text(ty, source).to_owned())
                        });
                        match &imp.trait_path {
                            Some(tr) => format!("<{owner} as {tr}>::{}", unit.short),
                            None => format!("{owner}::{}", unit.short),
                        }
                    }
                    (None, Some(tr)) => format!("{tr}::{}", unit.short),
                    _ => format!("{}::{}", unit.scope.join("::"), unit.short),
                },
                UnitKind::Closure | UnitKind::Async => {
                    let parent = unit.parent.unwrap_or(0);
                    let ordinal = closures.entry(parent).or_default();
                    let label = if unit.kind == UnitKind::Async {
                        "async"
                    } else {
                        "closure"
                    };
                    let name = format!(
                        "{}::{{{label}#{ordinal}}}",
                        self.items[parent as usize].name
                    );
                    *ordinal += 1;
                    name
                }
                UnitKind::Module => unreachable!("module unit is first"),
            };
            let unit = &mut self.items[index];
            unit.generics = generics;
            unit.self_ty = self_ty;
            if unit.kind != UnitKind::Function {
                unit.short = name.rsplit("::").next().unwrap_or_default().to_owned();
            }
            unit.name = name;
        }
    }
}

/// Generic parameters and their bounds (inline and `where` clauses).
fn type_parameters<'tree>(node: Node<'tree>, source: &str) -> Vec<(String, Vec<Node<'tree>>)> {
    let mut params: Vec<(String, Vec<Node<'tree>>)> = vec![];
    if let Some(list) = node.child_by_field_name("type_parameters") {
        for param in children(list).filter(|p| p.kind() == "type_parameter") {
            let Some(name) = param.child_by_field_name("name") else {
                continue;
            };
            let bounds = param
                .child_by_field_name("bounds")
                .into_iter()
                .flat_map(children)
                .filter(|b| b.kind() != "lifetime")
                .collect();
            params.push((text(name, source).to_owned(), bounds));
        }
    }
    for clause in children(node).filter(|c| c.kind() == "where_clause") {
        for predicate in children(clause) {
            let Some(left) = predicate.child_by_field_name("left") else {
                continue;
            };
            let name = text(left, source).to_owned();
            let bounds: Vec<_> = predicate
                .child_by_field_name("bounds")
                .into_iter()
                .flat_map(children)
                .filter(|b| b.kind() != "lifetime")
                .collect();
            match params.iter_mut().find(|(param, _)| *param == name) {
                Some((_, existing)) => existing.extend(bounds),
                None => params.push((name, bounds)),
            }
        }
    }
    params
}

fn derives(node: Node<'_>, source: &str, name: &str) -> bool {
    let mut sibling = node.prev_sibling();
    while let Some(current) = sibling {
        if current.is_extra() {
            sibling = current.prev_sibling();
            continue;
        }
        if current.kind() != "attribute_item" {
            break;
        }
        let attribute = text(current, source);
        if attribute.contains("derive")
            && attribute
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .any(|word| word == name)
        {
            return true;
        }
        sibling = current.prev_sibling();
    }
    false
}

/// Flatten a `use` tree into bindings (`*` marks glob imports).
pub(crate) fn use_tree(node: Node<'_>, source: &str, prefix: &[String], out: &mut Vec<UseEntry>) {
    let extend = |path: Node<'_>| {
        let mut full = prefix.to_vec();
        full.extend(segments(path, source));
        full
    };
    match node.kind() {
        "scoped_identifier" | "identifier" | "crate" | "self" | "super" | "metavariable" => {
            let mut path = extend(node);
            if path.last().is_some_and(|last| last == "self") && path.len() > 1 {
                path.pop();
            }
            if let Some(alias) = path.last().cloned() {
                out.push(UseEntry { alias, path });
            }
        }
        "use_as_clause" => {
            if let (Some(path), Some(alias)) = (
                node.child_by_field_name("path"),
                node.child_by_field_name("alias"),
            ) {
                let mut path = extend(path);
                if path.last().is_some_and(|last| last == "self") && path.len() > 1 {
                    path.pop();
                }
                out.push(UseEntry {
                    alias: text(alias, source).to_owned(),
                    path,
                });
            }
        }
        "use_wildcard" => {
            let path = children(node)
                .next()
                .map_or_else(|| prefix.to_vec(), extend);
            out.push(UseEntry {
                alias: "*".into(),
                path,
            });
        }
        "scoped_use_list" => {
            let base = node
                .child_by_field_name("path")
                .map_or_else(|| prefix.to_vec(), extend);
            if let Some(list) = node.child_by_field_name("list") {
                use_tree(list, source, &base, out);
            }
        }
        "use_list" => {
            for item in children(node) {
                use_tree(item, source, prefix, out);
            }
        }
        _ => {}
    }
}

/// Names a closure or async block reads from its environment. The same
/// syntactic analysis runs in the creator and in the unit itself.
pub(crate) fn free_names(node: Node<'_>, source: &str) -> Vec<String> {
    let mut uses = BTreeSet::new();
    let mut binders = BTreeSet::new();
    if let Some(params) = node.child_by_field_name("parameters") {
        pattern_binders(params, source, &mut binders);
    }
    for child in children(node).filter(|c| c.kind() != "closure_parameters") {
        collect_uses(child, source, &mut uses, &mut binders);
    }
    uses.difference(&binders).cloned().collect()
}

fn collect_uses(
    node: Node<'_>,
    source: &str,
    uses: &mut BTreeSet<String>,
    binders: &mut BTreeSet<String>,
) {
    if item_boundary(node.kind()) {
        return;
    }
    match node.kind() {
        "identifier" => {
            uses.insert(text(node, source).to_owned());
        }
        "self" => {
            uses.insert("self".into());
        }
        "scoped_identifier" => {
            // Only a leading local name can be a variable; paths are items.
        }
        "field_expression" => {
            if let Some(value) = node.child_by_field_name("value") {
                collect_uses(value, source, uses, binders);
            }
        }
        "macro_invocation" => {
            for tree in children(node).filter(|c| c.kind() == "token_tree") {
                for name in token_names(tree, source) {
                    uses.insert(name);
                }
            }
        }
        "let_declaration" | "for_expression" | "let_condition" => {
            if let Some(pattern) = node.child_by_field_name("pattern") {
                pattern_binders(pattern, source, binders);
            }
            for field in ["value", "alternative", "body", "type"] {
                if let Some(child) = node.child_by_field_name(field) {
                    collect_uses(child, source, uses, binders);
                }
            }
        }
        "match_pattern" => {
            for child in children(node) {
                if Some(child) == node.child_by_field_name("condition") {
                    collect_uses(child, source, uses, binders);
                } else {
                    pattern_binders(child, source, binders);
                }
            }
        }
        "closure_expression" => {
            if let Some(params) = node.child_by_field_name("parameters") {
                pattern_binders(params, source, binders);
            }
            if let Some(body) = node.child_by_field_name("body") {
                collect_uses(body, source, uses, binders);
            }
        }
        "struct_expression" => {
            if let Some(body) = node.child_by_field_name("body") {
                collect_uses(body, source, uses, binders);
            }
        }
        "call_expression" => {
            for child in children(node) {
                collect_uses(child, source, uses, binders);
            }
        }
        "label" | "type_identifier" | "primitive_type" | "field_identifier" => {}
        _ => {
            for child in children(node) {
                collect_uses(child, source, uses, binders);
            }
        }
    }
}

/// Identifiers bound by a pattern (or closure parameter list).
pub(crate) fn pattern_binders(node: Node<'_>, source: &str, out: &mut BTreeSet<String>) {
    for name in binder_nodes(node) {
        out.insert(text(name, source).to_owned());
    }
}

/// Identifier nodes that a pattern binds, in source order.
pub(crate) fn binder_nodes(node: Node<'_>) -> Vec<Node<'_>> {
    fn walk<'tree>(node: Node<'tree>, out: &mut Vec<Node<'tree>>) {
        match node.kind() {
            "identifier" => {
                // Upper-case single identifiers in patterns name unit variants or constants.
                out.push(node);
            }
            "shorthand_field_identifier" => out.push(node),
            "tuple_struct_pattern" | "struct_pattern" => {
                let ty = node.child_by_field_name("type");
                for child in children(node) {
                    if Some(child) != ty {
                        walk(child, out);
                    }
                }
            }
            "field_pattern" => match node.child_by_field_name("pattern") {
                Some(pattern) => walk(pattern, out),
                None => {
                    if let Some(name) = node.child_by_field_name("name") {
                        walk(name, out);
                    }
                }
            },
            "parameter" => {
                if let Some(pattern) = node.child_by_field_name("pattern") {
                    walk(pattern, out);
                }
            }
            "scoped_identifier" | "range_pattern" | "generic_pattern" | "macro_invocation"
            | "_" => {}
            "self" => out.push(node),
            _ if node.kind().ends_with("_literal") => {}
            _ => {
                for child in children(node) {
                    if child.kind() != "type_identifier" && !child.kind().ends_with("_type") {
                        walk(child, out);
                    }
                }
            }
        }
    }
    let mut out = vec![];
    walk(node, &mut out);
    out
}

/// Identifiers referenced inside an unexpanded macro token tree, including
/// inline format arguments such as `{name}` or `{name:?}`.
pub(crate) fn token_names(tree: Node<'_>, source: &str) -> Vec<String> {
    let mut names = vec![];
    let mut previous_dot = false;
    fn walk(node: Node<'_>, source: &str, names: &mut Vec<String>, previous_dot: &mut bool) {
        let mut cursor = node.walk();
        let nodes: Vec<_> = node.children(&mut cursor).collect();
        for (index, child) in nodes.iter().enumerate() {
            match child.kind() {
                "identifier" => {
                    let followed_by_path = nodes
                        .get(index + 1)
                        .is_some_and(|next| matches!(next.kind(), "::" | "!"));
                    let preceded_by_path = index > 0 && nodes[index - 1].kind() == "::";
                    if !*previous_dot && !followed_by_path && !preceded_by_path {
                        names.push(text(*child, source).to_owned());
                    }
                    *previous_dot = false;
                }
                "self" => {
                    names.push("self".into());
                    *previous_dot = false;
                }
                "token_tree" => walk(*child, source, names, previous_dot),
                "string_literal" | "raw_string_literal" => {
                    names.extend(format_names(text(*child, source)));
                    *previous_dot = false;
                }
                "." => *previous_dot = true,
                _ => *previous_dot = false,
            }
        }
    }
    walk(tree, source, &mut names, &mut previous_dot);
    names.sort();
    names.dedup();
    names
}

pub(crate) fn format_names(literal: &str) -> Vec<String> {
    let bytes = literal.as_bytes();
    let mut names = vec![];
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'{' {
            if bytes.get(index + 1) == Some(&b'{') {
                index += 2;
                continue;
            }
            let start = index + 1;
            let mut end = start;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            if end > start
                && !bytes[start].is_ascii_digit()
                && matches!(bytes.get(end), Some(b'}' | b':'))
            {
                names.push(literal[start..end].to_owned());
            }
            index = end;
        } else {
            index += 1;
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_arguments_are_names() {
        assert_eq!(
            format_names("\"{name} {{skip}} {0} {value:?} {}\""),
            vec!["name".to_owned(), "value".to_owned()]
        );
    }
}
