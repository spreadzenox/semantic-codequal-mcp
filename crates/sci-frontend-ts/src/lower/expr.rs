//! Expression lowering. Unknown or host-dependent operations retain their
//! syntax position and produce conservative `UnknownOrigin` facts.
use super::*;

impl<'tree> Builder<'_, 'tree> {
    fn source_text(&self, node: Node<'_>) -> &str {
        text(node, self.source)
    }

    fn literal_at(&mut self, at: Span, atom: &str, repr: String) -> ValueId {
        let value = self.emit(at, Spec::new("js.literal", vec![])).value();
        let expr = self.symbolic("literal", vec![], None, Some(repr), None);
        let facts = &mut self.ir.values[value as usize];
        facts.types = Knowledge::Exact(TypeSet::closed([atom]));
        facts.expr = Knowledge::Exact(expr);
        value
    }

    pub(super) fn undefined(&mut self, at: Span) -> ValueId {
        self.literal_at(at, "undefined", "undefined".into())
    }

    fn named_value(
        &mut self,
        at: Span,
        opcode: &'static str,
        name: &str,
        args: Vec<ValueId>,
        effects: EffectMask,
    ) -> ValueId {
        let value = self
            .emit(at, Spec::new(opcode, args).effects(effects))
            .value();
        let expr = self.symbolic(opcode, vec![], None, Some(name.to_owned()), None);
        self.ir.values[value as usize].expr = Knowledge::Exact(expr);
        value
    }

    fn dynamic_value(
        &mut self,
        at: Span,
        opcode: &str,
        args: Vec<ValueId>,
        kind: OriginKind,
        reason: &str,
    ) -> ValueId {
        self.emit(
            at,
            Spec::new(opcode, args)
                .effects(EffectMask::OPAQUE)
                .opaque(kind, reason),
        )
        .value()
    }

    pub(super) fn opaque(
        &mut self,
        node: Node<'tree>,
        opcode: &str,
        args: Vec<ValueId>,
        kind: OriginKind,
    ) -> ValueId {
        let reason = format!("opaque JavaScript operation {opcode}");
        self.dynamic_value(span(node), opcode, args, kind, &reason)
    }

    pub(super) fn expression(&mut self, node: Node<'tree>) -> ValueId {
        if let Some(&recovered) = self.recovery.get(&node.id()) {
            for child in children(node).filter(|child| {
                !child.is_error()
                    && !child.is_missing()
                    && !syntax_scope(child.kind())
                    && !is_type_node(child.kind())
            }) {
                self.expression(child);
            }
            return recovered;
        }
        if node.is_error() || node.is_missing() {
            let reason = if node.is_missing() {
                format!("Tree-sitter MISSING {}", node.kind())
            } else {
                "Tree-sitter ERROR in JS/TS source".to_owned()
            };
            let args = children(node)
                .filter(|child| !syntax_scope(child.kind()) && !is_type_node(child.kind()))
                .map(|child| self.expression(child))
                .collect();
            return self.dynamic_value(
                span(node),
                "js.syntax.unknown",
                args,
                OriginKind::PartialParse,
                &reason,
            );
        }
        let location = span(node);
        match node.kind() {
            "identifier" | "shorthand_property_identifier" => self.load(node),
            "this" => self.load_this(location),
            "super" => self.dynamic_value(
                location,
                "js.super",
                vec![],
                OriginKind::DynamicAttribute,
                "super reference depends on the mutable prototype chain",
            ),
            "meta_property" => self.dynamic_value(
                location,
                "js.meta_property",
                vec![],
                OriginKind::ExternalModule,
                "meta property is supplied by the host module loader",
            ),
            "number" | "string" | "true" | "false" | "null" | "undefined" | "regex"
            | "string_fragment" => self.literal(node),
            "template_string" => self.template(node),
            "parenthesized_expression" => children(node)
                .find(|child| !is_type_node(child.kind()))
                .map_or(self.unbound, |child| self.expression(child)),
            "as_expression"
            | "satisfies_expression"
            | "non_null_expression"
            | "instantiation_expression"
            | "type_assertion" => children(node)
                .find(|child| !is_type_node(child.kind()) && child.kind() != "type_arguments")
                .map_or(self.unbound, |child| self.expression(child)),
            "binary_expression" => self.binary(node),
            "unary_expression" => self.unary(node),
            "update_expression" => self.update(node),
            "assignment_expression" | "augmented_assignment_expression" => self.assignment(node),
            "ternary_expression" => {
                let condition = self.field_value(node, "condition");
                let consequence = field(node, "consequence");
                let alternative = field(node, "alternative");
                self.select(
                    location,
                    condition,
                    |builder| {
                        consequence.map_or(builder.unbound, |child| builder.expression(child))
                    },
                    |builder| {
                        alternative.map_or(builder.unbound, |child| builder.expression(child))
                    },
                )
            }
            "call_expression" => self.call(node),
            "new_expression" => self.new_expression(node),
            "await_expression" => {
                let args = children(node)
                    .map(|child| self.expression(child))
                    .collect::<Vec<_>>();
                let args = if args.is_empty() {
                    vec![self.unbound]
                } else {
                    args
                };
                self.suspend(location, "js.await", args)
            }
            "yield_expression" => {
                let opcode = if token(node, "*") {
                    "js.yield_from"
                } else {
                    "js.yield"
                };
                let args = children(node)
                    .map(|child| self.expression(child))
                    .collect::<Vec<_>>();
                let args = if args.is_empty() {
                    vec![self.unbound]
                } else {
                    args
                };
                self.suspend(location, opcode, args)
            }
            "function_expression" | "generator_function" | "arrow_function" => self.function(node),
            "class_declaration" | "class" | "abstract_class_declaration" => {
                self.class_expression(node)
            }
            "object" => self.object_literal(node),
            "array" => self.array_literal(node),
            "spread_element" => {
                let inner = children(node)
                    .next()
                    .map_or(self.unbound, |child| self.expression(child));
                self.dynamic_value(
                    location,
                    "js.spread",
                    vec![inner],
                    OriginKind::DynamicCall,
                    "spread iteration may invoke user code",
                )
            }
            "member_expression" => self.member(node),
            "subscript_expression" => self.subscript(node),
            "sequence_expression" => {
                let mut last = self.unbound;
                for child in children(node) {
                    last = self.expression(child);
                }
                last
            }
            "jsx_element" | "jsx_self_closing_element" | "jsx_fragment" | "jsx_opening_element" => {
                self.jsx(node)
            }
            "template_substitution" => children(node)
                .next()
                .map_or(self.unbound, |child| self.expression(child)),
            "ERROR" => self.abstract_expr(node),
            kind if is_type_node(kind) => self.unbound,
            _ => self.abstract_expr(node),
        }
    }

    pub(super) fn field_value(&mut self, node: Node<'tree>, name: &str) -> ValueId {
        field(node, name).map_or(self.unbound, |child| self.expression(child))
    }

    fn abstract_expr(&mut self, node: Node<'tree>) -> ValueId {
        let args = children(node)
            .filter(|child| !syntax_scope(child.kind()) && !is_type_node(child.kind()))
            .map(|child| self.expression(child))
            .collect();
        let opcode = format!("js.expression.{}", node.kind());
        let reason = format!("no precise lowering for JavaScript {}", node.kind());
        self.dynamic_value(span(node), &opcode, args, OriginKind::DynamicCall, &reason)
    }

    fn literal(&mut self, node: Node<'tree>) -> ValueId {
        let location = span(node);
        let raw = self.source_text(node).to_owned();
        let kind = node.kind();
        if kind == "regex" {
            let value = self
                .emit(
                    location,
                    Spec::new("js.literal", vec![]).allocation("RegExp"),
                )
                .value();
            let expr = self.symbolic("literal", vec![], None, Some(raw), None);
            self.ir.values[value as usize].expr = Knowledge::Exact(expr);
            return value;
        }
        let atom = crate::types::literal(kind).unwrap_or("any");
        let repr = if matches!(kind, "true" | "false") {
            raw.to_lowercase()
        } else {
            raw
        };
        self.literal_at(location, atom, repr)
    }

    fn template(&mut self, node: Node<'tree>) -> ValueId {
        let location = span(node);
        let substitutions: Vec<_> = children(node)
            .filter(|child| child.kind() == "template_substitution")
            .collect();
        if substitutions.is_empty() {
            let raw = self.source_text(node).to_owned();
            return self.literal_at(location, "string", raw);
        }
        let args = substitutions
            .into_iter()
            .map(|part| {
                children(part)
                    .next()
                    .map_or(self.unbound, |child| self.expression(child))
            })
            .collect();
        let value = self
            .emit(
                location,
                Spec::new("js.template.literal", args)
                    .effects(EffectMask::OPAQUE)
                    .opaque(
                        OriginKind::DynamicCall,
                        "template substitution conversion may invoke user code",
                    ),
            )
            .value();
        value
    }

    pub(super) fn load(&mut self, node: Node<'tree>) -> ValueId {
        let name = self.source_text(node).to_owned();
        match self.lookup(node) {
            Some(value) => self.checked_load(node, value),
            None if name == "undefined" => self.undefined(span(node)),
            None => {
                let reason = format!("free variable `{name}` has no snapshot resolution");
                self.dynamic_value(
                    span(node),
                    "js.load.global",
                    vec![],
                    OriginKind::DynamicAttribute,
                    &reason,
                )
            }
        }
    }

    fn checked_load(&mut self, node: Node<'tree>, value: ValueId) -> ValueId {
        if !self.maybe_unbound.contains(&value) {
            return value;
        }
        let name = self.source_text(node).to_owned();
        let checked = self.named_value(
            span(node),
            "js.load.tdz",
            &name,
            vec![value],
            EffectMask::possible(EffectMask::READ | EffectMask::RAISE),
        );
        let old = self.ir.values[value as usize].clone();
        let facts = &mut self.ir.values[checked as usize];
        facts.declared_types = old.declared_types;
        facts.types = old.types;
        facts.range = old.range;
        self.copy_value_metadata(value, checked);
        checked
    }

    fn load_this(&mut self, at: Span) -> ValueId {
        if let Some(state) = self.state.as_ref() {
            if let Some(&value) = state.env.get("this") {
                return value;
            }
        }
        self.dynamic_value(
            at,
            "js.load.this",
            vec![],
            OriginKind::DynamicAttribute,
            "module-level `this` depends on the host binding",
        )
    }

    pub(super) fn lookup(&mut self, node: Node<'tree>) -> Option<ValueId> {
        let name = self.source_text(node).to_owned();
        let (scope, decl) = self.units.resolve(node, &name)?;
        let decl = decl.clone();
        let key = key(scope, &name);
        if let Some(state) = self.state.as_ref() {
            if let Some(&value) = state.env.get(&key) {
                return Some(value);
            }
        }
        match decl {
            Decl::Import(module, member) => Some(self.import(node, &module, &member)),
            Decl::Function(function) => Some(self.function_inner(function, Some(node))),
            Decl::Class(class) => Some(self.class_reference(node, &class)),
            Decl::Var | Decl::Lexical | Decl::Param => {
                let reason =
                    format!("captured or module binding `{name}` has no intra-procedural value");
                Some(self.dynamic_value(
                    span(node),
                    "js.load.closure",
                    vec![],
                    OriginKind::DynamicAttribute,
                    &reason,
                ))
            }
        }
    }

    pub(super) fn class_reference(&mut self, node: Node<'tree>, class: &str) -> ValueId {
        let reason = format!("class binding `{class}` is not dominated or may be reassigned");
        self.dynamic_value(
            span(node),
            "js.class.reference",
            vec![],
            OriginKind::DynamicAttribute,
            &reason,
        )
    }

    pub(super) fn function(&mut self, node: Node<'tree>) -> ValueId {
        self.function_inner(node, None)
    }

    fn function_inner(&mut self, node: Node<'tree>, reference: Option<Node<'tree>>) -> ValueId {
        let id = self.units.ids.get(&node.id()).copied();
        let name = id.map_or_else(
            || {
                field(node, "name")
                    .map(|name| self.source_text(name).to_owned())
                    .unwrap_or_else(|| "<anonymous>".into())
            },
            |id| self.units.items[id as usize].name.clone(),
        );
        let opcode = if token(node, "async") {
            "js.async_function.define"
        } else if token(node, "*") {
            "js.generator_function.define"
        } else {
            "js.function.define"
        };
        // A captured function's declaration identifies the dispatch target, but
        // only its reference belongs to the current function's source span.
        let site = reference.unwrap_or(node);
        let value = self
            .emit(span(site), Spec::new(opcode, vec![]).allocation("Function"))
            .value();
        let expr = self.symbolic("function", vec![], None, Some(name), None);
        self.ir.values[value as usize].expr = Knowledge::Exact(expr);
        if let Some(id) = id {
            self.bindings.insert(
                value,
                Binding::Function {
                    id,
                    guarded: reference.is_some(),
                },
            );
        }
        value
    }

    pub(super) fn import(&mut self, node: Node<'tree>, module: &str, member: &str) -> ValueId {
        let dep = self.dependency(module);
        let mut spec = Spec::new("js.import", vec![])
            .effects(EffectMask::OPAQUE)
            .opaque(
                OriginKind::ExternalModule,
                format!("import {module} has no snapshot resolution"),
            );
        spec.deps.push(dep);
        let emitted = self.emit(span(node), spec);
        let value = emitted.value();
        self.bindings
            .insert(value, Binding::Import(module.to_owned(), member.to_owned()));
        value
    }

    pub(super) fn annotate(&mut self, value: ValueId, decl: Node<'tree>) {
        let Some(ty) = crate::types::annotation(decl, self.source) else {
            return;
        };
        let facts = &mut self.ir.values[value as usize];
        facts.declared_types = Some(ty.clone());
        if matches!(
            facts.types,
            Knowledge::Approx(_) | Knowledge::Conditional(..)
        ) {
            facts.types = Knowledge::Approx(ty);
        }
    }

    pub(super) fn annotate_target(&mut self, target: Node<'tree>, decl: Node<'tree>) {
        if matches!(
            target.kind(),
            "identifier" | "type_identifier" | "shorthand_property_identifier_pattern"
        ) {
            if let Some(bound) = self.lookup(target) {
                self.annotate(bound, decl);
            }
            return;
        }
        for child in children(target) {
            match child.kind() {
                "pair_pattern" => {
                    if let Some(value) = field(child, "value") {
                        self.annotate_target(value, decl);
                    }
                }
                "property_identifier" => {}
                "assignment_pattern" | "object_assignment_pattern" => {
                    if let Some(left) = field(child, "left") {
                        self.annotate_target(left, decl);
                    }
                }
                "rest_pattern" => {
                    if let Some(item) = children(child).next() {
                        self.annotate_target(item, decl);
                    }
                }
                _ => self.annotate_target(child, decl),
            }
        }
    }

    pub(super) fn default_value(&mut self, value: ValueId, node: Option<Node<'tree>>) -> ValueId {
        let Some(node) = node else {
            return value;
        };
        let location = span(node);
        let test = self
            .emit(
                location.clone(),
                Spec::new("js.test.undefined", vec![value]),
            )
            .value();
        self.ir.values[test as usize].types = Knowledge::Exact(TypeSet::closed(["bool"]));
        self.select(
            location,
            test,
            |builder| builder.expression(node),
            |_| value,
        )
    }

    pub(super) fn narrow(&mut self, node: Node<'tree>, positive: bool) {
        let Some((target, ty, is_positive)) = crate::types::test(node, self.source, positive)
        else {
            return;
        };
        let target = unwrap_parens(target);
        if !matches!(
            target.kind(),
            "identifier" | "shorthand_property_identifier"
        ) {
            return;
        }
        let name = self.source_text(target).to_owned();
        let Some((scope, _)) = self.units.resolve(target, &name) else {
            return;
        };
        let key = key(scope, &name);
        let Some(old) = self
            .state
            .as_ref()
            .and_then(|state| state.env.get(&key))
            .copied()
        else {
            return;
        };
        let Some(types) = narrow_types(&self.ir.values[old as usize].types, ty, is_positive) else {
            return;
        };
        let narrowed = self
            .emit(span(target), Spec::new("js.narrow", vec![old]))
            .value();
        self.inherit_facts(old, narrowed);
        self.ir.values[narrowed as usize].types = types;
        self.copy_value_metadata(old, narrowed);
        if let Some(state) = self.state.as_mut() {
            state.env.insert(key, narrowed);
        }
    }

    fn place_read(&mut self, node: Node<'tree>) -> ValueId {
        match node.kind() {
            "identifier" | "shorthand_property_identifier" | "type_identifier" => self.load(node),
            "parenthesized_expression" => children(node)
                .next()
                .map_or(self.unbound, |child| self.place_read(child)),
            "member_expression" | "subscript_expression" => self.expression(node),
            _ => self.expression(node),
        }
    }

    pub(super) fn store(&mut self, target: Node<'tree>, value: ValueId) {
        match target.kind() {
            "identifier" | "type_identifier" | "shorthand_property_identifier_pattern" => {
                self.bind_name(target, value)
            }
            "parenthesized_expression" => {
                if let Some(child) = children(target).next() {
                    self.store(child, value);
                }
            }
            "assignment_pattern" | "object_assignment_pattern" => {
                let default = field(target, "right").or_else(|| field(target, "value"));
                let input = self.default_value(value, default);
                if let Some(left) = field(target, "left") {
                    self.store(left, input);
                }
            }
            "object_pattern" | "array_pattern" => self.destructure(target, value),
            "rest_pattern" => {
                if let Some(child) = children(target).next() {
                    self.store(child, value);
                }
            }
            "pair_pattern" => {
                if let Some(child) = field(target, "value") {
                    self.store(child, value);
                }
            }
            "member_expression" => self.write_member(target, value),
            "subscript_expression" => self.write_subscript(target, value),
            _ => {
                let _ = self.expression(target);
            }
        }
    }

    fn destructure(&mut self, pattern: Node<'tree>, value: ValueId) {
        let parts: Vec<_> = children(pattern).collect();
        if parts.is_empty() {
            return;
        }
        let mut spec = Spec::new("js.destructure", vec![value])
            .effects(EffectMask::OPAQUE)
            .opaque(
                OriginKind::DynamicCall,
                "destructuring may invoke iteration and property getters",
            );
        spec.results = parts.len();
        let unpacked = self.emit(span(pattern), spec);
        for (part, item) in parts.into_iter().zip(unpacked.values.iter().copied()) {
            self.store_part(part, item);
        }
    }

    fn store_part(&mut self, part: Node<'tree>, item: ValueId) {
        match part.kind() {
            "pair_pattern" => {
                if let Some(value) = field(part, "value") {
                    self.store(value, item);
                }
            }
            "shorthand_property_identifier_pattern" => self.bind_name(part, item),
            "object_assignment_pattern" | "assignment_pattern" => {
                let default = field(part, "right").or_else(|| field(part, "value"));
                let input = self.default_value(item, default);
                if let Some(left) = field(part, "left") {
                    self.store(left, input);
                }
            }
            "rest_pattern" => {
                if let Some(child) = children(part).next() {
                    self.store(child, item);
                }
            }
            _ => self.store(part, item),
        }
    }

    fn bind_name(&mut self, node: Node<'tree>, value: ValueId) {
        let name = self.source_text(node).to_owned();
        let scope = self.units.resolve(node, &name).map(|(scope, _)| scope);
        let mut env_key = None;
        if let Some(scope) = scope {
            let candidate = key(scope, &name);
            if self
                .state
                .as_ref()
                .is_some_and(|state| state.env.contains_key(&candidate))
            {
                env_key = Some(candidate);
            }
        }
        if let Some(env_key) = env_key {
            let bound = self.named_value(
                span(node),
                "js.bind.local",
                &name,
                vec![value],
                EffectMask::NONE,
            );
            self.inherit_facts(value, bound);
            self.copy_value_metadata(value, bound);
            if let Some(state) = self.state.as_mut() {
                state.env.insert(env_key, bound);
            }
            return;
        }
        let (opcode, reason) = if scope.is_some() {
            (
                "js.store.closure",
                format!(
                    "assignment to captured or namespace binding `{name}` may mutate outer state"
                ),
            )
        } else {
            (
                "js.store.global",
                format!("assignment to unresolved binding `{name}` may write a global"),
            )
        };
        let mut spec = Spec::new(opcode, vec![value])
            .effects(EffectMask::OPAQUE)
            .opaque(OriginKind::DynamicAttribute, reason);
        spec.results = 0;
        self.emit(span(node), spec);
    }

    fn copy_value_metadata(&mut self, from: ValueId, to: ValueId) {
        if let Some(binding) = self.bindings.get(&from).cloned() {
            self.bindings.insert(to, binding);
        }
        if let Some(&receiver) = self.receivers.get(&from) {
            self.receivers.insert(to, receiver);
        }
    }

    fn inherit_facts(&mut self, from: ValueId, to: ValueId) {
        let old = self.ir.values[from as usize].clone();
        let facts = &mut self.ir.values[to as usize];
        facts.declared_types = old.declared_types;
        facts.types = old.types;
        facts.range = old.range;
        facts.expr = old.expr;
    }

    fn set_type(&mut self, value: ValueId, types: Knowledge<TypeSet>) {
        self.ir.values[value as usize].types = types;
    }

    fn binding_guard(&mut self, value: ValueId) -> ConstraintId {
        let binding = self.symbolic("value", vec![], Some(value), None, None);
        let predicate = self.symbolic("py.binding_intact", vec![binding], None, None, None);
        let id = self.ir.constraints.len() as ConstraintId;
        self.ir.constraints.push(Constraint { id, predicate });
        id
    }

    fn exact_primitive(&self, value: ValueId) -> bool {
        match &self.ir.values[value as usize].types {
            Knowledge::Exact(types) if !types.open => types.atoms.iter().all(|atom| {
                matches!(
                    atom.as_str(),
                    "number" | "string" | "boolean" | "null" | "undefined" | "bigint" | "symbol"
                )
            }),
            _ => false,
        }
    }

    fn exact_atom(&self, value: ValueId, atom: &str) -> bool {
        match &self.ir.values[value as usize].types {
            Knowledge::Exact(types) if !types.open => {
                types.atoms.len() == 1 && types.atoms[0] == atom
            }
            _ => false,
        }
    }

    fn binary(&mut self, node: Node<'tree>) -> ValueId {
        let location = span(node);
        let operator = field(node, "operator")
            .map(|operator| self.source_text(operator).to_owned())
            .unwrap_or_default();
        let left_node = field(node, "left");
        let right_node = field(node, "right");
        match operator.as_str() {
            "&&" => {
                let left = left_node.map_or(self.unbound, |child| self.expression(child));
                self.select(
                    location,
                    left,
                    |builder| right_node.map_or(builder.unbound, |child| builder.expression(child)),
                    |_| left,
                )
            }
            "||" => {
                let left = left_node.map_or(self.unbound, |child| self.expression(child));
                self.select(
                    location,
                    left,
                    |_| left,
                    |builder| right_node.map_or(builder.unbound, |child| builder.expression(child)),
                )
            }
            "??" => {
                let left = left_node.map_or(self.unbound, |child| self.expression(child));
                let test = self
                    .emit(location.clone(), Spec::new("js.nullish", vec![left]))
                    .value();
                self.set_type(test, Knowledge::Exact(TypeSet::closed(["bool"])));
                self.select(
                    location,
                    test,
                    |builder| right_node.map_or(builder.unbound, |child| builder.expression(child)),
                    |_| left,
                )
            }
            _ => {
                let left = left_node.map_or(self.unbound, |child| self.expression(child));
                let right = right_node.map_or(self.unbound, |child| self.expression(child));
                self.binary_values(location, &operator, left, right)
            }
        }
    }

    fn binary_values(
        &mut self,
        at: Span,
        operator: &str,
        left: ValueId,
        right: ValueId,
    ) -> ValueId {
        let opcode = format!("js.binary.{operator}");
        let strict = matches!(operator, "===" | "!==");
        let comparison = matches!(
            operator,
            "==" | "!=" | "<" | "<=" | ">" | ">=" | "===" | "!=="
        );
        let primitive = self.exact_primitive(left) && self.exact_primitive(right);
        if matches!(operator, "instanceof" | "in") || (!strict && !primitive) {
            let reason = if matches!(operator, "instanceof" | "in") {
                format!("`{operator}` may invoke Symbol.hasInstance or proxy traps")
            } else {
                format!("`{operator}` may invoke coercion hooks on non-primitive values")
            };
            return self.dynamic_value(
                at,
                &opcode,
                vec![left, right],
                OriginKind::DynamicCall,
                &reason,
            );
        }
        let value = self.emit(at, Spec::new(&opcode, vec![left, right])).value();
        let types = if comparison {
            Knowledge::Exact(TypeSet::closed(["bool"]))
        } else if operator == "+"
            && (self.exact_atom(left, "string") || self.exact_atom(right, "string"))
        {
            Knowledge::Exact(TypeSet::closed(["string"]))
        } else if self.exact_atom(left, "number") && self.exact_atom(right, "number") {
            Knowledge::Exact(TypeSet::closed(["number"]))
        } else {
            Knowledge::Approx(TypeSet::closed(["number"]))
        };
        self.set_type(value, types);
        value
    }

    fn unary(&mut self, node: Node<'tree>) -> ValueId {
        let location = span(node);
        let operator = field(node, "operator")
            .map(|operator| self.source_text(operator).to_owned())
            .unwrap_or_default();
        let argument_node = field(node, "argument");
        match operator.as_str() {
            "typeof" => {
                let argument = argument_node.map_or(self.unbound, |child| self.expression(child));
                let value = self
                    .emit(location, Spec::new("js.typeof", vec![argument]))
                    .value();
                self.set_type(value, Knowledge::Exact(TypeSet::closed(["string"])));
                value
            }
            "void" => {
                if let Some(argument) = argument_node {
                    self.expression(argument);
                }
                self.undefined(location)
            }
            "!" => {
                let argument = argument_node.map_or(self.unbound, |child| self.expression(child));
                let value = self
                    .emit(location, Spec::new("js.unary.!", vec![argument]))
                    .value();
                self.set_type(value, Knowledge::Exact(TypeSet::closed(["bool"])));
                value
            }
            "delete" => {
                if let Some(argument) = argument_node {
                    match argument.kind() {
                        "member_expression" => {
                            let _ = self.member(argument);
                        }
                        "subscript_expression" => {
                            let _ = self.subscript(argument);
                        }
                        _ => {
                            let _ = self.expression(argument);
                        }
                    }
                }
                self.dynamic_value(
                    location,
                    "js.delete",
                    vec![],
                    OriginKind::DynamicAttribute,
                    "delete may invoke proxy traps or mutate descriptors",
                )
            }
            "-" | "+" | "~" => {
                let argument = argument_node.map_or(self.unbound, |child| self.expression(child));
                if self.exact_primitive(argument) {
                    let opcode = format!("js.unary.{operator}");
                    let value = self
                        .emit(location, Spec::new(&opcode, vec![argument]))
                        .value();
                    let types = if self.exact_atom(argument, "number") {
                        Knowledge::Exact(TypeSet::closed(["number"]))
                    } else {
                        Knowledge::Approx(TypeSet::closed(["number"]))
                    };
                    self.set_type(value, types);
                    value
                } else {
                    let opcode = format!("js.unary.{operator}");
                    self.dynamic_value(
                        location,
                        &opcode,
                        vec![argument],
                        OriginKind::DynamicCall,
                        "unary numeric coercion may invoke valueOf or Symbol.toPrimitive",
                    )
                }
            }
            _ => {
                let argument = argument_node.map_or(self.unbound, |child| self.expression(child));
                let opcode = format!("js.unary.{operator}");
                self.dynamic_value(
                    location,
                    &opcode,
                    vec![argument],
                    OriginKind::DynamicCall,
                    "unary operator may invoke user code",
                )
            }
        }
    }

    fn update(&mut self, node: Node<'tree>) -> ValueId {
        let location = span(node);
        let operator = field(node, "operator")
            .map(|operator| self.source_text(operator).to_owned())
            .unwrap_or_else(|| "++".into());
        let argument = field(node, "argument");
        let old = argument.map_or(self.unbound, |child| self.place_read(child));
        let one = self.literal_at(location.clone(), "number", "1".into());
        let binary = if operator == "++" { "+" } else { "-" };
        let next = self.binary_values(location.clone(), binary, old, one);
        if let Some(argument) = argument {
            self.store(argument, next);
        }
        let prefix = field(node, "operator")
            .zip(argument)
            .is_some_and(|(operator, argument)| operator.start_byte() < argument.start_byte());
        if prefix {
            next
        } else {
            old
        }
    }

    fn assignment(&mut self, node: Node<'tree>) -> ValueId {
        let location = span(node);
        let left = field(node, "left");
        let right = field(node, "right");
        let operator = field(node, "operator")
            .map(|operator| self.source_text(operator).to_owned())
            .unwrap_or_else(|| "=".into());
        match operator.as_str() {
            "=" => {
                let value = right.map_or(self.unbound, |child| self.expression(child));
                if let Some(left) = left {
                    self.store(left, value);
                }
                value
            }
            "&&=" | "||=" | "??=" => {
                let Some(left) = left else {
                    return right.map_or(self.unbound, |child| self.expression(child));
                };
                let old = self.place_read(left);
                match operator.as_str() {
                    "&&=" => self.select(
                        location,
                        old,
                        |builder| {
                            let value =
                                right.map_or(builder.unbound, |child| builder.expression(child));
                            builder.store(left, value);
                            value
                        },
                        |_| old,
                    ),
                    "||=" => self.select(
                        location,
                        old,
                        |_| old,
                        |builder| {
                            let value =
                                right.map_or(builder.unbound, |child| builder.expression(child));
                            builder.store(left, value);
                            value
                        },
                    ),
                    _ => {
                        let test = self
                            .emit(location.clone(), Spec::new("js.nullish", vec![old]))
                            .value();
                        self.set_type(test, Knowledge::Exact(TypeSet::closed(["bool"])));
                        self.select(
                            location,
                            test,
                            |builder| {
                                let value = right
                                    .map_or(builder.unbound, |child| builder.expression(child));
                                builder.store(left, value);
                                value
                            },
                            |_| old,
                        )
                    }
                }
            }
            _ => {
                let Some(left) = left else {
                    return right.map_or(self.unbound, |child| self.expression(child));
                };
                let old = self.place_read(left);
                let right = right.map_or(self.unbound, |child| self.expression(child));
                let binary = operator.strip_suffix('=').unwrap_or(&operator).to_owned();
                let value = self.binary_values(location, &binary, old, right);
                self.store(left, value);
                value
            }
        }
    }

    fn object_literal(&mut self, node: Node<'tree>) -> ValueId {
        let mut args = vec![];
        for child in children(node) {
            match child.kind() {
                "pair" => {
                    if let Some(key) = field(child, "key") {
                        if key.kind() == "computed_property_name" {
                            for expression in children(key) {
                                args.push(self.expression(expression));
                            }
                        }
                    }
                    if let Some(value) = field(child, "value") {
                        args.push(self.expression(value));
                    }
                }
                "shorthand_property_identifier" => {
                    let value = self.load(child);
                    args.push(value);
                }
                "spread_element" | "method_definition" | "computed_property_name" => {
                    args.push(self.expression(child));
                }
                _ => {}
            }
        }
        self.emit(
            span(node),
            Spec::new("js.object", args).allocation("Object"),
        )
        .value()
    }

    fn array_literal(&mut self, node: Node<'tree>) -> ValueId {
        let args = children(node).map(|child| self.expression(child)).collect();
        self.emit(span(node), Spec::new("js.array", args).allocation("Array"))
            .value()
    }

    fn member(&mut self, node: Node<'tree>) -> ValueId {
        let location = span(node);
        let object_node = field(node, "object");
        let property_node = field(node, "property");
        if is_optional(node) {
            let object = object_node.map_or(self.unbound, |child| self.expression(child));
            let test = self
                .emit(location.clone(), Spec::new("js.nullish", vec![object]))
                .value();
            self.set_type(test, Knowledge::Exact(TypeSet::closed(["bool"])));
            return self.select(
                location.clone(),
                test,
                |builder| builder.undefined(location.clone()),
                |builder| builder.load_member_after(object, property_node, location.clone()),
            );
        }
        let object = object_node.map_or(self.unbound, |child| self.expression(child));
        self.load_member_after(object, property_node, location)
    }

    fn load_member_after(
        &mut self,
        object: ValueId,
        property: Option<Node<'tree>>,
        location: Span,
    ) -> ValueId {
        let property_name = property.map(|node| self.source_text(node).to_owned());
        let key_span = property.map_or_else(|| location.clone(), span);
        let key = self.literal_at(
            key_span,
            "string",
            property_name.clone().unwrap_or_else(|| "<unknown>".into()),
        );
        let value = self
            .emit(
                location,
                Spec::new("js.getattr", vec![object, key])
                    .effects(EffectMask::OPAQUE)
                    .opaque(
                        OriginKind::DynamicAttribute,
                        "property access may invoke getters, descriptors or proxy traps",
                    ),
            )
            .value();
        self.receivers.insert(value, object);
        if let Some(name) = property_name {
            if let Some(Binding::Import(module, member)) = self.bindings.get(&object).cloned() {
                let next = if member == "*" {
                    name
                } else {
                    format!("{member}.{name}")
                };
                self.bindings.insert(value, Binding::Import(module, next));
            }
        }
        value
    }

    fn subscript(&mut self, node: Node<'tree>) -> ValueId {
        let location = span(node);
        let object_node = field(node, "object");
        let index_node = field(node, "index");
        if is_optional(node) {
            let object = object_node.map_or(self.unbound, |child| self.expression(child));
            let test = self
                .emit(location.clone(), Spec::new("js.nullish", vec![object]))
                .value();
            self.set_type(test, Knowledge::Exact(TypeSet::closed(["bool"])));
            return self.select(
                location.clone(),
                test,
                |builder| builder.undefined(location.clone()),
                |builder| builder.load_subscript_after(object, index_node, location.clone()),
            );
        }
        let object = object_node.map_or(self.unbound, |child| self.expression(child));
        self.load_subscript_after(object, index_node, location)
    }

    fn load_subscript_after(
        &mut self,
        object: ValueId,
        index: Option<Node<'tree>>,
        location: Span,
    ) -> ValueId {
        let index = index.map_or(self.unbound, |child| self.expression(child));
        let value = self
            .emit(
                location,
                Spec::new("js.subscript", vec![object, index])
                    .effects(EffectMask::OPAQUE)
                    .opaque(
                        OriginKind::DynamicAttribute,
                        "computed property access may invoke getters or proxy traps",
                    ),
            )
            .value();
        self.receivers.insert(value, object);
        value
    }

    fn arguments(&mut self, arguments: Option<Node<'tree>>) -> Vec<ValueId> {
        arguments.map_or_else(Vec::new, |arguments| {
            children(arguments)
                .map(|argument| self.expression(argument))
                .collect()
        })
    }

    fn call(&mut self, node: Node<'tree>) -> ValueId {
        let location = span(node);
        let callee_node = field(node, "function");
        let arguments_node = field(node, "arguments");
        if let Some(callee) = callee_node {
            if callee.kind() == "import" && !token(node, "?.") {
                return self.dynamic_import(node, arguments_node, location);
            }
            if callee.kind() == "identifier"
                && !token(node, "?.")
                && self
                    .units
                    .resolve(callee, self.source_text(callee))
                    .is_none()
            {
                let name = self.source_text(callee).to_owned();
                match name.as_str() {
                    "require" => return self.require_call(node, arguments_node, location),
                    "eval" | "Function" | "Proxy" => {
                        return self.special_call(&name, node, arguments_node, location)
                    }
                    _ => {}
                }
            }
        }
        if token(node, "?.") {
            let callee = callee_node.map_or(self.unbound, |child| self.expression(child));
            let test = self
                .emit(location.clone(), Spec::new("js.nullish", vec![callee]))
                .value();
            self.set_type(test, Knowledge::Exact(TypeSet::closed(["bool"])));
            return self.select(
                location.clone(),
                test,
                |builder| builder.undefined(location.clone()),
                |builder| builder.call_with_callee(callee, arguments_node, location.clone()),
            );
        }
        let callee = callee_node.map_or(self.unbound, |child| self.expression(child));
        self.call_with_callee(callee, arguments_node, location)
    }

    fn call_with_callee(
        &mut self,
        callee: ValueId,
        arguments_node: Option<Node<'tree>>,
        location: Span,
    ) -> ValueId {
        let mut args = vec![callee];
        args.extend(self.arguments(arguments_node));
        let binding = self.bindings.get(&callee).cloned();
        let receiver = self.receivers.get(&callee).copied();
        let mut spec = Spec::new("js.call", args).effects(EffectMask::OPAQUE);
        spec.target = receiver;
        let mut target = None;
        let mut guarded = false;
        match binding {
            Some(Binding::Function { id, guarded: g }) => {
                guarded = g;
                target = Some(CallTarget {
                    symbol: self.units.items[id as usize].name.clone(),
                    function: Some(id),
                    external_dep: None,
                });
            }
            Some(Binding::Import(module, member)) => {
                let dep = self.dependency(&module);
                spec.opcode = "js.call_opaque";
                spec = spec
                    .opaque(
                        OriginKind::DynamicCall,
                        format!("external callable {module}.{member} has no snapshot resolution"),
                    )
                    .with_dep(dep);
            }
            _ => {
                spec.opcode = "js.call_opaque";
                spec = spec.opaque(
                    OriginKind::DynamicCall,
                    "callable is not statically resolved",
                );
            }
        }
        let emitted = self.emit(location.clone(), spec);
        let targets = match target {
            Some(target) if guarded => {
                let predicate = self.binding_guard(callee);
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
            None => Knowledge::Unknown(emitted.origin.clone().expect("opaque call origin")),
        };
        self.ir.calls.push(CallSite {
            inst: emitted.inst,
            targets,
        });
        emitted.value()
    }

    fn special_call(
        &mut self,
        name: &str,
        node: Node<'tree>,
        arguments_node: Option<Node<'tree>>,
        location: Span,
    ) -> ValueId {
        let args = self.arguments(arguments_node);
        let (opcode, kind, reason) = match name {
            "eval" => (
                "js.call.eval",
                OriginKind::Eval,
                "eval can execute dynamically constructed source",
            ),
            "Function" => (
                "js.call.function_ctor",
                OriginKind::Eval,
                "Function constructor compiles dynamic source",
            ),
            _ => (
                "js.call.proxy",
                OriginKind::DynamicCall,
                "Proxy wrapper can observe and rewrite property operations",
            ),
        };
        let mut spec = Spec::new(opcode, args)
            .effects(EffectMask::OPAQUE)
            .opaque(kind, reason);
        if name == "Function" {
            spec = spec.with_dep(self.dependency("javascript:function-constructor"));
        }
        let emitted = self.emit(span(node), spec);
        self.ir.calls.push(CallSite {
            inst: emitted.inst,
            targets: Knowledge::Unknown(emitted.origin.clone().expect("opaque special call")),
        });
        let _ = location;
        emitted.value()
    }

    fn require_call(
        &mut self,
        _node: Node<'tree>,
        arguments_node: Option<Node<'tree>>,
        location: Span,
    ) -> ValueId {
        let module = arguments_node
            .and_then(|arguments| children(arguments).next())
            .and_then(|argument| static_string(argument, self.source));
        let key = module.clone().unwrap_or_else(|| "cjs:dynamic".into());
        let dep = self.dependency(&key);
        let arguments = self.arguments(arguments_node);
        let mut spec = Spec::new("js.require", arguments)
            .effects(EffectMask::OPAQUE)
            .opaque(
                OriginKind::ExternalModule,
                format!("CommonJS require {key} has no snapshot resolution"),
            );
        spec.deps.push(dep);
        let emitted = self.emit(location, spec);
        let value = emitted.value();
        if let Some(module) = module {
            self.bindings
                .insert(value, Binding::Import(module, "*".into()));
        }
        self.ir.calls.push(CallSite {
            inst: emitted.inst,
            targets: Knowledge::Unknown(emitted.origin.clone().expect("opaque require")),
        });
        value
    }

    fn dynamic_import(
        &mut self,
        _node: Node<'tree>,
        arguments_node: Option<Node<'tree>>,
        location: Span,
    ) -> ValueId {
        let module = arguments_node
            .and_then(|arguments| children(arguments).next())
            .and_then(|argument| static_string(argument, self.source));
        let key = module
            .clone()
            .unwrap_or_else(|| "esm:dynamic-import".into());
        let dep = self.dependency(&key);
        let args = self.arguments(arguments_node);
        let mut spec = Spec::new("js.dynamic_import", args)
            .effects(EffectMask::OPAQUE)
            .opaque(
                OriginKind::ExternalModule,
                format!("dynamic import {key} has no snapshot resolution"),
            );
        spec.deps.push(dep);
        let emitted = self.emit(location, spec);
        self.ir.calls.push(CallSite {
            inst: emitted.inst,
            targets: Knowledge::Unknown(emitted.origin.clone().expect("opaque dynamic import")),
        });
        emitted.value()
    }

    fn new_expression(&mut self, node: Node<'tree>) -> ValueId {
        let location = span(node);
        let constructor_node = field(node, "constructor");
        let arguments_node = field(node, "arguments");
        let is_proxy = constructor_node.is_some_and(|constructor| {
            constructor.kind() == "identifier"
                && self.source_text(constructor) == "Proxy"
                && self.units.resolve(constructor, "Proxy").is_none()
        });
        let is_function_ctor = constructor_node.is_some_and(|constructor| {
            constructor.kind() == "identifier"
                && self.source_text(constructor) == "Function"
                && self.units.resolve(constructor, "Function").is_none()
        });
        let constructor = constructor_node.map_or(self.unbound, |child| self.expression(child));
        let mut args = vec![constructor];
        args.extend(self.arguments(arguments_node));
        let binding = self.bindings.get(&constructor).cloned();
        let receiver = self.receivers.get(&constructor).copied();
        let mut spec = Spec::new("js.new", args).effects(EffectMask::OPAQUE);
        spec.target = receiver;
        let mut target = None;
        let mut guarded = false;
        if is_proxy {
            spec.opcode = "js.new.proxy";
            spec = spec.opaque(
                OriginKind::DynamicCall,
                "Proxy construction creates an observable trapping wrapper",
            );
        } else if is_function_ctor {
            spec.opcode = "js.new.function_ctor";
            spec = spec
                .opaque(
                    OriginKind::Eval,
                    "Function constructor compiles dynamically constructed source",
                )
                .with_dep(self.dependency("javascript:function-constructor"));
        } else {
            match binding {
                Some(Binding::Function { id, guarded: g }) => {
                    guarded = g;
                    target = Some(CallTarget {
                        symbol: self.units.items[id as usize].name.clone(),
                        function: Some(id),
                        external_dep: None,
                    });
                }
                Some(Binding::Class(name)) => {
                    target = Some(CallTarget {
                        symbol: name,
                        function: None,
                        external_dep: None,
                    });
                }
                _ => {
                    spec.opcode = "js.new";
                    spec = spec.opaque(
                        OriginKind::DynamicCall,
                        "constructor is not statically resolved",
                    );
                }
            }
        }
        let emitted = self.emit(location.clone(), spec);
        let value = emitted.value();
        if !is_proxy && !is_function_ctor {
            if let Some(name) = constructor_node.and_then(|node| self.constructor_name(node)) {
                self.ir.values[value as usize].types = crate::types::hint(&name);
            }
        }
        let targets = match target {
            Some(target) if guarded => {
                let predicate = self.binding_guard(constructor);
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
            None => Knowledge::Unknown(emitted.origin.clone().expect("opaque new origin")),
        };
        self.ir.calls.push(CallSite {
            inst: emitted.inst,
            targets,
        });
        value
    }

    fn constructor_name(&self, node: Node<'tree>) -> Option<String> {
        let node = unwrap_parens(node);
        let name = match node.kind() {
            "identifier" | "type_identifier" => self.source_text(node).to_owned(),
            "member_expression" => {
                field(node, "property").map(|property| self.source_text(property).to_owned())?
            }
            _ => return None,
        };
        let mut chars = name.chars();
        let first = chars.next()?;
        (first.is_ascii_alphabetic() || first == '_' || first == '$').then_some(name)
    }

    fn class_expression(&mut self, node: Node<'tree>) -> ValueId {
        let name_node = field(node, "name");
        let name = name_node
            .map(|name| self.source_text(name).to_owned())
            .unwrap_or_else(|| "<anonymous class>".into());
        let mut args = vec![];
        if let Some(heritage) = children(node).find(|child| child.kind() == "class_heritage") {
            for clause in children(heritage) {
                if let Some(value) = field(clause, "value") {
                    args.push(self.expression(value));
                }
            }
        }
        if let Some(body) = field(node, "body") {
            for child in children(body) {
                match child.kind() {
                    "class_static_block" => {
                        if let Some(block) = field(child, "body") {
                            self.statement(block);
                        }
                    }
                    "public_field_definition" if token(child, "static") => {
                        if let Some(value) = field(child, "value") {
                            let _ = self.expression(value);
                        }
                    }
                    "method_definition" => {
                        if let Some(property) = field(child, "name") {
                            if property.kind() == "computed_property_name" {
                                for expression in children(property) {
                                    args.push(self.expression(expression));
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        let value = self
            .emit(
                span(node),
                Spec::new("js.class.define", args).effects(EffectMask::OPAQUE),
            )
            .value();
        let expr = self.symbolic("class", vec![], None, Some(name.clone()), None);
        let facts = &mut self.ir.values[value as usize];
        facts.expr = Knowledge::Exact(expr);
        facts.types = Knowledge::Exact(TypeSet::closed(["Function"]));
        if name_node.is_some() {
            self.bindings.insert(value, Binding::Class(name));
        }
        value
    }

    fn member_read_args(&mut self, node: Node<'tree>) -> Vec<ValueId> {
        let object = field(node, "object").map_or(self.unbound, |child| self.expression(child));
        let property = field(node, "property");
        let name = property.map_or_else(
            || "<unknown>".into(),
            |node| self.source_text(node).to_owned(),
        );
        let at = property.map_or_else(|| span(node), span);
        let key = self.literal_at(at, "string", name);
        vec![object, key]
    }

    fn write_member(&mut self, node: Node<'tree>, value: ValueId) {
        let location = span(node);
        if self.is_commonjs_exports(node) {
            self.effect(
                location,
                "js.export.cjs",
                vec![value],
                EffectMask::certain(EffectMask::WRITE),
            );
            return;
        }
        let object = field(node, "object").map_or(self.unbound, |child| self.expression(child));
        let mut args = self.member_read_args(node);
        args.truncate(1);
        args.push(value);
        self.write_memory(location, "js.setattr", object, args);
    }

    fn write_subscript(&mut self, node: Node<'tree>, value: ValueId) {
        let location = span(node);
        if self.is_commonjs_exports(node) {
            self.effect(
                location,
                "js.export.cjs",
                vec![value],
                EffectMask::certain(EffectMask::WRITE),
            );
            return;
        }
        let object = field(node, "object").map_or(self.unbound, |child| self.expression(child));
        let index = field(node, "index").map_or(self.unbound, |child| self.expression(child));
        self.write_memory(location, "js.setitem", object, vec![object, index, value]);
    }

    fn is_commonjs_exports(&self, node: Node<'tree>) -> bool {
        if node.kind() != "member_expression" {
            return false;
        }
        let object = field(node, "object");
        let property = field(node, "property");
        object.is_some_and(|object| {
            object.kind() == "identifier" && self.source_text(object) == "module"
        }) && property.is_some_and(|property| self.source_text(property) == "exports")
    }

    fn write_memory(&mut self, at: Span, opcode: &str, target: ValueId, args: Vec<ValueId>) {
        let mut spec = Spec::new(opcode, args).effects(EffectMask::OPAQUE).opaque(
            OriginKind::DynamicAttribute,
            "property mutation may invoke setters, descriptors or proxy traps",
        );
        spec.results = 0;
        spec.target = Some(target);
        self.emit(at, spec);
    }

    fn jsx(&mut self, node: Node<'tree>) -> ValueId {
        let location = span(node);
        let open_tag = if matches!(node.kind(), "jsx_element" | "jsx_fragment") {
            field(node, "open_tag")
        } else {
            None
        };
        let close_tag = field(node, "close_tag");
        let tag_node = if matches!(
            node.kind(),
            "jsx_self_closing_element" | "jsx_opening_element"
        ) {
            field(node, "name")
        } else {
            open_tag.and_then(|tag| field(tag, "name"))
        };
        let mut args = vec![];
        let tag_value = match tag_node {
            Some(tag) if tag.kind() == "identifier" => {
                let name = self.source_text(tag).to_owned();
                if name.chars().next().is_some_and(|c| c.is_ascii_lowercase()) {
                    self.literal_at(span(tag), "string", name)
                } else {
                    self.expression(tag)
                }
            }
            Some(tag) => self.expression(tag),
            None => self.literal_at(location.clone(), "string", "<>".into()),
        };
        args.push(tag_value);
        let attribute_holder = if matches!(
            node.kind(),
            "jsx_self_closing_element" | "jsx_opening_element"
        ) {
            Some(node)
        } else {
            open_tag
        };
        if let Some(holder) = attribute_holder {
            for child in children(holder) {
                match child.kind() {
                    "jsx_attribute" => {
                        let mut values: Vec<_> = children(child)
                            .filter(|part| part.kind() != "property_identifier")
                            .map(|part| self.expression(part))
                            .collect();
                        if values.is_empty() {
                            values.push(self.literal_at(span(child), "boolean", "true".into()));
                        }
                        args.extend(values);
                    }
                    "jsx_expression" => {
                        if let Some(inner) = children(child).next() {
                            args.push(self.expression(inner));
                        }
                    }
                    _ => {}
                }
            }
        }
        if matches!(node.kind(), "jsx_element" | "jsx_fragment") {
            for child in children(node) {
                if Some(child) == open_tag || Some(child) == close_tag {
                    continue;
                }
                match child.kind() {
                    "jsx_text" => {
                        let text = self.source_text(child).to_owned();
                        args.push(self.literal_at(span(child), "string", text));
                    }
                    _ => args.push(self.expression(child)),
                }
            }
        }
        let emitted = self.emit(
            location,
            Spec::new("js.jsx.element", args)
                .effects(EffectMask::OPAQUE)
                .opaque(
                    OriginKind::DynamicCall,
                    "JSX factory is not resolved in this snapshot",
                ),
        );
        self.ir.calls.push(CallSite {
            inst: emitted.inst,
            targets: Knowledge::Unknown(emitted.origin.clone().expect("opaque JSX factory")),
        });
        emitted.value()
    }
}

impl<'a> Spec<'a> {
    fn with_dep(mut self, dep: DepId) -> Self {
        self.deps.push(dep);
        self
    }
}

fn is_optional(node: Node<'_>) -> bool {
    field(node, "optional_chain").is_some() || token(node, "optional_chain")
}

fn unwrap_parens(mut node: Node<'_>) -> Node<'_> {
    while node.kind() == "parenthesized_expression" {
        match children(node).next() {
            Some(child) => node = child,
            None => break,
        }
    }
    node
}

fn is_type_node(kind: &str) -> bool {
    matches!(
        kind,
        "type_annotation"
            | "type_arguments"
            | "type_parameters"
            | "type_parameter"
            | "predefined_type"
            | "type_identifier"
            | "type_predicate"
            | "type_query"
            | "union_type"
            | "intersection_type"
            | "array_type"
            | "tuple_type"
            | "generic_type"
            | "object_type"
            | "function_type"
            | "literal_type"
            | "parenthesized_type"
            | "conditional_type"
            | "indexed_access_type"
            | "mapped_type"
            | "template_literal_type"
            | "this_type"
            | "constructor_type"
            | "infer_type"
            | "optional_type"
            | "rest_type"
            | "readonly_type"
            | "extends_clause"
            | "implements_clause"
            | "constraint"
            | "default_type"
            | "accessibility_modifier"
            | "override_modifier"
            | "readonly"
            | "abstract"
            | "declare"
            | "type"
    )
}

fn static_string(node: Node<'_>, source: &str) -> Option<String> {
    let raw = text(node, source);
    match node.kind() {
        "string" => {
            if raw.len() >= 2 {
                Some(raw[1..raw.len() - 1].to_owned())
            } else {
                Some(raw.to_owned())
            }
        }
        "template_string"
            if !children(node).any(|child| child.kind() == "template_substitution") =>
        {
            raw.strip_prefix('`')
                .and_then(|text| text.strip_suffix('`'))
                .map(str::to_owned)
        }
        _ => None,
    }
}

fn typeof_atom(ty: &str) -> Option<String> {
    Some(match ty {
        "string" => "string".into(),
        "number" => "number".into(),
        "boolean" => "boolean".into(),
        "undefined" => "undefined".into(),
        "symbol" => "symbol".into(),
        "bigint" => "bigint".into(),
        "function" => "Function".into(),
        "object" => return None,
        other => other.into(),
    })
}

fn narrow_types(
    types: &Knowledge<TypeSet>,
    ty: &str,
    positive: bool,
) -> Option<Knowledge<TypeSet>> {
    let target = typeof_atom(ty)?;
    match types {
        Knowledge::Unknown(origin) => Some(Knowledge::Unknown(origin.clone())),
        Knowledge::Exact(set) | Knowledge::Approx(set) | Knowledge::Conditional(set, _) => {
            if positive {
                Some(Knowledge::Approx(TypeSet::closed([target])))
            } else {
                let remaining: Vec<_> = set
                    .atoms
                    .iter()
                    .filter(|atom| atom.as_str() != target)
                    .cloned()
                    .collect();
                if remaining.is_empty() || remaining.len() == set.atoms.len() {
                    None
                } else {
                    let mut narrowed = TypeSet::closed(remaining);
                    narrowed.open = set.open;
                    Some(Knowledge::Approx(narrowed))
                }
            }
        }
    }
}
