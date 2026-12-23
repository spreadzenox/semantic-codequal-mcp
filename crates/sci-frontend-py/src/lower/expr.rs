use super::*;
use crate::scope::{fields, pattern_names};

enum Place<'tree> {
    Local(Node<'tree>),
    Attribute(ValueId, ValueId, Span),
    Index(ValueId, Vec<ValueId>, Span),
    Pattern(Node<'tree>),
}

impl<'tree> Builder<'_, 'tree> {
    fn source_text(&self, node: Node<'_>) -> &str {
        text(node, self.source)
    }

    pub(super) fn expression(&mut self, node: Node<'tree>) -> ValueId {
        if let Some(&recovered) = self.recovery.get(&node.id()) {
            for child in children(node).filter(|child| {
                !child.is_error() && !child.is_missing() && !syntax_scope(child.kind())
            }) {
                self.expression(child);
            }
            return recovered;
        }
        let location = span(node);
        match node.kind() {
            "identifier" => self.load_name(node),
            "integer" | "float" | "true" | "false" | "none" | "ellipsis" => self.literal(node),
            "string" if !children(node).any(|child| child.kind() == "interpolation") => {
                self.literal(node)
            }
            "list" | "dictionary" | "set" | "tuple" | "expression_list" => {
                let args = children(node).map(|child| self.expression(child)).collect();
                let kind = match node.kind() {
                    "list" => "builtins.list",
                    "dictionary" => "builtins.dict",
                    "set" => "builtins.set",
                    _ => "builtins.tuple",
                };
                self.emit(
                    location,
                    Spec::new(&format!("py.literal.{}", &kind[9..]), args).allocation(kind),
                )
                .value()
            }
            "list_comprehension" | "set_comprehension" | "dictionary_comprehension" => {
                self.comprehension(node)
            }
            "generator_expression" => self.generator(node),
            "call" => self.call(node),
            "attribute" => {
                let place = self.place(node);
                self.load_place(place)
            }
            "subscript" => {
                let place = self.place(node);
                self.load_place(place)
            }
            "assignment" | "augmented_assignment" | "named_expression" => self.assignment(node),
            "parenthesized_expression" => children(node)
                .next()
                .map_or(self.unbound, |child| self.expression(child)),
            "conditional_expression" => {
                let items: Vec<_> = children(node).collect();
                if let [yes, condition, no] = items.as_slice() {
                    let condition = self.expression(*condition);
                    self.select(
                        location,
                        condition,
                        |builder| builder.expression(*yes),
                        |builder| builder.expression(*no),
                    )
                } else {
                    self.abstract_expr(node)
                }
            }
            "boolean_operator" => {
                let left = self.field_value(node, "left");
                let Some(right) = node.child_by_field_name("right") else {
                    return left;
                };
                let is_and = node
                    .child_by_field_name("operator")
                    .is_some_and(|node| node.kind() == "and");
                if is_and {
                    self.select(
                        location,
                        left,
                        |builder| builder.expression(right),
                        |_| left,
                    )
                } else {
                    self.select(
                        location,
                        left,
                        |_| left,
                        |builder| builder.expression(right),
                    )
                }
            }
            "binary_operator" | "unary_operator" | "not_operator" | "comparison_operator" => {
                let args = children(node).map(|child| self.expression(child)).collect();
                let operator = node.child_by_field_name("operator");
                let opcode = operator.map_or_else(
                    || format!("py.{}", node.kind()),
                    |op| format!("py.operator.{}", op.kind()),
                );
                self.dynamic_value(
                    location,
                    &opcode,
                    args,
                    OriginKind::DynamicCall,
                    "Python operator may dispatch to user code",
                )
            }
            "await" | "yield" => {
                let args = children(node).map(|child| self.expression(child)).collect();
                let opcode = match node.kind() {
                    "await" => "py.await",
                    _ if node.child(1).is_some_and(|child| child.kind() == "from") => {
                        "py.yield_from"
                    }
                    _ => "py.yield",
                };
                self.suspend(location, opcode, args)
            }
            "lambda" => self.define(node, &[]),
            "slice" => {
                let mut cursor = node.walk();
                let shape: String = node
                    .children(&mut cursor)
                    .filter_map(|part| {
                        if part.kind() == ":" {
                            Some(':')
                        } else if part.is_named() {
                            Some('x')
                        } else {
                            None
                        }
                    })
                    .collect();
                let args = children(node).map(|child| self.expression(child)).collect();
                self.named_value(location, "py.slice", &shape, args, EffectMask::NONE)
            }
            "pair" => {
                let args = children(node).map(|child| self.expression(child)).collect();
                self.emit(location, Spec::new(&format!("py.{}", node.kind()), args))
                    .value()
            }
            "keyword_argument" => {
                let label = node
                    .child_by_field_name("name")
                    .map(|name| self.literal_name(name));
                let value = self.field_value(node, "value");
                let args = label.into_iter().chain([value]).collect();
                self.emit(location, Spec::new("py.argument.keyword", args))
                    .value()
            }
            "list_splat"
            | "dictionary_splat"
            | "string"
            | "concatenated_string"
            | "interpolation" => {
                let args = children(node)
                    .filter(|child| {
                        !matches!(
                            child.kind(),
                            "string_start" | "string_end" | "string_content"
                        )
                    })
                    .map(|child| self.expression(child))
                    .collect();
                self.dynamic_value(
                    location,
                    &format!("py.{}", node.kind()),
                    args,
                    OriginKind::DynamicCall,
                    "unpacking or formatting may dispatch to user code",
                )
            }
            _ => self.abstract_expr(node),
        }
    }

    pub(super) fn field_value(&mut self, node: Node<'tree>, field: &str) -> ValueId {
        node.child_by_field_name(field)
            .map_or(self.unbound, |child| self.expression(child))
    }

    fn abstract_expr(&mut self, node: Node<'tree>) -> ValueId {
        let args = children(node)
            .filter(|child| !syntax_scope(child.kind()))
            .map(|child| self.expression(child))
            .collect();
        self.dynamic_value(
            span(node),
            "py.expression.opaque",
            args,
            OriginKind::DynamicCall,
            &format!("no precise lowering for Python {}", node.kind()),
        )
    }

    pub(super) fn dynamic_value(
        &mut self,
        span: Span,
        opcode: &str,
        args: Vec<ValueId>,
        kind: OriginKind,
        reason: &str,
    ) -> ValueId {
        self.emit(
            span,
            Spec::new(opcode, args)
                .effects(EffectMask::OPAQUE)
                .opaque(kind, reason),
        )
        .value()
    }

    fn literal(&mut self, node: Node<'tree>) -> ValueId {
        let text = self.source_text(node).to_owned();
        let kind = match node.kind() {
            "integer" if text.ends_with(['j', 'J']) => "builtins.complex",
            "integer" => "builtins.int",
            "float" if text.ends_with(['j', 'J']) => "builtins.complex",
            "float" => "builtins.float",
            "true" | "false" => "builtins.bool",
            "none" => "builtins.NoneType",
            "ellipsis" => "builtins.ellipsis",
            _ if text
                .split(['\'', '"'])
                .next()
                .is_some_and(|prefix| prefix.contains(['b', 'B'])) =>
            {
                "builtins.bytes"
            }
            _ => "builtins.str",
        };
        let value = self
            .emit(span(node), Spec::new("py.literal", vec![]))
            .value();
        let repr = if kind == "builtins.bool" {
            text.to_lowercase()
        } else {
            text.clone()
        };
        let expression = self.symbolic("literal", vec![], None, Some(repr), None);
        let facts = &mut self.ir.values[value as usize];
        facts.types = Knowledge::Exact(TypeSet::closed([kind]));
        facts.expr = Knowledge::Exact(expression);
        if kind == "builtins.int" {
            if let Some(decimal) = python_integer(&text) {
                facts.range = Knowledge::Exact(ValueRange {
                    repr: "bigint".into(),
                    lower: Some(decimal.clone()),
                    upper: Some(decimal),
                    finite: true,
                    may_nan: false,
                    may_neg_inf: false,
                    may_pos_inf: false,
                    may_neg_zero: false,
                });
            }
        }
        value
    }

    pub(super) fn literal_name(&mut self, node: Node<'_>) -> ValueId {
        let name = self.source_text(node).to_owned();
        self.named_value(span(node), "py.name", &name, vec![], EffectMask::NONE)
    }

    fn named_value(
        &mut self,
        span: Span,
        opcode: &str,
        name: &str,
        args: Vec<ValueId>,
        effects: EffectMask,
    ) -> ValueId {
        let value = self
            .emit(span, Spec::new(opcode, args).effects(effects))
            .value();
        let expr = self.symbolic(opcode, vec![], None, Some(name.to_owned()), None);
        self.ir.values[value as usize].expr = Knowledge::Exact(expr);
        value
    }

    fn load_name(&mut self, node: Node<'tree>) -> ValueId {
        let name = self.source_text(node).to_owned();
        let location = span(node);
        let shadowed = self
            .comprehension_locals
            .iter()
            .rev()
            .any(|locals| locals.contains(&name));
        let owner = self.units.owner(self.unit, &name);
        if shadowed || owner == Some(self.unit.id) {
            if let Some(&value) = self.state_mut().env.get(&name) {
                let writable_cell = !shadowed && self.unit.writable_cells.contains(&name);
                if !writable_cell && !self.maybe_unbound.contains(&value) {
                    return value;
                }
                let opcode = if writable_cell {
                    "py.load_cell"
                } else if self.unit.id == 0 || self.unit.node.kind() == "class_definition" {
                    "py.load_namespace_fallback"
                } else {
                    "py.load_local_checked"
                };
                return self.named_value(
                    location,
                    opcode,
                    &name,
                    vec![value],
                    EffectMask::possible(EffectMask::READ | EffectMask::RAISE),
                );
            }
        }
        let opcode = match owner {
            Some(0) => "py.load_global",
            Some(_) => "py.load_cell",
            None if self.unit.nonlocals.contains(&name) => "py.load_unbound_cell",
            None if is_builtin(&name) => "py.load_builtin",
            None => "py.load_global_or_builtin",
        };
        let value = self.named_value(
            location,
            opcode,
            &name,
            vec![],
            EffectMask::possible(EffectMask::READ | EffectMask::RAISE),
        );
        if let Some(function) = owner.and_then(|scope| {
            self.units.items[scope as usize]
                .definitions
                .get(&name)
                .copied()
        }) {
            self.bindings.insert(
                value,
                Binding::Function {
                    id: function,
                    guarded: true,
                },
            );
        } else if owner.is_none() && is_builtin(&name) && !self.unit.nonlocals.contains(&name) {
            self.bindings.insert(value, Binding::Builtin(name));
        }
        value
    }

    pub(super) fn define(&mut self, node: Node<'tree>, decorators: &[Node<'tree>]) -> ValueId {
        let decorator_values: Vec<_> = decorators
            .iter()
            .filter_map(|&node| {
                children(node)
                    .next()
                    .map(|expr| (node, self.expression(expr)))
            })
            .collect();
        let mut args = vec![];
        if let Some(params) = node.child_by_field_name("parameters") {
            let parameters: Vec<_> = children(params).collect();
            let separator = parameters
                .iter()
                .position(|node| node.kind() == "positional_separator");
            let mut kw_only = false;
            for (index, param) in parameters.into_iter().enumerate() {
                if param.kind() == "keyword_separator" {
                    kw_only = true;
                    continue;
                }
                let Some(param) = parameter(param) else {
                    continue;
                };
                if let Some(default) = param.default {
                    let label = self.literal_name(param.name);
                    let value = self.expression(default);
                    let opcode = if kw_only {
                        "py.default.keyword_only"
                    } else if separator.is_some_and(|separator| index < separator) {
                        "py.default.positional_only"
                    } else {
                        "py.default.positional"
                    };
                    args.push(
                        self.emit(span(default), Spec::new(opcode, vec![label, value]))
                            .value(),
                    );
                }
                if param.kind == "varargs" {
                    kw_only = true;
                }
            }
        }
        if let Some(bases) = node.child_by_field_name("superclasses") {
            args.extend(children(bases).map(|base| self.expression(base)));
        }
        let function = self.units.by_node.get(&node.id()).copied();
        let id = function.map_or_else(
            || self.unit.name.clone(),
            |id| format!("{}#{id}", self.units.items[id as usize].name),
        );
        let class = node.kind() == "class_definition";
        let opcode = if class {
            "py.class.define"
        } else if node.child(0).is_some_and(|child| child.kind() == "async") {
            "py.async_function.define"
        } else {
            "py.function.define"
        };
        let effects = if class {
            EffectMask::OPAQUE
        } else {
            EffectMask::certain(EffectMask::ALLOC)
        };
        let mut value = self.named_value(span(node), opcode, &id, args, effects);
        if let Some(id) = function.filter(|_| !class) {
            self.bindings
                .insert(value, Binding::Function { id, guarded: false });
        }
        for (decorator, callee) in decorator_values.into_iter().rev() {
            let emitted = self.emit(
                span(decorator),
                Spec::new("py.decorator.opaque", vec![callee, value])
                    .effects(EffectMask::OPAQUE)
                    .opaque(
                        OriginKind::DynamicCall,
                        "decorator may replace the definition",
                    ),
            );
            self.ir.calls.push(CallSite {
                inst: emitted.inst,
                targets: Knowledge::Unknown(emitted.origin.clone().expect("opaque decorator")),
            });
            value = emitted.value();
        }
        if let Some(name) = node.child_by_field_name("name") {
            self.bind_name(name, value);
        }
        value
    }

    pub(super) fn import(&mut self, node: Node<'tree>) {
        for (key, name) in crate::scope::imports(node, self.source) {
            let dep = self.dependency(&key);
            let mut spec = Spec::new("py.import", vec![])
                .effects(EffectMask::OPAQUE)
                .opaque(
                    OriginKind::ExternalModule,
                    format!("import {key} has no snapshot resolution"),
                );
            spec.deps.push(dep);
            let value = self.emit(span(node), spec).value();
            self.bindings.insert(value, Binding::Import(key));
            if let Some(name) = name {
                self.bind(&name, value, span(node));
            }
        }
    }

    fn call(&mut self, node: Node<'tree>) -> ValueId {
        let callee_node = node.child_by_field_name("function");
        let callee = callee_node.map_or(self.unbound, |callee| self.expression(callee));
        let mut args = vec![callee];
        if let Some(arguments) = node.child_by_field_name("arguments") {
            if arguments.kind() == "generator_expression" {
                args.push(self.expression(arguments));
            } else {
                args.extend(children(arguments).map(|argument| self.expression(argument)));
            }
        }
        let location = span(node);
        let binding = self.bindings.get(&callee).cloned();
        let mut spec = Spec::new("py.call", args).effects(EffectMask::OPAQUE);
        let mut guarded = false;
        spec.target = self.receivers.get(&callee).copied();
        let target = match binding {
            Some(Binding::Function {
                id,
                guarded: requires_guard,
            }) => {
                // A namespace load is sensitive to rebinding between definition and call.
                guarded = requires_guard;
                Some(CallTarget {
                    symbol: self.units.items[id as usize].name.clone(),
                    function: Some(id),
                    external_dep: None,
                })
            }
            Some(Binding::Builtin(name)) => {
                let kind = match name.as_str() {
                    "eval" | "exec" => Some((
                        OriginKind::Eval,
                        "dynamic evaluation of Python source",
                        "py.call_opaque",
                    )),
                    "getattr" | "setattr" | "delattr" | "hasattr" => Some((
                        OriginKind::DynamicAttribute,
                        "reflection can invoke descriptors or unknown attribute hooks",
                        "py.getattr_opaque",
                    )),
                    "__import__" => Some((
                        OriginKind::ExternalModule,
                        "runtime import name or import hooks",
                        "py.import_opaque",
                    )),
                    _ => None,
                };
                if let Some((kind, reason, opcode)) = kind {
                    spec.opcode = opcode;
                    spec = spec.opaque(kind, reason);
                    if kind == OriginKind::ExternalModule {
                        spec.deps.push(self.dependency("python:dynamic-import"));
                    }
                    None
                } else {
                    if matches!(name.as_str(), "list" | "dict" | "set" | "tuple") {
                        let ty = match name.as_str() {
                            "list" => "builtins.list",
                            "dict" => "builtins.dict",
                            "set" => "builtins.set",
                            _ => "builtins.tuple",
                        };
                        if name != "tuple" {
                            spec = spec.allocation(ty);
                        }
                    }
                    Some(CallTarget {
                        symbol: format!("builtins.{name}"),
                        function: None,
                        external_dep: None,
                    })
                }
            }
            Some(Binding::Import(key)) => {
                spec.opcode = "py.call_opaque";
                spec = spec.opaque(
                    OriginKind::DynamicCall,
                    format!("external callable {key} has no snapshot resolution"),
                );
                spec.deps.push(self.dependency(&key));
                None
            }
            None => {
                spec.opcode = "py.call_opaque";
                spec = spec.opaque(
                    OriginKind::DynamicCall,
                    "callable is not statically resolved",
                );
                None
            }
        };
        let value = self.emit(location.clone(), spec);
        let targets = match target {
            Some(target) if guarded => {
                let predicate = self.guard("py.binding_intact", callee);
                let assumption = Assumption {
                    id: self.ir.assumptions.len() as AssumptionId,
                    kind: AssumptionKind::Dispatch,
                    predicate,
                    span: location,
                };
                self.ir.assumptions.push(assumption.clone());
                Knowledge::Conditional(vec![target], vec![assumption])
            }
            Some(target) => Knowledge::Exact(vec![target]),
            None => Knowledge::Unknown(value.origin.clone().expect("opaque call origin")),
        };
        self.ir.calls.push(CallSite {
            inst: value.inst,
            targets,
        });
        value.value()
    }

    fn place(&mut self, target: Node<'tree>) -> Place<'tree> {
        match target.kind() {
            "identifier" => Place::Local(target),
            "attribute" => {
                let receiver = self.field_value(target, "object");
                let name = target
                    .child_by_field_name("attribute")
                    .map_or(self.unbound, |name| self.literal_name(name));
                Place::Attribute(receiver, name, span(target))
            }
            "subscript" => {
                let receiver = self.field_value(target, "value");
                let indices = fields(target, "subscript")
                    .map(|index| self.expression(index))
                    .collect();
                Place::Index(receiver, indices, span(target))
            }
            _ => Place::Pattern(target),
        }
    }

    fn load_place(&mut self, place: Place<'tree>) -> ValueId {
        match place {
            Place::Local(name) => self.load_name(name),
            Place::Attribute(receiver, name, span) => {
                let value = self.dynamic_value(
                    span,
                    "py.getattr_opaque",
                    vec![receiver, name],
                    OriginKind::DynamicAttribute,
                    "attribute may invoke a descriptor or __getattribute__",
                );
                self.receivers.insert(value, receiver);
                if let (Some(Binding::Import(module)), Some(key)) =
                    (self.bindings.get(&receiver), self.name_literal(name))
                {
                    self.bindings
                        .insert(value, Binding::Import(format!("{module}.{key}")));
                }
                value
            }
            Place::Index(receiver, indices, span) => {
                let args = [receiver].into_iter().chain(indices).collect();
                let value = self.dynamic_value(
                    span,
                    "py.subscript",
                    args,
                    OriginKind::DynamicCall,
                    "subscript may invoke __getitem__",
                );
                self.alias(receiver, value, AliasKind::May);
                value
            }
            Place::Pattern(_) => self.unbound,
        }
    }

    fn name_literal(&self, value: ValueId) -> Option<String> {
        let id = self.ir.values[value as usize].expr.value()?;
        self.ir.expressions[*id as usize].literal.clone()
    }

    fn write_place(&mut self, place: Place<'tree>, value: ValueId) {
        match place {
            Place::Local(name) => self.bind_name(name, value),
            Place::Attribute(receiver, name, at) => {
                self.write_memory(at, "py.setattr", receiver, vec![receiver, name, value])
            }
            Place::Index(receiver, indices, at) => {
                let args = [receiver]
                    .into_iter()
                    .chain(indices)
                    .chain([value])
                    .collect();
                self.write_memory(at, "py.setitem", receiver, args);
            }
            Place::Pattern(node) => {
                if matches!(
                    node.kind(),
                    "list_splat_pattern" | "splat_pattern" | "as_pattern_target"
                ) {
                    if let Some(child) = children(node).next() {
                        self.store(child, value);
                    }
                    return;
                }
                let targets: Vec<_> = children(node).collect();
                if targets.is_empty() || self.recovery.contains_key(&node.id()) {
                    return;
                }
                let mut spec = Spec::new("py.unpack", vec![value])
                    .effects(EffectMask::OPAQUE)
                    .opaque(
                        OriginKind::DynamicCall,
                        "unpacking can invoke iteration and raise",
                    );
                spec.results = targets.len();
                let unpacked = self.emit(span(node), spec);
                for (target, item) in targets.into_iter().zip(unpacked.values) {
                    self.store(target, item);
                }
            }
        }
    }

    fn write_memory(&mut self, span: Span, opcode: &str, target: ValueId, args: Vec<ValueId>) {
        let mut spec = Spec::new(opcode, args).effects(EffectMask::OPAQUE).opaque(
            OriginKind::DynamicAttribute,
            "mutation may invoke Python data model hooks",
        );
        spec.results = 0;
        spec.target = Some(target);
        self.emit(span, spec);
    }

    pub(super) fn store(&mut self, target: Node<'tree>, value: ValueId) {
        let place = self.place(target);
        self.write_place(place, value);
    }

    fn bind_name(&mut self, node: Node<'tree>, value: ValueId) {
        let name = self.source_text(node).to_owned();
        self.bind(&name, value, span(node));
    }

    fn bind(&mut self, name: &str, value: ValueId, at: Span) {
        let external = self.unit.globals.contains(name) || self.unit.nonlocals.contains(name);
        let writable_cell = self.unit.writable_cells.contains(name);
        let namespace = external
            || writable_cell
            || self.unit.id == 0
            || self.unit.node.kind() == "class_definition";
        let scoped = self
            .comprehension_locals
            .iter()
            .rev()
            .any(|locals| locals.contains(name));
        let opcode = if scoped || !namespace {
            "py.bind_local"
        } else if writable_cell || self.unit.nonlocals.contains(name) {
            "py.store_cell"
        } else if self.unit.node.kind() == "class_definition" && !external {
            "py.store_class"
        } else {
            "py.store_global"
        };
        let effects = if scoped || !namespace {
            EffectMask::NONE
        } else {
            EffectMask::certain(EffectMask::WRITE)
        };
        let bound = self.named_value(at, opcode, name, vec![value], effects);
        self.alias(value, bound, AliasKind::Must);
        self.ir.values[bound as usize].types = self.ir.values[value as usize].types.clone();
        self.ir.values[bound as usize].range = self.ir.values[value as usize].range.clone();
        if let Some(binding) = self.bindings.get(&value).cloned() {
            self.bindings.insert(bound, binding);
        }
        if let Some(&receiver) = self.receivers.get(&value) {
            self.receivers.insert(bound, receiver);
        }
        if !external || scoped {
            self.state_mut().env.insert(name.to_owned(), bound);
        }
    }

    fn alias(&mut self, left: ValueId, right: ValueId, kind: AliasKind) {
        self.ir.aliases.push(Alias {
            left: left.min(right),
            right: left.max(right),
            fact: Knowledge::Exact(kind),
        });
    }

    pub(super) fn assignment(&mut self, node: Node<'tree>) -> ValueId {
        let target = node
            .child_by_field_name("left")
            .or_else(|| node.child_by_field_name("name"));
        if node.kind() == "augmented_assignment" {
            let Some(target) = target else {
                return self.field_value(node, "right");
            };
            let place = self.place(target);
            let left = match &place {
                Place::Local(node) => Place::Local(*node),
                Place::Attribute(object, name, span) => {
                    Place::Attribute(*object, *name, span.clone())
                }
                Place::Index(object, indices, span) => {
                    Place::Index(*object, indices.clone(), span.clone())
                }
                Place::Pattern(node) => Place::Pattern(*node),
            };
            let left = self.load_place(left);
            let right = self.field_value(node, "right");
            let operator = node
                .child_by_field_name("operator")
                .map_or("unknown", |operator| operator.kind());
            let result = self.dynamic_value(
                span(node),
                &format!("py.inplace.{operator}"),
                vec![left, right],
                OriginKind::DynamicCall,
                "augmented operator may mutate or dispatch to arbitrary code",
            );
            self.write_place(place, result);
            return result;
        }
        let rhs = node
            .child_by_field_name("right")
            .or_else(|| node.child_by_field_name("value"));
        let Some(rhs) = rhs else {
            if let Some(annotation) = node.child_by_field_name("type") {
                self.literal_name(annotation);
            }
            return self.unbound;
        };
        let value = self.expression(rhs);
        if let Some(target) = target {
            self.store(target, value);
            if let Some(annotation) = node
                .child_by_field_name("type")
                .filter(|_| target.kind() == "identifier")
            {
                let name = self.source_text(target).to_owned();
                if let Some(&id) = self.state_mut().env.get(&name) {
                    self.ir.values[id as usize].declared_types =
                        Some(TypeSet::closed([self.source_text(annotation)]));
                }
            }
        }
        value
    }

    pub(super) fn remove(&mut self, node: Node<'tree>) {
        match self.place(node) {
            Place::Local(name) => {
                let symbol = self.source_text(name).to_owned();
                let old = self.load_name(name);
                let label = self.literal_name(name);
                self.effect(
                    span(name),
                    "py.delete_name",
                    vec![old, label],
                    EffectMask::possible(EffectMask::WRITE | EffectMask::RAISE),
                );
                let unbound = self.unbound;
                self.state_mut().env.insert(symbol, unbound);
            }
            Place::Attribute(receiver, name, at) => {
                self.write_memory(at, "py.delattr", receiver, vec![receiver, name])
            }
            Place::Index(receiver, indices, at) => self.write_memory(
                at,
                "py.delitem",
                receiver,
                [receiver].into_iter().chain(indices).collect(),
            ),
            Place::Pattern(pattern) => children(pattern).for_each(|target| self.remove(target)),
        }
    }

    fn generator(&mut self, node: Node<'tree>) -> ValueId {
        // Only the leftmost iterable is evaluated when the generator is constructed.
        let first = crate::scope::first_iterator(node);
        let args = first
            .into_iter()
            .flat_map(|clause| fields(clause, "right"))
            .map(|iterable| self.expression(iterable))
            .collect();
        let at = span(node);
        let iterator = if first.is_some_and(is_async_clause) {
            self.dynamic_value(
                at.clone(),
                "py.aiter",
                args,
                OriginKind::DynamicCall,
                "async iterator acquisition",
            )
        } else {
            self.iterator(at.clone(), args)
        };
        let value = self
            .emit(
                at,
                Spec::new("py.generator_expression", vec![iterator])
                    .allocation("builtins.generator"),
            )
            .value();
        if let Some(id) = self.units.by_node.get(&node.id()) {
            let expr = self.symbolic(
                "py.generator.body",
                vec![],
                None,
                Some(format!("{}#{id}", self.units.items[*id as usize].name)),
                None,
            );
            self.ir.values[value as usize].expr = Knowledge::Exact(expr);
        }
        value
    }

    pub(super) fn generator_body(&mut self, node: Node<'tree>) {
        let iterator = self.state_mut().env[ITERATOR];
        let clauses = comprehension_clauses(node);
        self.comprehension_steps(node, &clauses, None, None, Some(iterator));
    }

    fn comprehension(&mut self, node: Node<'tree>) -> ValueId {
        let kind = match node.kind() {
            "set_comprehension" => "builtins.set",
            "dictionary_comprehension" => "builtins.dict",
            _ => "builtins.list",
        };
        let result = self
            .emit(
                span(node),
                Spec::new("py.comprehension", vec![]).allocation(kind),
            )
            .value();
        let clauses = comprehension_clauses(node);
        let mut locals = vec![];
        for clause in &clauses {
            if let Some(target) = clause.child_by_field_name("left") {
                pattern_names(target, self.source, &mut locals);
            }
        }
        let locals: BTreeSet<_> = locals.into_iter().map(str::to_owned).collect();
        let saved: Vec<_> = locals
            .iter()
            .map(|name| (name.clone(), self.state_mut().env.get(name).copied()))
            .collect();
        self.comprehension_steps(node, &clauses, Some(result), Some(locals), None);
        for (name, old) in saved {
            if let Some(value) = old {
                self.state_mut().env.insert(name, value);
            } else {
                self.state_mut().env.remove(&name);
            }
        }
        result
    }

    fn comprehension_steps(
        &mut self,
        node: Node<'tree>,
        clauses: &[Node<'tree>],
        result: Option<ValueId>,
        locals: Option<BTreeSet<String>>,
        initial_iterator: Option<ValueId>,
    ) {
        let Some((clause, tail)) = clauses.split_first() else {
            let produced = self.field_value(node, "body");
            let Some(result) = result else {
                self.suspend(span(node), "py.yield", vec![produced]);
                return;
            };
            let mut spec = Spec::new("py.comprehension.insert", vec![result, produced]).effects(
                EffectMask::certain(EffectMask::WRITE)
                    .then(&EffectMask::possible(EffectMask::RAISE)),
            );
            if node.kind() != "list_comprehension" {
                spec = spec.effects(EffectMask::OPAQUE).opaque(
                    OriginKind::DynamicCall,
                    "insertion may invoke Python hashing or equality",
                );
            }
            spec.target = Some(result);
            spec.results = 0;
            self.emit(span(node), spec);
            return;
        };
        if clause.kind() == "for_in_clause" {
            let at = span(*clause);
            let asynchronous = is_async_clause(*clause);
            let iterator = initial_iterator.unwrap_or_else(|| {
                let args = fields(*clause, "right")
                    .map(|child| self.expression(child))
                    .collect();
                if asynchronous {
                    self.dynamic_value(
                        at.clone(),
                        "py.aiter",
                        args,
                        OriginKind::DynamicCall,
                        "async iterator acquisition",
                    )
                } else {
                    self.iterator(at.clone(), args)
                }
            });
            let pushed = locals.is_some();
            if let Some(locals) = locals {
                let unbound = self.unbound;
                for name in &locals {
                    self.state_mut().env.insert(name.clone(), unbound);
                }
                self.comprehension_locals.push(locals);
            }
            self.loop_region(
                at.clone(),
                |builder| builder.iter_step(at, iterator, asynchronous),
                |builder, item| {
                    if let (Some(target), Some(item)) = (clause.child_by_field_name("left"), item) {
                        builder.store(target, item);
                    }
                    builder.comprehension_steps(node, tail, result, None, None);
                },
                |_| {},
            );
            if pushed {
                self.comprehension_locals.pop();
            }
        } else if let Some(filter) = children(*clause).next() {
            let value = self.expression(filter);
            self.branch_statements(
                span(*clause),
                value,
                |builder| builder.comprehension_steps(node, tail, result, None, None),
                |_| {},
            );
        }
    }
}

fn comprehension_clauses(node: Node<'_>) -> Vec<Node<'_>> {
    children(node)
        .filter(|child| matches!(child.kind(), "for_in_clause" | "if_clause"))
        .collect()
}

fn is_async_clause(node: Node<'_>) -> bool {
    node.child(0).is_some_and(|child| child.kind() == "async")
}

fn python_integer(text: &str) -> Option<String> {
    let text = text.replace('_', "");
    let (radix, digits) = match text.get(..2).map(str::to_ascii_lowercase).as_deref() {
        Some("0x") => (16, &text[2..]),
        Some("0o") => (8, &text[2..]),
        Some("0b") => (2, &text[2..]),
        _ => (10, text.as_str()),
    };
    if radix == 10 {
        return (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())).then(
            || {
                let digits = digits.trim_start_matches('0');
                if digits.is_empty() {
                    "0".into()
                } else {
                    digits.into()
                }
            },
        );
    }
    u128::from_str_radix(digits, radix)
        .ok()
        .map(|value| value.to_string())
}

fn is_builtin(name: &str) -> bool {
    matches!(
        name,
        "abs"
            | "chr"
            | "divmod"
            | "hash"
            | "ord"
            | "pow"
            | "round"
            | "all"
            | "any"
            | "bool"
            | "bytes"
            | "dict"
            | "enumerate"
            | "eval"
            | "exec"
            | "filter"
            | "float"
            | "getattr"
            | "hasattr"
            | "setattr"
            | "delattr"
            | "int"
            | "isinstance"
            | "iter"
            | "len"
            | "list"
            | "map"
            | "max"
            | "min"
            | "next"
            | "open"
            | "print"
            | "range"
            | "repr"
            | "reversed"
            | "set"
            | "slice"
            | "sorted"
            | "str"
            | "sum"
            | "tuple"
            | "type"
            | "zip"
            | "__import__"
            | "Exception"
            | "ValueError"
            | "TypeError"
            | "RuntimeError"
            | "KeyError"
            | "StopIteration"
            | "BaseException"
    )
}
