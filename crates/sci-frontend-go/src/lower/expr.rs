use super::*;
use crate::types::{barrier_bits, builtin_name, channel_bits};
use tree_sitter::Node;

impl<'a, 't> Builder<'a, 't> {
    pub fn make_literal(&mut self, span: Span, literal: &str, kind: &str) -> ValueId {
        let value = self
            .emit(
                span,
                Spec::new("go.literal")
                    .results(1)
                    .result_type(kind)
                    .no_split(),
            )
            .value();
        let expr = self.symbolic("literal", vec![], None, Some(literal.to_owned()), None);
        let facts = &mut self.ir.values[value as usize];
        if kind == "bool" {
            facts.types = Knowledge::Exact(TypeSet::closed(["bool"]));
        } else if !kind.is_empty() {
            facts.types = Knowledge::Exact(TypeSet::closed([kind]));
        }
        facts.expr = Knowledge::Exact(expr);
        if !kind.is_empty() {
            self.type_hints.insert(value, kind.to_owned());
        }
        value
    }

    pub fn dynamic_value(
        &mut self,
        span: Span,
        opcode: &str,
        args: Vec<ValueId>,
        kind: OriginKind,
        reason: &str,
    ) -> ValueId {
        self.emit(
            span,
            Spec::new(opcode)
                .args(args)
                .effects(EffectMask::OPAQUE)
                .opaque(kind, reason)
                .results(1)
                .result_type(""),
        )
        .value()
    }

    pub fn binary_value(&mut self, span: Span, op: &str, left: ValueId, right: ValueId) -> ValueId {
        let opcode = format!("go.binary.{op}");
        let result = self.emit_value(span, &opcode, vec![left, right], EffectMask::NONE, "");
        match op {
            "==" | "!=" | "<" | "<=" | ">" | ">=" => self.set_bool(result),
            "&&" | "||" => self.set_bool(result),
            _ => {}
        }
        result
    }

    fn select_branch(
        &mut self,
        span: Span,
        condition: ValueId,
        yes: impl FnOnce(&mut Self) -> ValueId,
        no: impl FnOnce(&mut Self) -> ValueId,
    ) -> ValueId {
        let (yes_edge, no_edge) = self.branch(span.clone(), condition);
        self.state = self.merge(vec![yes_edge], &span);
        let yes_val = yes(self);
        if let Some(state) = self.state.as_mut() {
            state.env.insert("$select".into(), yes_val);
        }
        let yes_exit = self.leave(FlowKind::Normal);
        self.state = self.merge(vec![no_edge], &span);
        let no_val = no(self);
        if let Some(state) = self.state.as_mut() {
            state.env.insert("$select".into(), no_val);
        }
        let no_exit = self.leave(FlowKind::Normal);
        self.state = self.merge(yes_exit.into_iter().chain(no_exit).collect(), &span);
        self.state
            .as_mut()
            .and_then(|state| state.env.remove("$select"))
            .unwrap_or(self.unbound)
    }

    pub fn expression(&mut self, node: Node<'t>) -> ValueId {
        if self.state.is_none() {
            return self.unbound;
        }
        if let Some(&recovered) = self.recovery.get(&node.id()) {
            return recovered;
        }
        let at = span(node);
        match node.kind() {
            "identifier" => self.load_identifier(node),
            "int_literal" => self.make_literal(at, text(node, self.src), "int"),
            "float_literal" => self.make_literal(at, text(node, self.src), "float64"),
            "imaginary_literal" => self.make_literal(at, text(node, self.src), "complex128"),
            "rune_literal" => self.make_literal(at, text(node, self.src), "rune"),
            "true" | "false" => self.make_literal(at, text(node, self.src), "bool"),
            "nil" => self.make_literal(at, "nil", ""),
            "iota" => self.make_literal(at, "0", "int"),
            "interpreted_string_literal" | "raw_string_literal" => {
                self.make_literal(at, text(node, self.src), "string")
            }
            "parenthesized_expression" => children(node)
                .first()
                .copied()
                .map_or(self.unbound, |child| self.expression(child)),
            "unary_expression" => self.unary_expression(node),
            "binary_expression" => self.binary_expression(node),
            "selector_expression" => self.selector_value(node),
            "index_expression" => self.index_value(node),
            "slice_expression" => self.slice_value(node),
            "call_expression" => {
                let plan = self.prepare_call(node);
                let args = plan.args.clone();
                self.invoke_prepared(&plan, args, false)
            }
            "type_conversion_expression" => {
                let ty = part(node, "type", self.src).trim().to_owned();
                let operand = field(node, "operand")
                    .map(|child| self.expression(child))
                    .unwrap_or(self.unbound);
                let value = self.emit_value(
                    at.clone(),
                    "go.convert",
                    vec![operand],
                    EffectMask::NONE,
                    &ty,
                );
                if !ty.is_empty() {
                    self.type_hints.insert(value, ty.clone());
                    let base = ty
                        .trim()
                        .trim_start_matches('*')
                        .split('[')
                        .next()
                        .unwrap_or("")
                        .to_owned();
                    if self.file.types.contains_key(&base)
                        && !self.file.is_interface(&base, self.src)
                    {
                        self.concrete.insert(value, base);
                    }
                }
                value
            }
            "type_assertion_expression" => self
                .type_assertion_pair(node)
                .map(|(value, _)| value)
                .unwrap_or(self.unbound),
            "type_instantiation_expression" => self.dynamic_value(
                at,
                "go.type.instantiate",
                vec![],
                OriginKind::DynamicCall,
                "generic instantiation has no local monomorphization",
            ),
            "composite_literal" => self.composite_literal(node),
            "func_literal" => self.func_literal(node),
            "expression_list" | "variadic_argument" | "literal_element" => children(node)
                .first()
                .copied()
                .map_or(self.unbound, |child| self.expression(child)),
            _ => {
                let args: Vec<ValueId> = children(node)
                    .into_iter()
                    .filter(|child| {
                        !self.file.by_node.contains_key(&child.id()) && child.kind() != "comment"
                    })
                    .map(|child| self.expression(child))
                    .collect();
                let kind = if node.is_error() || node.is_missing() {
                    OriginKind::PartialParse
                } else {
                    OriginKind::DynamicCall
                };
                let reason = if kind == OriginKind::PartialParse {
                    "partial parse expression".to_owned()
                } else {
                    format!("no precise lowering for Go {}", node.kind())
                };
                self.dynamic_value(at, "go.expression.opaque", args, kind, &reason)
            }
        }
    }

