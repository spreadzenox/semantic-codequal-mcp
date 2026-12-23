//! Collect lexical bindings before emitting instructions. Node IDs are only
//! lookup keys within one CST. SSA environment ordering uses byte offsets.
use sci_ir::FnId;
use std::collections::BTreeMap;
use tree_sitter::Node;

pub(crate) fn children(n: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let mut c = n.walk();
    n.named_children(&mut c)
        .filter(|x| x.kind() != "comment")
        .collect::<Vec<_>>()
        .into_iter()
}
pub(crate) fn text<'a>(n: Node<'_>, src: &'a str) -> &'a str {
    src.get(n.byte_range()).unwrap_or_default()
}
pub(crate) fn field<'t>(n: Node<'t>, key: &str) -> Option<Node<'t>> {
    n.child_by_field_name(key)
}
pub(crate) fn token(n: Node<'_>, kind: &str) -> bool {
    let mut c = n.walk();
    let found = n.children(&mut c).any(|x| x.kind() == kind);
    found
}
pub(crate) fn syntax_scope(kind: &str) -> bool {
    matches!(
        kind,
        "function_declaration"
            | "generator_function_declaration"
            | "generator_function"
            | "function_expression"
            | "arrow_function"
            | "method_definition"
    )
}
pub(crate) fn params(n: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    field(n, "parameter")
        .into_iter()
        .chain(field(n, "parameters").into_iter().flat_map(children))
}
pub(crate) fn pattern(n: Node<'_>) -> Node<'_> {
    if n.kind() == "assignment_pattern" {
        return field(n, "left").unwrap_or(n);
    }
    field(n, "pattern")
        .or_else(|| field(n, "name"))
        .unwrap_or(n)
}
pub(crate) fn ancestors(n: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    std::iter::successors(Some(n), |x| x.parent())
}
pub(crate) fn module_key(n: Node<'_>, src: &str) -> String {
    let key = text(n, src).trim_matches(['\'', '"']);
    if key.is_empty() {
        "<empty>".into()
    } else {
        key.into()
    }
}
pub(crate) fn key(scope: Node<'_>, name: &str) -> String {
    format!("{}:{}:{name}", scope.start_byte(), scope.kind())
}

#[derive(Clone, Debug)]
pub(crate) enum Decl<'t> {
    Var,
    Lexical,
    Param,
    Function(Node<'t>),
    Class(String),
    Import(String, String),
}
pub(crate) struct Unit<'t> {
    pub node: Node<'t>,
    pub id: FnId,
    pub name: String,
    pub receiver: Option<String>,
}
#[derive(Default)]
pub(crate) struct Units<'t> {
    pub items: Vec<Unit<'t>>,
    pub ids: BTreeMap<usize, FnId>,
    pub scopes: BTreeMap<usize, BTreeMap<String, Decl<'t>>>,
}
impl<'t> Units<'t> {
    pub fn new(root: Node<'t>, src: &str) -> Self {
        let mut units = Self::default();
        units.visit(root, root, root, src);
        units
    }
    pub fn resolve(&self, n: Node<'t>, name: &str) -> Option<(Node<'t>, &Decl<'t>)> {
        ancestors(n).find_map(|s| Some((s, self.scopes.get(&s.id())?.get(name)?)))
    }
    fn declare(&mut self, site: Node<'t>, n: Node<'t>, decl: Decl<'t>, src: &str) {
        match n.kind() {
            "identifier" | "type_identifier" | "shorthand_property_identifier_pattern" => {
                let entries = self.scopes.entry(site.id()).or_default();
                let name = text(n, src).to_owned();
                if matches!(decl, Decl::Var) {
                    entries.entry(name).or_insert(decl);
                } else {
                    entries.insert(name, decl);
                }
            }
            "pair_pattern" | "assignment_pattern" | "object_assignment_pattern" => {
                if let Some(p) = field(n, "left").or_else(|| field(n, "value")) {
                    self.declare(site, p, decl, src)
                }
            }
            "object_pattern" | "array_pattern" | "rest_pattern" => {
                for p in children(n) {
                    self.declare(site, p, decl.clone(), src)
                }
            }
            _ => {}
        }
    }
    fn imports(&mut self, n: Node<'t>, scope: Node<'t>, module: &str, src: &str) {
        if token(n, "type") {
            return;
        }
        let pair = match n.kind() {
            "identifier" => Some((n, "default")),
            "import_specifier" => {
                field(n, "name").map(|name| (field(n, "alias").unwrap_or(name), text(name, src)))
            }
            "namespace_import" | "import_require_clause" => {
                children(n).next().map(|name| (name, "*"))
            }
            _ => None,
        };
        if let Some((name, imported)) = pair {
            self.declare(
                scope,
                name,
                Decl::Import(module.into(), imported.into()),
                src,
            )
        } else if matches!(
            n.kind(),
            "import_statement" | "import_clause" | "named_imports"
        ) {
            for c in children(n) {
                self.imports(c, scope, module, src)
            }
        }
    }
    fn visit(&mut self, n: Node<'t>, mut unit: Node<'t>, mut scope: Node<'t>, src: &str) {
        if matches!(
            n.kind(),
            "ambient_declaration" | "interface_declaration" | "type_alias_declaration"
        ) {
            return;
        }
        if n.kind() == "program" || syntax_scope(n.kind()) {
            if matches!(
                n.kind(),
                "function_declaration" | "generator_function_declaration"
            ) {
                if let Some(name) = field(n, "name") {
                    self.declare(scope, name, Decl::Function(n), src)
                }
            }
            let id = self.items.len() as FnId;
            let name = field(n, "name")
                .or_else(|| n.parent().and_then(|p| field(p, "name")))
                .map(|p| text(p, src))
                .unwrap_or("<anonymous>");
            let parent = self
                .items
                .get(self.ids.get(&unit.id()).copied().unwrap_or(0) as usize);
            let receiver = match n.kind() {
                "arrow_function" => parent.and_then(|u| u.receiver.clone()).or_else(|| {
                    ancestors(n)
                        .skip(1)
                        .take_while(|a| !syntax_scope(a.kind()))
                        .find(|a| {
                            matches!(
                                a.kind(),
                                "class_declaration" | "class" | "abstract_class_declaration"
                            )
                        })
                        .and_then(|a| field(a, "name"))
                        .map(|x| text(x, src).to_owned())
                }),
                "method_definition" => ancestors(n)
                    .find(|a| {
                        matches!(
                            a.kind(),
                            "class_declaration" | "class" | "abstract_class_declaration"
                        )
                    })
                    .and_then(|a| field(a, "name"))
                    .map(|x| text(x, src).to_owned()),
                _ => None,
            };
            let prefix = receiver
                .as_deref()
                .or_else(|| parent.map(|u| u.name.as_str()))
                .unwrap_or("");
            self.items.push(Unit {
                node: n,
                id,
                name: format!("{prefix}.{name}@{}", n.start_byte()),
                receiver,
            });
            self.ids.insert(n.id(), id);
            unit = n;
            scope = n;
            if matches!(n.kind(), "function_expression" | "generator_function") {
                if let Some(name) = field(n, "name") {
                    self.declare(n, name, Decl::Function(n), src)
                }
            }
            for p in params(n) {
                self.declare(n, pattern(p), Decl::Param, src)
            }
        }
        match n.kind() {
            "statement_block" | "switch_body" | "catch_clause" | "for_statement"
            | "for_in_statement" => scope = n,
            _ => {}
        }
        match n.kind() {
            "variable_declarator" => {
                if let Some(name) = field(n, "name") {
                    if n.parent()
                        .is_some_and(|p| p.kind() == "variable_declaration")
                    {
                        self.declare(unit, name, Decl::Var, src)
                    } else {
                        self.declare(scope, name, Decl::Lexical, src)
                    }
                }
            }
            "for_in_statement" => {
                if let (Some(k), Some(name)) = (field(n, "kind"), field(n, "left")) {
                    if k.kind() == "var" {
                        self.declare(unit, name, Decl::Var, src)
                    } else {
                        self.declare(scope, name, Decl::Lexical, src)
                    }
                }
            }
            "catch_clause" => {
                if let Some(name) = field(n, "parameter") {
                    self.declare(scope, name, Decl::Lexical, src)
                }
            }
            "class_declaration" | "abstract_class_declaration" => {
                if let Some(name) = field(n, "name") {
                    let class = text(name, src).to_owned();
                    self.declare(scope, name, Decl::Class(class), src);
                }
            }
            "import_statement" => {
                if let Some(s) =
                    field(n, "source").or_else(|| children(n).find_map(|c| field(c, "source")))
                {
                    self.imports(n, scope, &module_key(s, src), src)
                }
            }
            _ => {}
        }
        for c in children(n) {
            self.visit(c, unit, scope, src)
        }
    }
}
