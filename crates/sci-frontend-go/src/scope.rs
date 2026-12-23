//! Package-level symbol collection, function units and lexical captures.
use sci_ir::*;
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

pub(crate) fn children(n: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = n.walk();
    n.named_children(&mut cursor)
        .filter(|c| c.kind() != "comment")
        .collect()
}

pub(crate) fn field<'t>(n: Node<'t>, key: &str) -> Option<Node<'t>> {
    n.child_by_field_name(key)
}

pub(crate) fn fields<'t>(n: Node<'t>, key: &str) -> Vec<Node<'t>> {
    let mut cursor = n.walk();
    n.children_by_field_name(key, &mut cursor)
        .filter(|c| c.kind() != "comment")
        .collect()
}

pub(crate) fn text<'a>(n: Node<'_>, src: &'a str) -> &'a str {
    src.get(n.byte_range()).unwrap_or_default()
}

pub(crate) fn part<'a>(n: Node<'_>, key: &str, src: &'a str) -> &'a str {
    field(n, key).map_or("", |x| text(x, src))
}

pub(crate) fn expr_nodes(n: Node<'_>) -> Vec<Node<'_>> {
    if n.kind() == "expression_list" {
        children(n)
    } else {
        vec![n]
    }
}

pub(crate) fn parameters(list: Node<'_>, src: &str) -> Vec<(String, String)> {
    if list.kind() != "parameter_list" {
        let ty = text(list, src).trim().to_owned();
        return if ty.is_empty() {
            vec![]
        } else {
            vec![(String::new(), ty)]
        };
    }
    let mut out = vec![];
    for param in children(list) {
        match param.kind() {
            "parameter_declaration"
            | "variadic_parameter_declaration"
            | "type_parameter_declaration" => {
                let mut ty = part(param, "type", src).trim().to_owned();
                if param.kind() == "variadic_parameter_declaration" {
                    ty = format!("...{ty}");
                }
                let names = fields(param, "name");
                if names.is_empty() {
                    out.push((String::new(), ty));
                } else {
                    for name in names {
                        out.push((text(name, src).to_owned(), ty.clone()));
                    }
                }
            }
            "identifier" => out.push((text(param, src).to_owned(), String::new())),
            _ => {}
        }
    }
    out
}

pub(crate) fn result_list(node: Node<'_>, src: &str) -> Vec<(String, String)> {
    field(node, "result")
        .map(|r| parameters(r, src))
        .unwrap_or_default()
}

pub(crate) fn function_node(kind: &str) -> bool {
    matches!(
        kind,
        "function_declaration" | "method_declaration" | "func_literal"
    )
}

pub(crate) fn body(node: Node<'_>) -> Option<Node<'_>> {
    field(node, "body")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum UnitKind {
    Package,
    Function,
    Method,
    Closure,
}

pub(crate) struct Unit<'t> {
    pub node: Node<'t>,
    pub parent: Option<FnId>,
    pub symbol: String,
    pub kind: UnitKind,
    pub name: String,
    pub receiver: Option<(String, String)>,
    pub params: Vec<(String, String)>,
    pub results: Vec<(String, String)>,
    pub declared: BTreeSet<String>,
    pub captures: Vec<String>,
    pub capture_writes: BTreeSet<String>,
}

pub(crate) struct File<'t> {
    pub units: Vec<Unit<'t>>,
    pub by_node: BTreeMap<usize, FnId>,
    pub package: String,
    pub imports: BTreeMap<String, DepId>,
    pub dot_imports: Vec<DepId>,
    pub deps: Vec<ExternalDep>,
    pub types: BTreeMap<String, Node<'t>>,
    pub funcs: BTreeMap<(String, String), FnId>,
    pub method_receivers: BTreeMap<FnId, (String, bool)>,
    pub globals: BTreeMap<String, String>,
}

fn norm_owner(ty: &str) -> String {
    ty.trim()
        .trim_start_matches('*')
        .split('[')
        .next()
        .unwrap_or("")
        .trim()
        .to_owned()
}

fn collect_identifier_uses(node: Node<'_>, src: &str, out: &mut BTreeSet<String>, root: bool) {
    if !root && function_node(node.kind()) {
        return;
    }
    if node.kind() == "identifier" {
        out.insert(text(node, src).to_owned());
    }
    for child in node.children(&mut node.walk()) {
        if !root && function_node(child.kind()) {
            continue;
        }
        collect_identifier_uses(child, src, out, false);
    }
}

fn collect_declared_in(node: Node<'_>, src: &str, out: &mut BTreeSet<String>) {
    if function_node(node.kind()) {
        return;
    }
    match node.kind() {
        "short_var_declaration" => {
            if let Some(left) = field(node, "left") {
                for target in expr_nodes(left) {
                    if target.kind() == "identifier" {
                        out.insert(text(target, src).to_owned());
                    }
                }
            }
        }
        "var_spec" | "const_spec" => {
            for name in fields(node, "name") {
                out.insert(text(name, src).to_owned());
            }
        }
        "range_clause" => {
            if let Some(left) = field(node, "left") {
                let is_define = field(node, "right").is_some_and(|right| {
                    let between = src
                        .get(left.end_byte()..right.start_byte())
                        .unwrap_or_default();
                    between.contains(":=")
                });
                if is_define {
                    for target in expr_nodes(left) {
                        if target.kind() == "identifier" {
                            out.insert(text(target, src).to_owned());
                        }
                    }
                }
            }
        }
        "type_switch_statement" => {
            if let Some(alias) = field(node, "alias") {
                for target in expr_nodes(alias) {
                    if target.kind() == "identifier" {
                        out.insert(text(target, src).to_owned());
                    }
                }
            }
        }
        _ => {}
    }
    for child in children(node) {
        if function_node(child.kind()) {
            continue;
        }
        collect_declared_in(child, src, out);
    }
}

fn collect_write_names(node: Node<'_>, src: &str, out: &mut BTreeSet<String>) {
    if function_node(node.kind()) {
        return;
    }
    match node.kind() {
        "assignment_statement" | "short_var_declaration" => {
            if let Some(left) = field(node, "left") {
                for target in expr_nodes(left) {
                    if target.kind() == "identifier" {
                        out.insert(text(target, src).to_owned());
                    }
                }
            }
        }
        "inc_statement" | "dec_statement" => {
            if let Some(child) = children(node).first() {
                if child.kind() == "identifier" {
                    out.insert(text(*child, src).to_owned());
                }
            }
        }
        "range_clause" => {
            if let Some(left) = field(node, "left") {
                let is_define = field(node, "right").is_some_and(|right| {
                    let between = src
                        .get(left.end_byte()..right.start_byte())
                        .unwrap_or_default();
                    between.contains(":=")
                });
                if !is_define {
                    for target in expr_nodes(left) {
                        if target.kind() == "identifier" {
                            out.insert(text(target, src).to_owned());
                        }
                    }
                }
            }
        }
        _ => {}
    }
    for child in children(node) {
        if function_node(child.kind()) {
            continue;
        }
        collect_write_names(child, src, out);
    }
}

impl<'t> File<'t> {
    pub fn collect(root: Node<'t>, src: &str) -> Self {
        let mut file = Self {
            units: vec![],
            by_node: BTreeMap::new(),
            package: String::new(),
            imports: BTreeMap::new(),
            dot_imports: vec![],
            deps: vec![],
            types: BTreeMap::new(),
            funcs: BTreeMap::new(),
            method_receivers: BTreeMap::new(),
            globals: BTreeMap::new(),
        };
        for child in children(root) {
            if child.kind() == "package_clause" {
                if let Some(name) = children(child).first() {
                    file.package = text(*name, src).trim().to_owned();
                }
            }
        }
        if file.package.is_empty() {
            file.package = "main".into();
        }
        file.scan_top(root, src);
        let symbol = format!("{}.<package>", file.package);
        file.units.push(Unit {
            node: root,
            parent: None,
            symbol,
            kind: UnitKind::Package,
            name: "<package>".into(),
            receiver: None,
            params: vec![],
            results: vec![],
            declared: BTreeSet::new(),
            captures: vec![],
            capture_writes: BTreeSet::new(),
        });
        file.by_node.insert(root.id(), 0);
        for child in children(root) {
            file.discover(child, None, src);
        }
        file.resolve_captures(src);
        file
    }

    fn scan_top(&mut self, node: Node<'t>, src: &str) {
        for child in children(node) {
            if function_node(child.kind()) {
                continue;
            }
            match child.kind() {
                "import_spec" => {
                    let raw = part(child, "path", src).trim().trim_matches(['"', '`']);
                    if raw.is_empty() {
                        continue;
                    }
                    let id = if let Some(existing) = self.deps.iter().find(|d| d.key == raw) {
                        existing.id
                    } else {
                        let id = self.deps.len() as DepId;
                        self.deps.push(ExternalDep {
                            id,
                            key: raw.into(),
                            digest: None,
                        });
                        id
                    };
                    let alias = field(child, "name").map(|n| text(n, src).trim().to_owned());
                    match alias.as_deref() {
                        Some("_") => {}
                        Some(".") => {
                            if !self.dot_imports.contains(&id) {
                                self.dot_imports.push(id);
                            }
                        }
                        Some(name) => {
                            self.imports.insert(name.into(), id);
                        }
                        None => {
                            let parts: Vec<_> = raw.split('/').collect();
                            let last = parts.last().copied().unwrap_or(raw);
                            let is_version = last.len() >= 2
                                && last.starts_with('v')
                                && last[1..].bytes().all(|b| b.is_ascii_digit());
                            let name = if is_version && parts.len() >= 2 {
                                parts[parts.len() - 2]
                            } else {
                                last
                            };
                            self.imports.insert(name.to_owned(), id);
                        }
                    }
                }
                "type_spec" | "type_alias" => {
                    let name = part(child, "name", src).trim();
                    if !name.is_empty() {
                        self.types.insert(name.into(), child);
                    }
                }
                "var_spec" | "const_spec" => {
                    let ty = part(child, "type", src).trim().to_owned();
                    for name in fields(child, "name") {
                        let name = text(name, src).trim();
                        if !name.is_empty() && name != "_" {
                            self.globals.insert(name.into(), ty.clone());
                        }
                    }
                }
                _ => self.scan_top(child, src),
            }
        }
    }

    fn discover(&mut self, node: Node<'t>, parent: Option<FnId>, src: &str) {
        if function_node(node.kind()) {
            if node.kind() == "func_literal" {
                self.add_unit(node, parent.unwrap_or(0), UnitKind::Closure, src);
            } else if parent.is_none() {
                let kind = if node.kind() == "method_declaration" {
                    UnitKind::Method
                } else {
                    UnitKind::Function
                };
                self.add_unit(node, 0, kind, src);
            }
            return;
        }
        for child in children(node) {
            self.discover(child, parent, src);
        }
    }

    fn add_unit(&mut self, node: Node<'t>, parent: FnId, kind: UnitKind, src: &str) -> FnId {
        let parent = if kind == UnitKind::Package
            || kind == UnitKind::Function
            || kind == UnitKind::Method
        {
            0
        } else {
            parent
        };
        let id = self.units.len() as FnId;
        let (name, receiver, params, results, symbol) = match kind {
            UnitKind::Function => {
                let name = part(node, "name", src).trim().to_owned();
                let params = field(node, "parameters")
                    .map(|p| parameters(p, src))
                    .unwrap_or_default();
                let results = result_list(node, src);
                let symbol = if name == "init"
                    && self
                        .units
                        .iter()
                        .any(|u| u.kind == UnitKind::Function && u.name == "init")
                {
                    format!("{}.init@{}", self.package, node.start_byte())
                } else {
                    format!("{}.{}", self.package, name)
                };
                (name, None, params, results, symbol)
            }
            UnitKind::Method => {
                let name = part(node, "name", src).trim().to_owned();
                let recv = field(node, "receiver")
                    .and_then(|r| parameters(r, src).into_iter().next())
                    .map(|(n, ty)| (n, ty.trim().to_owned()))
                    .unwrap_or_default();
                let params = field(node, "parameters")
                    .map(|p| parameters(p, src))
                    .unwrap_or_default();
                let results = result_list(node, src);
                let owner = norm_owner(&recv.1);
                let symbol = format!("{}.({}).{}", self.package, recv.1.trim(), name);
                let _ = owner;
                (
                    name,
                    if recv.1.is_empty() && recv.0.is_empty() {
                        None
                    } else {
                        Some(recv)
                    },
                    params,
                    results,
                    symbol,
                )
            }
            UnitKind::Closure => {
                let parent_symbol = self
                    .units
                    .get(parent as usize)
                    .map_or_else(|| self.package.clone(), |u| u.symbol.clone());
                let params = field(node, "parameters")
                    .map(|p| parameters(p, src))
                    .unwrap_or_default();
                let results = result_list(node, src);
                let symbol = format!("{}.$closure@{}", parent_symbol, node.start_byte());
                (
                    format!("closure@{}", node.start_byte()),
                    None,
                    params,
                    results,
                    symbol,
                )
            }
            UnitKind::Package => unreachable!(),
        };
        let mut declared = BTreeSet::new();
        if let Some((receiver_name, _)) = &receiver {
            if !receiver_name.is_empty() && receiver_name != "_" {
                declared.insert(receiver_name.clone());
            }
        }
        for (name, _) in &params {
            if !name.is_empty() && name != "_" {
                declared.insert(name.clone());
            }
        }
        for (name, _) in &results {
            if !name.is_empty() && name != "_" {
                declared.insert(name.clone());
            }
        }
        if let Some(body) = body(node) {
            collect_declared_in(body, src, &mut declared);
        }
        self.by_node.insert(node.id(), id);
        self.units.push(Unit {
            node,
            parent: Some(parent),
            symbol: symbol.clone(),
            kind,
            name: name.clone(),
            receiver: receiver.clone(),
            params: params.clone(),
            results: results.clone(),
            declared,
            captures: vec![],
            capture_writes: BTreeSet::new(),
        });
        if kind == UnitKind::Function {
            if name != "init" {
                self.funcs.insert((String::new(), name), id);
            }
        } else if kind == UnitKind::Method {
            if let Some((_, ty)) = &receiver {
                let owner = norm_owner(ty);
                if !owner.is_empty() {
                    self.funcs.insert((owner.clone(), name), id);
                    self.method_receivers
                        .insert(id, (owner, ty.trim().starts_with('*')));
                }
            }
        }
        if let Some(body) = body(node) {
            self.discover_nested(body, id, src);
        }
        id
    }

    fn discover_nested(&mut self, node: Node<'t>, parent: FnId, src: &str) {
        for child in children(node) {
            if child.kind() == "func_literal" {
                self.add_unit(child, parent, UnitKind::Closure, src);
            } else if function_node(child.kind()) {
                continue;
            } else {
                self.discover_nested(child, parent, src);
            }
        }
    }

    fn resolve_captures(&mut self, src: &str) {
        let len = self.units.len();
        let mut captures: Vec<Vec<String>> = vec![vec![]; len];
        let mut writes: Vec<BTreeSet<String>> = vec![BTreeSet::new(); len];
        for id in 1..len {
            let node = self.units[id].node;
            let Some(b) = body(node) else {
                continue;
            };
            let mut uses = BTreeSet::new();
            collect_identifier_uses(b, src, &mut uses, true);
            let mut local_writes = BTreeSet::new();
            collect_write_names(b, src, &mut local_writes);
            let mut found = BTreeSet::new();
            for name in uses {
                if self.units[id].declared.contains(&name) {
                    continue;
                }
                let mut ancestor = self.units[id].parent;
                while let Some(pid) = ancestor {
                    if pid == 0 {
                        break;
                    }
                    if self.units[pid as usize].declared.contains(&name) {
                        found.insert(name.clone());
                        break;
                    }
                    ancestor = self.units[pid as usize].parent;
                }
            }
            for name in &found {
                if local_writes.contains(name) {
                    writes[id].insert(name.clone());
                }
            }
            captures[id] = found.into_iter().collect();
        }
        for (id, caps) in captures.into_iter().enumerate() {
            self.units[id].captures = caps;
            self.units[id].capture_writes = std::mem::take(&mut writes[id]);
        }
    }
}