    fn unary_expression(&mut self, node: Node<'t>) -> ValueId {
        let at = span(node);
        let op = part(node, "operator", self.src).trim().to_owned();
        let operand = field(node, "operand")
            .map(|child| self.expression(child))
            .unwrap_or(self.unbound);
        match op.as_str() {
            "&" => {
                let value = self.emit_value(at, "go.address", vec![operand], EffectMask::NONE, "");
                self.add_alias(operand, value, AliasKind::Must);
                value
            }
            "*" => {
                let value = self.emit_value(
                    at,
                    "go.deref",
                    vec![operand],
                    EffectMask::possible(EffectMask::READ),
                    "",
                );
                self.add_alias(operand, value, AliasKind::May);
                value
            }
            "<-" => self.emit_value(
                at,
                "go.receive",
                vec![operand],
                EffectMask::possible(channel_bits()),
                "",
            ),
            "!" => {
                let value =
                    self.emit_value(at, "go.unary.!", vec![operand], EffectMask::NONE, "bool");
                self.set_bool(value);
                value
            }
            _ => self.emit_value(
                at,
                &format!("go.unary.{op}"),
                vec![operand],
                EffectMask::NONE,
                "",
            ),
        }
    }

    fn binary_expression(&mut self, node: Node<'t>) -> ValueId {
        let at = span(node);
        let left_node = field(node, "left");
        let right_node = field(node, "right");
        let op = part(node, "operator", self.src).trim().to_owned();
        let left = left_node
            .map(|child| self.expression(child))
            .unwrap_or(self.unbound);
        if op == "&&" || op == "||" {
            let Some(right_node) = right_node else {
                return left;
            };
            let result = if op == "&&" {
                self.select_branch(
                    at.clone(),
                    left,
                    |builder| builder.expression(right_node),
                    |_| left,
                )
            } else {
                self.select_branch(
                    at.clone(),
                    left,
                    |_| left,
                    |builder| builder.expression(right_node),
                )
            };
            self.set_bool(result);
            return result;
        }
        let right = right_node
            .map(|child| self.expression(child))
            .unwrap_or(self.unbound);
        self.binary_value(at, &op, left, right)
    }

    fn load_identifier(&mut self, node: Node<'t>) -> ValueId {
        let name = text(node, self.src).trim().to_owned();
        if let Some(state) = &self.state {
            if let Some(&value) = state.env.get(&name) {
                return value;
            }
        }
        if let Some(&dep) = self.file.imports.get(&name) {
            let value = self
                .emit(
                    span(node),
                    Spec::new("go.import.load")
                        .results(1)
                        .result_type("")
                        .no_split(),
                )
                .value();
            self.bindings.insert(value, Binding::Import(dep));
            return value;
        }
        if let Some(&id) = self.file.funcs.get(&(String::new(), name.clone())) {
            let value = self
                .emit(
                    span(node),
                    Spec::new("go.func")
                        .results(1)
                        .result_type("func")
                        .no_split(),
                )
                .value();
            self.bindings
                .insert(value, Binding::Function { id, guarded: false });
            return value;
        }
        if let Some(ty) = self.file.globals.get(&name).cloned() {
            let value = self
                .emit(
                    span(node),
                    Spec::new("go.load.global")
                        .effects(EffectMask::possible(EffectMask::READ))
                        .results(1)
                        .result_type(ty.as_str()),
                )
                .value();
            if !ty.is_empty() {
                self.type_hints.insert(value, ty);
            }
            self.open_values.insert(value);
            return value;
        }
        if builtin_name(&name) {
            let value = self
                .emit(
                    span(node),
                    Spec::new("go.builtin.value")
                        .results(1)
                        .result_type("")
                        .no_split(),
                )
                .value();
            self.bindings.insert(value, Binding::Builtin(name));
            return value;
        }
        if !self.file.dot_imports.is_empty() {
            let dep = self.file.dot_imports[0];
            let emitted = self.emit(
                span(node),
                Spec::new("go.load.dot_import")
                    .effects(EffectMask::OPAQUE)
                    .opaque(
                        OriginKind::ExternalModule,
                        format!("dot-imported identifier {name} has no snapshot resolution"),
                    )
                    .results(1)
                    .result_type("")
                    .dep(dep),
            );
            self.bindings.insert(emitted.value(), Binding::Import(dep));
            self.open_values.insert(emitted.value());
            return emitted.value();
        }
        let value = self.dynamic_value(
            span(node),
            "go.load.unknown",
            vec![],
            OriginKind::DynamicCall,
            &format!("identifier {name} is not statically resolved"),
        );
        self.open_values.insert(value);
        value
    }

