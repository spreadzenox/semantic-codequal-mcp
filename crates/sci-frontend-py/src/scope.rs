use sci_ir::FnId;
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

pub(crate) fn children(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let mut cursor = node.walk();
    // Includes named ERROR nodes, but excludes trivia.
    node.named_children(&mut cursor)
        .filter(|child| child.kind() != "comment")
        .collect::<Vec<_>>()
        .into_iter()
}

pub(crate) fn fields<'a>(node: Node<'a>, field: &str) -> impl Iterator<Item = Node<'a>> {
    let mut cursor = node.walk();
    node.children_by_field_name(field, &mut cursor)
        .filter(|child| child.is_named())
        .collect::<Vec<_>>()
        .into_iter()
}

pub(crate) fn text<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    source.get(node.byte_range()).unwrap_or_default()
}

pub(crate) fn syntax_scope(kind: &str) -> bool {
    matches!(
        kind,
        "function_definition" | "class_definition" | "lambda" | "generator_expression"
    )
}

pub(crate) struct Unit<'tree> {
    pub id: FnId,
    pub node: Node<'tree>,
    pub parent: Option<FnId>,
    pub name: String,
    pub counts: BTreeMap<String, usize>,
    pub definitions: BTreeMap<String, FnId>,
    pub globals: BTreeSet<String>,
    pub nonlocals: BTreeSet<String>,
    pub writable_cells: BTreeSet<String>,
}

impl Unit<'_> {
    pub fn is_local(&self, name: &str) -> bool {
        self.counts.contains_key(name)
            && !self.globals.contains(name)
            && !self.nonlocals.contains(name)
    }
}

pub(crate) struct Units<'tree> {
    pub items: Vec<Unit<'tree>>,
    pub by_node: BTreeMap<usize, FnId>,
}

impl<'tree> Units<'tree> {
    pub fn new(root: Node<'tree>, source: &str) -> Self {
        let mut units = Self {
            items: vec![],
            by_node: BTreeMap::new(),
        };
        units.add(root, None, "<module>".to_owned(), source);
        let scopes = &units;
        let writes: Vec<_> = units
            .items
            .iter()
            .flat_map(|unit| {
                unit.nonlocals
                    .iter()
                    .filter_map(move |name| scopes.owner(unit, name).map(|id| (id, name.clone())))
            })
            .collect();
        for (id, name) in writes {
            units.items[id as usize].writable_cells.insert(name);
        }
        units
    }

    fn add(&mut self, node: Node<'tree>, parent: Option<FnId>, name: String, source: &str) -> FnId {
        let id = self.items.len() as FnId;
        self.by_node.insert(node.id(), id);
        let mut unit = Unit {
            id,
            node,
            parent,
            name,
            counts: BTreeMap::new(),
            definitions: BTreeMap::new(),
            globals: BTreeSet::new(),
            nonlocals: BTreeSet::new(),
            writable_cells: BTreeSet::new(),
        };
        if let Some(params) = node.child_by_field_name("parameters") {
            for param in children(params).filter_map(parameter) {
                unit.counts.insert(text(param.name, source).into(), 1);
            }
        }
        let body = body(node);
        let generator = node.kind() == "generator_expression";
        if generator {
            for clause in children(node).filter(|child| child.kind() == "for_in_clause") {
                if let Some(target) = clause.child_by_field_name("left") {
                    let mut names = vec![];
                    pattern_names(target, source, &mut names);
                    for name in names {
                        *unit.counts.entry(name.into()).or_default() += 1;
                    }
                }
            }
        }
        if body != node || parent.is_none() {
            declarations(body, source, &mut unit);
        }
        self.items.push(unit);
        if generator {
            let first = first_iterator(node);
            for child in children(node) {
                if Some(child) == first {
                    for expr in fields(child, "right") {
                        self.discover(expr, parent.unwrap_or(id), source);
                    }
                } else {
                    self.discover(child, id, source);
                }
            }
        } else if body != node || parent.is_none() {
            self.discover(body, id, source);
        }
        id
    }

    fn discover(&mut self, node: Node<'tree>, parent: FnId, source: &str) {
        if syntax_scope(node.kind()) {
            let anonymous = if node.kind() == "generator_expression" {
                "<genexpr>"
            } else {
                "<lambda>"
            };
            let name = node
                .child_by_field_name("name")
                .map_or(anonymous, |name| text(name, source));
            let qualified = if parent == 0 {
                name.to_owned()
            } else {
                format!("{}.{}", self.items[parent as usize].name, name)
            };
            let id = self.add(node, Some(parent), qualified, source);
            let unit = &mut self.items[parent as usize];
            if node.kind() == "function_definition"
                && unit.counts.get(name) == Some(&1)
                && node
                    .parent()
                    .is_some_and(|parent| parent.kind() != "decorated_definition")
            {
                unit.definitions.insert(name.to_owned(), id);
            }
            // Default expressions belong to the enclosing scope.
            if let Some(params) = node.child_by_field_name("parameters") {
                for default in children(params)
                    .filter_map(parameter)
                    .filter_map(|param| param.default)
                {
                    self.discover(default, parent, source);
                }
            }
        } else {
            for child in children(node) {
                self.discover(child, parent, source);
            }
        }
    }