    fn selector_value(&mut self, node: Node<'t>) -> ValueId {
        let at = span(node);
        let field_name = part(node, "field", self.src).trim().to_owned();
        let operand_node = field(node, "operand");
        if let Some(operand_node) = operand_node {
            if operand_node.kind() == "identifier" {
                let name = text(operand_node, self.src).trim();
                let local = self
                    .state
                    .as_ref()
                    .is_some_and(|state| state.env.contains_key(name));
                if !local {
                    if let Some(&dep) = self.file.imports.get(name) {
                        let path = self
                            .file
                            .deps
                            .get(dep as usize)
                            .map(|d| d.key.clone())
                            .unwrap_or_default();
                        let emitted = self.emit(
                            at,
                            Spec::new("go.select.external")
                                .effects(EffectMask::OPAQUE)
                                .opaque(
                                    OriginKind::ExternalModule,
                                    format!("external selector {path}.{field_name}"),
                                )
                                .results(1)
                                .result_type("")
                                .dep(dep),
                        );
                        self.bindings.insert(emitted.value(), Binding::Import(dep));
                        self.open_values.insert(emitted.value());
                        return emitted.value();
                    }
                }
            }
        }
        let operand = operand_node
            .map(|child| self.expression(child))
            .unwrap_or(self.unbound);
        if let Some(Binding::Import(dep)) = self.bindings.get(&operand).cloned() {
            let path = self
                .file
                .deps
                .get(dep as usize)
                .map(|d| d.key.clone())
                .unwrap_or_default();
            let emitted = self.emit(
                at,
                Spec::new("go.select.external")
                    .effects(EffectMask::OPAQUE)
                    .opaque(
                        OriginKind::ExternalModule,
                        format!("external selector {path}.{field_name}"),
                    )
                    .results(1)
                    .result_type("")
                    .dep(dep),
            );
            self.open_values.insert(emitted.value());
            return emitted.value();
        }
        let receiver_ty = self.type_text(operand);
        if self.file.is_interface(&receiver_ty, self.src) {
            let value = self.dynamic_value(
                at,
                "go.select.dynamic",
                vec![operand],
                OriginKind::DynamicAttribute,
                "field access through an open interface has no static binding",
            );
            self.open_values.insert(value);
            return value;
        }
        if let Some((method, field_ty)) = self.file.member(&receiver_ty, &field_name, self.src) {
            if let Some(fid) = method {
                let value = self.emit_value(
                    at,
                    "go.method.value",
                    vec![operand],
                    EffectMask::NONE,
                    "func",
                );
                self.bindings.insert(
                    value,
                    Binding::Function {
                        id: fid,
                        guarded: false,
                    },
                );
                return value;
            }
            let pointer = receiver_ty.trim().starts_with('*');
            let effects = if pointer {
                EffectMask::possible(EffectMask::READ)
            } else {
                EffectMask::NONE
            };
            let value = self.emit_value(at, "go.field.get", vec![operand], effects, &field_ty);
            if !field_ty.is_empty() {
                self.type_hints.insert(value, field_ty.clone());
            }
            if pointer {
                self.add_alias(operand, value, AliasKind::May);
            }
            return value;
        }
        let value = self.dynamic_value(
            at,
            "go.select.dynamic",
            vec![operand],
            OriginKind::DynamicAttribute,
            &format!("selector {field_name} has no locally resolved field"),
        );
        self.open_values.insert(value);
        value
    }

    fn index_value(&mut self, node: Node<'t>) -> ValueId {
        let operand = field(node, "operand")
            .map(|child| self.expression(child))
            .unwrap_or(self.unbound);
        let index = field(node, "index")
            .map(|child| self.expression(child))
            .unwrap_or(self.unbound);
        let value = self.emit_value(
            span(node),
            "go.index.get",
            vec![operand, index],
            EffectMask::possible(EffectMask::READ),
            "",
        );
        self.add_alias(operand, value, AliasKind::May);
        value
    }

    fn slice_value(&mut self, node: Node<'t>) -> ValueId {
        let operand = field(node, "operand")
            .map(|child| self.expression(child))
            .unwrap_or(self.unbound);
        let mut args = vec![operand];
        for key in ["start", "end", "capacity"] {
            if let Some(part_node) = field(node, key) {
                args.push(self.expression(part_node));
            }
        }
        let value = self.emit_value(
            span(node),
            "go.slice",
            args,
            EffectMask::possible(EffectMask::READ),
            "",
        );
        self.add_alias(operand, value, AliasKind::May);
        value
    }

    pub fn type_assertion_pair(&mut self, node: Node<'t>) -> Option<(ValueId, ValueId)> {
        let operand = field(node, "operand")?;
        let ty = part(node, "type", self.src).trim().to_owned();
        let operand_value = self.expression(operand);
        let asserted = self
            .emit(
                span(node),
                Spec::new(format!("go.type.assert {ty}"))
                    .args(vec![operand_value])
                    .effects(EffectMask::possible(EffectMask::RAISE))
                    .results(1)
                    .result_type(ty.as_str()),
            )
            .value();
        if !ty.is_empty() {
            self.type_hints.insert(asserted, ty.clone());
            let base = ty
                .trim()
                .trim_start_matches('*')
                .split('[')
                .next()
                .unwrap_or("")
                .to_owned();
            if self.file.types.contains_key(&base) && !self.file.is_interface(&base, self.src) {
                self.concrete.insert(asserted, base);
            }
        }
        let ok = self.emit_value(
            span(node),
            "go.type.assert.ok",
            vec![asserted],
            EffectMask::NONE,
            "bool",
        );
        self.set_bool(ok);
        Some((asserted, ok))
    }

    fn composite_literal(&mut self, node: Node<'t>) -> ValueId {
        let ty = part(node, "type", self.src).trim().to_owned();
        let is_struct = {
            let base = ty
                .trim()
                .trim_start_matches('*')
                .split('[')
                .next()
                .unwrap_or("");
            self.file
                .types
                .get(base)
                .and_then(|decl| field(*decl, "type"))
                .is_some_and(|t| t.kind() == "struct_type")
        };
        let mut args = vec![];
        if let Some(body) = field(node, "body") {
            for element in children(body) {
                self.collect_literal_element(element, is_struct, &mut args);
            }
        }
        let value = self
            .emit(
                span(node),
                Spec::new("go.composite")
                    .args(args)
                    .results(1)
                    .result_type(ty.as_str())
                    .allocation()
                    .no_split(),
            )
            .value();
        if !ty.is_empty() {
            self.type_hints.insert(value, ty.clone());
            let base = ty
                .trim()
                .trim_start_matches('*')
                .split('[')
                .next()
                .unwrap_or("")
                .to_owned();
            if self.file.types.contains_key(&base) && !self.file.is_interface(&base, self.src) {
                self.concrete.insert(value, base);
            }
        }
        value
    }

    fn collect_literal_element(
        &mut self,
        node: Node<'t>,
        is_struct: bool,
        args: &mut Vec<ValueId>,
    ) {
        match node.kind() {
            "keyed_element" => {
                if let Some(key) = field(node, "key") {
                    let value =
                        if is_struct && matches!(key.kind(), "identifier" | "field_identifier") {
                            let name = text(key, self.src).trim().to_owned();
                            self.make_literal(span(key), &name, "string")
                        } else {
                            self.collect_literal_value(key, is_struct)
                        };
                    args.push(value);
                }
                if let Some(value) = field(node, "value") {
                    let value = self.collect_literal_value(value, is_struct);
                    args.push(value);
                }
            }
            "literal_element" => {
                if let Some(child) = children(node).first().copied() {
                    let value = self.collect_literal_value(child, is_struct);
                    args.push(value);
                }
            }
            _ => {
                let value = self.collect_literal_value(node, is_struct);
                args.push(value);
            }
        }
    }

    fn collect_literal_value(&mut self, node: Node<'t>, is_struct: bool) -> ValueId {
        match node.kind() {
            "literal_value" => {
                let mut nested = vec![];
                for child in children(node) {
                    self.collect_literal_element(child, is_struct, &mut nested);
                }
                self.emit(
                    span(node),
                    Spec::new("go.composite.nested")
                        .args(nested)
                        .results(1)
                        .result_type("")
                        .allocation()
                        .no_split(),
                )
                .value()
            }
            "literal_element" => {
                if let Some(child) = children(node).first().copied() {
                    self.collect_literal_value(child, is_struct)
                } else {
                    self.unbound
                }
            }
            _ => self.expression(node),
        }
    }

    fn func_literal(&mut self, node: Node<'t>) -> ValueId {
        let closure_id = self.file.by_node.get(&node.id()).copied();
        let captures = closure_id
            .map(|id| self.file.units[id as usize].captures.clone())
            .unwrap_or_default();
        let mut capture_values = vec![];
        for name in captures {
            let value = if let Some(state) = &self.state {
                if let Some(&value) = state.env.get(&name) {
                    value
                } else {
                    self.load_free_identifier(span(node), &name)
                }
            } else {
                self.unbound
            };
            capture_values.push(value);
        }
        let value = self
            .emit(
                span(node),
                Spec::new("go.closure")
                    .args(capture_values.clone())
                    .results(1)
                    .result_type("func")
                    .allocation()
                    .no_split(),
            )
            .value();
        for capture in capture_values {
            self.add_alias(value, capture, AliasKind::May);
        }
        if let Some(id) = closure_id {
            self.bindings
                .insert(value, Binding::Function { id, guarded: false });
        }
        value
    }

    fn load_free_identifier(&mut self, at: Span, name: &str) -> ValueId {
        if let Some(&dep) = self.file.imports.get(name) {
            let value = self
                .emit(
                    at,
                    Spec::new("go.import.load")
                        .results(1)
                        .result_type("")
                        .no_split(),
                )
                .value();
            self.bindings.insert(value, Binding::Import(dep));
            return value;
        }
        if let Some(ty) = self.file.globals.get(name).cloned() {
            let value = self
                .emit(
                    at,
                    Spec::new("go.load.global")
                        .effects(EffectMask::possible(EffectMask::READ))
                        .results(1)
                        .result_type(ty.as_str()),
                )
                .value();
            if !ty.is_empty() {
                self.type_hints.insert(value, ty);
            }
            self.open_values.insert(value);
            return value;
        }
        if builtin_name(name) {
            let value = self
                .emit(
                    at,
                    Spec::new("go.builtin.value")
                        .results(1)
                        .result_type("")
                        .no_split(),
                )
                .value();
            self.bindings
                .insert(value, Binding::Builtin(name.to_owned()));
            return value;
        }
        let value = self.dynamic_value(
            at,
            "go.load.unknown",
            vec![],
            OriginKind::DynamicCall,
            &format!("identifier {name} is not statically resolved"),
        );
        self.open_values.insert(value);
        value
    }

    fn is_local(&self, name: &str) -> bool {
        self.state
            .as_ref()
            .is_some_and(|state| state.env.contains_key(name))
    }

    fn eval_call_arguments(&mut self, arguments: Option<Node<'t>>) -> Vec<ValueId> {
        let Some(arguments) = arguments else {
            return vec![];
        };
        let mut out = vec![];
        for child in children(arguments) {
            if child.kind() == "variadic_argument" {
                if let Some(inner) = children(child).first().copied() {
                    out.push(self.expression(inner));
                }
            } else {
                out.push(self.expression(child));
            }
        }
        out
    }

    fn direct_result_types(&self, id: FnId) -> Vec<String> {
        let results = &self.file.units[id as usize].results;
        if results.len() == 1 && !results[0].1.is_empty() {
            vec![results[0].1.clone()]
        } else {
            vec![]
        }
    }

    fn direct_method_plan(&mut self, id: FnId, args: Vec<ValueId>, span: Span) -> CallPlan {
        let receiver_pointer = self
            .file
            .method_receivers
            .get(&id)
            .is_some_and(|(_, pointer)| *pointer);
        let result_types = self.direct_result_types(id);
        CallPlan {
            span,
            kind: CallKind::Direct {
                targets: vec![CallTarget {
                    symbol: self.file.units[id as usize].symbol.clone(),
                    function: Some(id),
                    external_dep: None,
                }],
                receiver_index: Some(0),
                receiver_pointer,
            },
            arg_count: args.len(),
            args,
            result_types,
        }
    }

    fn dynamic_call_plan(
        &self,
        span: Span,
        args: Vec<ValueId>,
        reason: &str,
        kind: OriginKind,
        deps: Vec<DepId>,
    ) -> CallPlan {
        CallPlan {
            span,
            kind: CallKind::Dynamic {
                reason: reason.to_owned(),
                kind,
                deps,
            },
            arg_count: args.len(),
            args,
            result_types: vec![],
        }
    }