    /// The lexical namespace supplying a name, with class namespaces skipped by closures.
    pub fn owner(&self, unit: &Unit<'_>, name: &str) -> Option<FnId> {
        if unit.is_local(name) {
            return Some(unit.id);
        }
        if unit.globals.contains(name) {
            return self.items[0].counts.contains_key(name).then_some(0);
        }
        let mut parent = unit.parent;
        while let Some(id) = parent {
            let scope = &self.items[id as usize];
            if scope.globals.contains(name) {
                break;
            }
            if scope.node.kind() != "class_definition"
                && scope.is_local(name)
                && !(id == 0 && unit.nonlocals.contains(name))
            {
                return Some(id);
            }
            parent = scope.parent;
        }
        (!unit.nonlocals.contains(name) && self.items[0].counts.contains_key(name)).then_some(0)
    }
}

pub(crate) fn body(node: Node<'_>) -> Node<'_> {
    node.child_by_field_name("body").unwrap_or(node)
}

pub(crate) fn first_iterator(node: Node<'_>) -> Option<Node<'_>> {
    children(node).find(|child| child.kind() == "for_in_clause")
}

pub(crate) struct Parameter<'tree> {
    pub name: Node<'tree>,
    pub kind: &'static str,
    pub annotation: Option<Node<'tree>>,
    pub default: Option<Node<'tree>>,
}

pub(crate) fn parameter(node: Node<'_>) -> Option<Parameter<'_>> {
    let mut name = if node.kind() == "identifier" {
        node
    } else {
        node.child_by_field_name("name")
            .or_else(|| children(node).next())?
    };
    let pattern = match node.kind() {
        "list_splat_pattern" | "dictionary_splat_pattern" => node.kind(),
        _ => name.kind(),
    };
    let kind = match pattern {
        "list_splat_pattern" => "varargs",
        "dictionary_splat_pattern" => "kwargs",
        "identifier" => "positional",
        _ => return None,
    };
    if name.kind() != "identifier" {
        name = children(name).next()?;
    }
    Some(Parameter {
        name,
        kind,
        annotation: node.child_by_field_name("type"),
        default: node.child_by_field_name("value"),
    })
}

pub(crate) fn pattern_names<'a>(node: Node<'_>, source: &'a str, out: &mut Vec<&'a str>) {
    match node.kind() {
        "identifier" => out.push(text(node, source)),
        "attribute" | "subscript" => {}
        _ => children(node).for_each(|child| pattern_names(child, source, out)),
    }
}

pub(crate) fn imports(node: Node<'_>, source: &str) -> Vec<(String, Option<String>)> {
    let module = node
        .child_by_field_name("module_name")
        .map(|name| text(name, source));
    let mut names: Vec<_> = fields(node, "name")
        .map(|name| {
            let imported = name.child_by_field_name("name").unwrap_or(name);
            let imported = text(imported, source);
            let binding = name.child_by_field_name("alias").map_or_else(
                || {
                    if module.is_some() {
                        imported
                    } else {
                        imported.split('.').next().unwrap_or(imported)
                    }
                },
                |alias| text(alias, source),
            );
            let key = module.map_or_else(
                || imported.to_owned(),
                |module| {
                    let separator = if module.ends_with('.') { "" } else { "." };
                    format!("{module}{separator}{imported}")
                },
            );
            (key, Some(binding.to_owned()))
        })
        .collect();
    if let Some(module) = module.filter(|_| names.is_empty()) {
        names.push((module.to_owned(), None));
    }
    names
}

fn declarations(node: Node<'_>, source: &str, unit: &mut Unit<'_>) {
    let mut bindings = vec![];
    match node.kind() {
        "class_definition" | "function_definition" | "lambda" => {
            if let Some(name) = node.child_by_field_name("name") {
                *unit
                    .counts
                    .entry(text(name, source).to_owned())
                    .or_default() += 1;
            }
            if let Some(params) = node.child_by_field_name("parameters") {
                for default in children(params)
                    .filter_map(parameter)
                    .filter_map(|param| param.default)
                {
                    declarations(default, source, unit);
                }
            }
            return;
        }
        "generator_expression" => {
            if let Some(first) = first_iterator(node) {
                for expr in fields(first, "right") {
                    declarations(expr, source, unit);
                }
            }
            return;
        }
        "list_comprehension" | "set_comprehension" | "dictionary_comprehension" => {
            // Comprehension targets do not declare enclosing locals. Walrus
            // assignments in their expressions still bind the containing scope.
            for child in children(node) {
                if child.kind() == "for_in_clause" {
                    for iterable in fields(child, "right") {
                        declarations(iterable, source, unit);
                    }
                } else {
                    declarations(child, source, unit);
                }
            }
            return;
        }
        "global_statement" | "nonlocal_statement" => {
            let names = children(node).map(|name| text(name, source).to_owned());
            if node.kind() == "global_statement" {
                unit.globals.extend(names);
            } else {
                unit.nonlocals.extend(names);
            }
            return;
        }
        "assignment" | "augmented_assignment" | "for_statement" | "named_expression" => {
            if let Some(target) = node
                .child_by_field_name("left")
                .or_else(|| node.child_by_field_name("name"))
            {
                pattern_names(target, source, &mut bindings);
            }
        }
        "as_pattern" => {
            if let Some(target) = node.child_by_field_name("alias") {
                pattern_names(target, source, &mut bindings);
            }
        }
        "delete_statement" => {
            children(node).for_each(|target| pattern_names(target, source, &mut bindings))
        }
        "import_statement" | "import_from_statement" => {
            for (_, name) in imports(node, source) {
                if let Some(name) = name {
                    *unit.counts.entry(name).or_default() += 1;
                }
            }
            return;
        }
        _ => {}
    }
    for name in bindings {
        *unit.counts.entry(name.to_owned()).or_default() += 1;
    }
    for child in children(node) {
        declarations(child, source, unit);
    }
}