    fn prepare_builtin_call(&mut self, node: Node<'t>, name: &str) -> CallPlan {
        let span = span(node);
        let arguments = field(node, "arguments");
        if name == "make" || name == "new" {
            let mut args = vec![];
            let mut result_type = String::new();
            if let Some(arguments) = arguments {
                let kids = children(arguments);
                if let Some((first, rest)) = kids.split_first() {
                    let ty = text(*first, self.src).trim().to_owned();
                    result_type = if name == "new" {
                        if ty.starts_with('*') {
                            ty.clone()
                        } else {
                            format!("*{ty}")
                        }
                    } else {
                        ty
                    };
                    for child in rest {
                        args.push(self.expression(*child));
                    }
                }
            }
            return CallPlan {
                span,
                kind: CallKind::Builtin {
                    name: name.to_owned(),
                    result_type: result_type.clone(),
                },
                arg_count: args.len(),
                args,
                result_types: vec![result_type],
            };
        }
        let args = self.eval_call_arguments(arguments);
        let result_type = match name {
            "len" | "cap" | "copy" => "int".to_owned(),
            "complex" => "complex128".to_owned(),
            "real" | "imag" => "float64".to_owned(),
            "append" => args
                .first()
                .map(|value| self.type_text(*value))
                .unwrap_or_default(),
            "bool" | "byte" | "rune" | "string" | "int" | "int8" | "int16" | "int32" | "int64"
            | "uint" | "uint8" | "uint16" | "uint32" | "uint64" | "uintptr" | "float32"
            | "float64" | "complex64" | "complex128" => name.to_owned(),
            _ => String::new(),
        };
        CallPlan {
            span,
            kind: CallKind::Builtin {
                name: name.to_owned(),
                result_type: result_type.clone(),
            },
            arg_count: args.len(),
            args,
            result_types: if result_type.is_empty() {
                vec![]
            } else {
                vec![result_type]
            },
        }
    }

    pub fn prepare_call(&mut self, node: Node<'t>) -> CallPlan {
        let span = span(node);
        let function = field(node, "function");
        let arguments = field(node, "arguments");
        let Some(function) = function else {
            return self.dynamic_call_plan(
                span,
                vec![],
                "call expression has no callee",
                OriginKind::DynamicCall,
                vec![],
            );
        };
        match function.kind() {
            "identifier" => {
                let name = text(function, self.src).trim().to_owned();
                let shadowed = self.is_local(&name)
                    || self.file.globals.contains_key(&name)
                    || self.file.funcs.contains_key(&(String::new(), name.clone()));
                if builtin_name(&name) && !shadowed {
                    return self.prepare_builtin_call(node, &name);
                }
                let callee = self.load_identifier(function);
                let binding = self.bindings.get(&callee).cloned();
                let args_values = self.eval_call_arguments(arguments);
                if let Some(Binding::Builtin(name)) = binding.clone() {
                    let result_type = match name.as_str() {
                        "len" | "cap" | "copy" => "int".to_owned(),
                        "complex" => "complex128".to_owned(),
                        "real" | "imag" => "float64".to_owned(),
                        _ => String::new(),
                    };
                    return CallPlan {
                        span,
                        kind: CallKind::Builtin {
                            name,
                            result_type: result_type.clone(),
                        },
                        arg_count: args_values.len(),
                        args: args_values,
                        result_types: if result_type.is_empty() {
                            vec![]
                        } else {
                            vec![result_type]
                        },
                    };
                }
                let mut args = vec![callee];
                args.extend(args_values);
                let kind = match binding {
                    Some(Binding::Function { id, .. }) => CallKind::Direct {
                        targets: vec![CallTarget {
                            symbol: self.file.units[id as usize].symbol.clone(),
                            function: Some(id),
                            external_dep: None,
                        }],
                        receiver_index: None,
                        receiver_pointer: false,
                    },
                    Some(Binding::Import(dep)) => {
                        let path = self
                            .file
                            .deps
                            .get(dep as usize)
                            .map(|d| d.key.clone())
                            .unwrap_or_default();
                        CallKind::External { dep, symbol: path }
                    }
                    _ => CallKind::Dynamic {
                        reason: format!("callable {name} is not statically resolved"),
                        kind: OriginKind::DynamicCall,
                        deps: vec![],
                    },
                };
                let result_types = if let CallKind::Direct { targets, .. } = &kind {
                    targets
                        .first()
                        .and_then(|target| target.function)
                        .map(|id| self.direct_result_types(id))
                        .unwrap_or_default()
                } else {
                    vec![]
                };
                CallPlan {
                    span,
                    kind,
                    arg_count: args.len(),
                    args,
                    result_types,
                }
            }
            "selector_expression" => {
                let field_name = part(function, "field", self.src).trim().to_owned();
                let operand_node = field(function, "operand");
                if let Some(operand_node) = operand_node {
                    if operand_node.kind() == "identifier" {
                        let alias = text(operand_node, self.src).trim().to_owned();
                        if !self.is_local(&alias) {
                            if let Some(&dep) = self.file.imports.get(&alias) {
                                let args = self.eval_call_arguments(arguments);
                                let path = self
                                    .file
                                    .deps
                                    .get(dep as usize)
                                    .map(|d| d.key.clone())
                                    .unwrap_or_default();
                                return CallPlan {
                                    span,
                                    kind: CallKind::External {
                                        dep,
                                        symbol: format!("{path}.{field_name}"),
                                    },
                                    arg_count: args.len(),
                                    args,
                                    result_types: vec![],
                                };
                            }
                        }
                    }
                    let receiver = self.expression(operand_node);
                    if let Some(Binding::Import(dep)) = self.bindings.get(&receiver).cloned() {
                        let args = self.eval_call_arguments(arguments);
                        let path = self
                            .file
                            .deps
                            .get(dep as usize)
                            .map(|d| d.key.clone())
                            .unwrap_or_default();
                        return CallPlan {
                            span,
                            kind: CallKind::External {
                                dep,
                                symbol: format!("{path}.{field_name}"),
                            },
                            arg_count: args.len(),
                            args,
                            result_types: vec![],
                        };
                    }
                    let args_rest = self.eval_call_arguments(arguments);
                    let static_ty = self.type_text(receiver);
                    let concrete_ty = self.concrete.get(&receiver).cloned().unwrap_or_default();
                    let mut args = vec![receiver];
                    args.extend(args_rest);
                    let is_interface = self.file.is_interface(&static_ty, self.src);
                    if is_interface {
                        if !concrete_ty.is_empty()
                            && !self.file.is_interface(&concrete_ty, self.src)
                        {
                            if let Some((Some(fid), _)) =
                                self.file.member(&concrete_ty, &field_name, self.src)
                            {
                                return self.direct_method_plan(fid, args, span);
                            }
                        }
                        if !self.open_values.contains(&receiver) {
                            if let Some(fid) =
                                self.file
                                    .local_interface_unique(&static_ty, &field_name, self.src)
                            {
                                return self.direct_method_plan(fid, args, span);
                            }
                        }
                        return self.dynamic_call_plan(
                            span,
                            args,
                            "open interface method dispatch has no closed local implementation set",
                            OriginKind::DynamicCall,
                            vec![],
                        );
                    }
                    let lookup_ty = if !static_ty.is_empty() {
                        static_ty.clone()
                    } else {
                        concrete_ty.clone()
                    };
                    if !lookup_ty.is_empty() && !lookup_ty.contains('.') {
                        if let Some((Some(fid), _)) =
                            self.file.member(&lookup_ty, &field_name, self.src)
                        {
                            return self.direct_method_plan(fid, args, span);
                        }
                    }
                    let reason = if lookup_ty.contains('.') {
                        format!(
                            "external method dispatch {lookup_ty}.{field_name} has no snapshot resolution"
                        )
                    } else {
                        format!("method {field_name} is not statically resolved")
                    };
                    return self.dynamic_call_plan(
                        span,
                        args,
                        &reason,
                        OriginKind::DynamicCall,
                        vec![],
                    );
                }
                self.dynamic_call_plan(
                    span,
                    vec![],
                    "selector callee has no operand",
                    OriginKind::DynamicCall,
                    vec![],
                )
            }
            _ => {
                let callee = self.expression(function);
                let binding = self.bindings.get(&callee).cloned();
                let args_values = self.eval_call_arguments(arguments);
                if let Some(Binding::Builtin(name)) = binding.clone() {
                    let result_type = match name.as_str() {
                        "len" | "cap" | "copy" => "int".to_owned(),
                        _ => String::new(),
                    };
                    return CallPlan {
                        span,
                        kind: CallKind::Builtin {
                            name,
                            result_type: result_type.clone(),
                        },
                        arg_count: args_values.len(),
                        args: args_values,
                        result_types: if result_type.is_empty() {
                            vec![]
                        } else {
                            vec![result_type]
                        },
                    };
                }
                let mut args = vec![callee];
                args.extend(args_values);
                let kind = match binding {
                    Some(Binding::Function { id, .. }) => {
                        let result_types = self.direct_result_types(id);
                        return CallPlan {
                            span,
                            kind: CallKind::Direct {
                                targets: vec![CallTarget {
                                    symbol: self.file.units[id as usize].symbol.clone(),
                                    function: Some(id),
                                    external_dep: None,
                                }],
                                receiver_index: None,
                                receiver_pointer: false,
                            },
                            arg_count: args.len(),
                            args,
                            result_types,
                        };
                    }
                    _ => CallKind::Dynamic {
                        reason: "callable expression is not statically resolved".to_owned(),
                        kind: OriginKind::DynamicCall,
                        deps: vec![],
                    },
                };
                CallPlan {
                    span,
                    kind,
                    arg_count: args.len(),
                    args,
                    result_types: vec![],
                }
            }
        }
    }

    pub fn invoke_prepared(
        &mut self,
        plan: &CallPlan,
        mut args: Vec<ValueId>,
        deferred: bool,
    ) -> ValueId {
        if self.state.is_none() {
            return self.unbound;
        }
        match plan.kind.clone() {
            CallKind::Direct {
                targets,
                receiver_index,
                receiver_pointer,
            } => {
                let mut target = None;
                if let Some(index) = receiver_index {
                    if let Some(&original) = args.get(index) {
                        if receiver_pointer {
                            let ty = self.type_text(original);
                            let passed = if !ty.trim().starts_with('*') {
                                let pointer = self.emit_inst_only(
                                    plan.span.clone(),
                                    "go.address",
                                    vec![original],
                                    EffectMask::NONE,
                                    "",
                                );
                                self.add_alias(original, pointer, AliasKind::Must);
                                pointer
                            } else {
                                original
                            };
                            args[index] = passed;
                            target = Some(original);
                        } else {
                            let ty = self.type_text(original);
                            let copy = self.emit_inst_only(
                                plan.span.clone(),
                                "go.receiver.copy",
                                vec![original],
                                EffectMask::NONE,
                                &ty,
                            );
                            self.add_alias(original, copy, AliasKind::Disjoint);
                            args[index] = copy;
                        }
                    }
                }
                let opcode = if deferred { "go.defer.call" } else { "go.call" };
                let mut spec = Spec::new(opcode)
                    .args(args)
                    .effects(EffectMask::OPAQUE)
                    .results(1)
                    .result_type(plan.result_types.first().cloned().unwrap_or_default());
                if let Some(target) = target {
                    spec = spec.target(target);
                }
                let emitted = self.emit(plan.span.clone(), spec);
                self.add_call_site(emitted.inst, Knowledge::Exact(targets));
                let result = emitted.value();
                let ty = self.type_text(result);
                if ty.is_empty() || self.file.is_interface(&ty, self.src) {
                    self.open_values.insert(result);
                }
                result
            }
            CallKind::Builtin { name, result_type } => {
                self.invoke_builtin(&name, &result_type, args, plan.span.clone(), deferred)
            }
            CallKind::External { dep, symbol } => {
                let opcode = if deferred {
                    "go.defer.call.external"
                } else {
                    "go.call.external"
                };
                let emitted = self.emit(
                    plan.span.clone(),
                    Spec::new(opcode)
                        .args(args)
                        .effects(EffectMask::OPAQUE)
                        .opaque(
                            OriginKind::ExternalModule,
                            format!("external call {symbol} has no snapshot resolution"),
                        )
                        .results(1)
                        .result_type("")
                        .dep(dep),
                );
                let origin = emitted.origin.clone().expect("opaque call origin");
                self.add_call_site(emitted.inst, Knowledge::Unknown(origin));
                self.open_values.insert(emitted.value());
                emitted.value()
            }
            CallKind::Dynamic { reason, kind, deps } => {
                let opcode = if deferred {
                    "go.defer.call.dynamic"
                } else {
                    "go.call.dynamic"
                };
                let mut spec = Spec::new(opcode)
                    .args(args)
                    .effects(EffectMask::OPAQUE)
                    .opaque(kind, reason)
                    .results(1)
                    .result_type("");
                for dep in deps {
                    spec = spec.dep(dep);
                }
                let emitted = self.emit(plan.span.clone(), spec);
                let origin = emitted.origin.clone().expect("opaque dynamic origin");
                self.add_call_site(emitted.inst, Knowledge::Unknown(origin));
                self.open_values.insert(emitted.value());
                emitted.value()
            }
        }
    }

    fn invoke_builtin(
        &mut self,
        name: &str,
        result_type: &str,
        args: Vec<ValueId>,
        span: Span,
        deferred: bool,
    ) -> ValueId {
        let opcode = if name == "panic" {
            if deferred {
                "go.defer.panic".to_owned()
            } else {
                "go.panic".to_owned()
            }
        } else if deferred {
            format!("go.defer.builtin.{name}")
        } else {
            format!("go.builtin.{name}")
        };
        match name {
            "panic" => {
                self.emit(
                    span,
                    Spec::new(opcode)
                        .args(args)
                        .effects(EffectMask::certain(EffectMask::RAISE))
                        .results(0)
                        .no_split(),
                );
                if self.in_cleanup {
                    let _ = self.leave(FlowKind::Raise);
                } else if let Some(state) = self.state.take() {
                    let edge = self.arc(&state, FlowKind::Exception, None);
                    self.exception_edges.push(edge);
                }
                self.unbound
            }
            "recover" => {
                let emitted = self.emit(
                    span,
                    Spec::new(opcode)
                        .args(args)
                        .effects(EffectMask::possible(EffectMask::READ))
                        .results(1)
                        .result_type(""),
                );
                self.add_call_site(
                    emitted.inst,
                    Knowledge::Exact(vec![CallTarget {
                        symbol: "go.builtin.recover".into(),
                        function: None,
                        external_dep: None,
                    }]),
                );
                self.open_values.insert(emitted.value());
                emitted.value()
            }
            "make" | "new" | "append" => {
                let emitted = self.emit(
                    span,
                    Spec::new(opcode)
                        .args(args)
                        .results(1)
                        .result_type(result_type)
                        .allocation()
                        .no_split(),
                );
                self.add_call_site(
                    emitted.inst,
                    Knowledge::Exact(vec![CallTarget {
                        symbol: format!("go.builtin.{name}"),
                        function: None,
                        external_dep: None,
                    }]),
                );
                let value = emitted.value();
                if !result_type.is_empty() {
                    self.type_hints.insert(value, result_type.to_owned());
                    let base = result_type
                        .trim()
                        .trim_start_matches('*')
                        .split('[')
                        .next()
                        .unwrap_or("")
                        .to_owned();
                    if self.file.types.contains_key(&base)
                        && !self.file.is_interface(&base, self.src)
                    {
                        self.concrete.insert(value, base);
                    }
                } else {
                    self.open_values.insert(value);
                }
                value
            }
            "len" | "cap" | "min" | "max" | "complex" | "real" | "imag" => {
                let emitted = self.emit(
                    span,
                    Spec::new(opcode)
                        .args(args)
                        .effects(EffectMask::NONE)
                        .results(1)
                        .result_type(result_type),
                );
                self.add_call_site(
                    emitted.inst,
                    Knowledge::Exact(vec![CallTarget {
                        symbol: format!("go.builtin.{name}"),
                        function: None,
                        external_dep: None,
                    }]),
                );
                if !result_type.is_empty() {
                    self.type_hints
                        .insert(emitted.value(), result_type.to_owned());
                }
                emitted.value()
            }
            "copy" => {
                let emitted = self.emit(
                    span,
                    Spec::new(opcode)
                        .args(args)
                        .effects(EffectMask::possible(EffectMask::WRITE))
                        .results(1)
                        .result_type("int")
                        .no_split(),
                );
                self.add_call_site(
                    emitted.inst,
                    Knowledge::Exact(vec![CallTarget {
                        symbol: "go.builtin.copy".into(),
                        function: None,
                        external_dep: None,
                    }]),
                );
                emitted.value()
            }
            "delete" | "clear" => {
                let emitted = self.emit(
                    span,
                    Spec::new(opcode)
                        .args(args)
                        .effects(EffectMask::possible(EffectMask::WRITE))
                        .results(0)
                        .no_split(),
                );
                self.add_call_site(
                    emitted.inst,
                    Knowledge::Exact(vec![CallTarget {
                        symbol: format!("go.builtin.{name}"),
                        function: None,
                        external_dep: None,
                    }]),
                );
                self.unbound
            }
            "close" => {
                let emitted = self.emit(
                    span,
                    Spec::new(opcode)
                        .args(args)
                        .effects(EffectMask::possible(channel_bits()))
                        .results(0)
                        .no_split(),
                );
                self.add_call_site(
                    emitted.inst,
                    Knowledge::Exact(vec![CallTarget {
                        symbol: "go.builtin.close".into(),
                        function: None,
                        external_dep: None,
                    }]),
                );
                self.unbound
            }
            "print" | "println" => {
                let emitted = self.emit(
                    span,
                    Spec::new(opcode)
                        .args(args)
                        .effects(EffectMask::possible(
                            EffectMask::IO | EffectMask::EXTERNAL_CALL,
                        ))
                        .results(0),
                );
                self.add_call_site(
                    emitted.inst,
                    Knowledge::Exact(vec![CallTarget {
                        symbol: format!("go.builtin.{name}"),
                        function: None,
                        external_dep: None,
                    }]),
                );
                self.unbound
            }
            _ => {
                let emitted = self.emit(
                    span,
                    Spec::new(opcode)
                        .args(args)
                        .effects(EffectMask::NONE)
                        .results(1)
                        .result_type(result_type),
                );
                self.add_call_site(
                    emitted.inst,
                    Knowledge::Exact(vec![CallTarget {
                        symbol: format!("go.builtin.{name}"),
                        function: None,
                        external_dep: None,
                    }]),
                );
                if !result_type.is_empty() {
                    self.type_hints
                        .insert(emitted.value(), result_type.to_owned());
                }
                emitted.value()
            }
        }
    }

    pub fn lower_go_expression(&mut self, node: Node<'t>) {
        if self.state.is_none() {
            return;
        }
        if node.kind() == "call_expression" {
            let plan = self.prepare_call(node);
            let args = plan.args.clone();
            self.spawn_prepared(&plan, args);
            return;
        }
        let value = self.expression(node);
        self.emit(
            span(node),
            Spec::new("go.spawn")
                .args(vec![value])
                .effects(EffectMask::possible(barrier_bits()))
                .results(0)
                .no_split(),
        );
    }

    fn spawn_prepared(&mut self, plan: &CallPlan, mut args: Vec<ValueId>) {
        if self.state.is_none() {
            return;
        }
        match plan.kind.clone() {
            CallKind::Direct {
                targets,
                receiver_index,
                receiver_pointer,
            } => {
                if let Some(index) = receiver_index {
                    if let Some(&original) = args.get(index) {
                        if receiver_pointer {
                            let ty = self.type_text(original);
                            let passed = if !ty.trim().starts_with('*') {
                                let pointer = self.emit_inst_only(
                                    plan.span.clone(),
                                    "go.address",
                                    vec![original],
                                    EffectMask::NONE,
                                    "",
                                );
                                self.add_alias(original, pointer, AliasKind::Must);
                                pointer
                            } else {
                                original
                            };
                            args[index] = passed;
                        } else {
                            let ty = self.type_text(original);
                            let copy = self.emit_inst_only(
                                plan.span.clone(),
                                "go.receiver.copy",
                                vec![original],
                                EffectMask::NONE,
                                &ty,
                            );
                            self.add_alias(original, copy, AliasKind::Disjoint);
                            args[index] = copy;
                        }
                    }
                }
                let emitted = self.emit(
                    plan.span.clone(),
                    Spec::new("go.spawn")
                        .args(args)
                        .effects(EffectMask::possible(barrier_bits()))
                        .results(0)
                        .no_split(),
                );
                self.add_call_site(emitted.inst, Knowledge::Exact(targets));
            }
            CallKind::Builtin { name, .. } => {
                let emitted = self.emit(
                    plan.span.clone(),
                    Spec::new("go.spawn")
                        .args(args)
                        .effects(EffectMask::possible(barrier_bits()))
                        .results(0)
                        .no_split(),
                );
                self.add_call_site(
                    emitted.inst,
                    Knowledge::Exact(vec![CallTarget {
                        symbol: format!("go.builtin.{name}"),
                        function: None,
                        external_dep: None,
                    }]),
                );
            }
            CallKind::External { dep, symbol } => {
                let emitted = self.emit(
                    plan.span.clone(),
                    Spec::new("go.spawn")
                        .args(args)
                        .effects(EffectMask::possible(barrier_bits()))
                        .opaque(
                            OriginKind::ExternalModule,
                            format!("spawned external call {symbol} has no snapshot resolution"),
                        )
                        .results(0)
                        .dep(dep)
                        .no_split(),
                );
                if let Some(origin) = emitted.origin {
                    self.add_call_site(emitted.inst, Knowledge::Unknown(origin));
                }
            }
            CallKind::Dynamic { reason, kind, deps } => {
                let mut spec = Spec::new("go.spawn")
                    .args(args)
                    .effects(EffectMask::possible(barrier_bits()))
                    .opaque(kind, reason)
                    .results(0)
                    .no_split();
                for dep in deps {
                    spec = spec.dep(dep);
                }
                let emitted = self.emit(plan.span.clone(), spec);
                if let Some(origin) = emitted.origin {
                    self.add_call_site(emitted.inst, Knowledge::Unknown(origin));
                }
            }
        }
    }

    pub fn lower_defer_expression(&mut self, node: Node<'t>, defer_span: Span) {
        if self.state.is_none() {
            return;
        }
        if node.kind() != "call_expression" {
            let _ = self.expression(node);
            self.effect(
                defer_span,
                "go.defer.dynamic",
                vec![],
                EffectMask::possible(barrier_bits()),
            );
            return;
        }
        let plan = self.prepare_call(node);
        if self.state.is_none() {
            return;
        }
        if self.frames.iter().any(|frame| frame.looping) {
            self.dynamic_defer = true;
        }
        let index = self.deferred.len();
        let stack = self
            .state
            .as_ref()
            .and_then(|state| state.env.get("$stack").copied())
            .unwrap_or(self.unbound);
        let mut push_args = plan.args.clone();
        push_args.push(stack);
        let new_stack = self
            .emit(
                defer_span.clone(),
                Spec::new(format!("go.defer.push {index}"))
                    .args(push_args)
                    .results(1)
                    .result_type("stack")
                    .no_split(),
            )
            .value();
        if let Some(state) = self.state.as_mut() {
            state.env.insert("$stack".into(), new_stack);
        }
        self.deferred.push(DeferredCall {
            plan,
            span: defer_span,
        });
    }
}
