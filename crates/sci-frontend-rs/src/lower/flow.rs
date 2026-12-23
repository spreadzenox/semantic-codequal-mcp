//! Control flow lowering: blocks, scopes and drops, patterns, branches,
//! loops, early exits and the `?` operator.

use super::*;
use crate::scope::{binder_nodes, has_token, use_tree};
use crate::types::Resolved;

impl<'tree> Builder<'_, 'tree> {
    // ----- scopes, slots and drops -------------------------------------------------

    pub(super) fn push_scope(&mut self) {
        self.scopes.push(Scope::default());
    }

    pub(super) fn pop_scope(&mut self, at: Span) {
        let scope = self.scopes.pop().expect("balanced scopes");
        if self.state.is_some() {
            self.drop_slots(&scope.declared, at);
            if let Some(state) = self.state.as_mut() {
                for key in &scope.declared {
                    state.env.remove(key);
                    state.moved.remove(key);
                }
            }
        }
        for (name, previous) in scope.restore.into_iter().rev() {
            match previous {
                Some(key) => self.names.insert(name, key),
                None => self.names.remove(&name),
            };
        }
    }

    pub(super) fn declare(
        &mut self,
        name: &str,
        value: ValueId,
        mutable: bool,
        ty: Ty,
        at: Span,
    ) -> String {
        let key = format!("{name}#{}", self.next_slot);
        self.next_slot += 1;
        let ty = if ty == Ty::Unknown {
            self.ty(value)
        } else {
            ty
        };
        if ty != Ty::Unknown {
            self.tys.entry(value).or_insert_with(|| ty.clone());
        }
        self.slots.insert(
            key.clone(),
            Slot {
                name: name.to_owned(),
                mutable,
                ty,
                span: at,
            },
        );
        let previous = self.names.insert(name.to_owned(), key.clone());
        let scope = self.scopes.last_mut().expect("active scope");
        scope.restore.push((name.to_owned(), previous));
        scope.declared.push(key.clone());
        if let Some(state) = self.state.as_mut() {
            state.env.insert(key.clone(), value);
            state.moved.remove(&key);
        }
        key
    }

    /// Run drop glue for every slot of the scopes deeper than `depth`,
    /// innermost first, without leaving those scopes (early exits).
    pub(super) fn drop_to_depth(&mut self, depth: usize, at: Span) {
        // Innermost scope first; within a scope, reverse declaration order.
        let keys: Vec<String> = self.scopes[depth.min(self.scopes.len())..]
            .iter()
            .rev()
            .flat_map(|scope| scope.declared.iter().rev().cloned())
            .collect();
        for key in keys.iter() {
            self.drop_slots(std::slice::from_ref(key), at.clone());
        }
    }

    fn drop_slots(&mut self, keys: &[String], at: Span) {
        for key in keys.iter().rev() {
            if self.state.is_none() {
                return;
            }
            let state = self.state.as_ref().expect("reachable");
            let Some(&value) = state.env.get(key) else {
                continue;
            };
            let moved = state.moved.get(key).copied();
            if moved == Some(true) {
                continue;
            }
            let Some(slot) = self.slots.get(key).cloned() else {
                continue;
            };
            let ty = if slot.ty == Ty::Unknown {
                self.ty(value)
            } else {
                slot.ty
            };
            if ty == Ty::Unknown && !self.produced.contains(&value) {
                // Uninferred non-produced values (pattern parts, captures) are
                // owned by a value whose own drop is modelled.
                continue;
            }
            let glue = self.units.table.drop_glue(&ty, 0);
            let opcode = if moved == Some(false) {
                "rs.drop.flagged"
            } else {
                "rs.drop"
            };
            let at = Span {
                file: at.file,
                start: at.start.max(slot.span.start).min(at.end),
                end: at.end,
            };
            match glue {
                Some(None) => {}
                Some(Some(drop_fn)) => {
                    let emitted = self.emit(
                        at,
                        Spec::new(opcode, vec![value])
                            .effects(EffectMask::OPAQUE)
                            .results(0),
                    );
                    let symbol = self.units.items[drop_fn as usize].name.clone();
                    self.ir.calls.push(CallSite {
                        inst: emitted.inst,
                        targets: Knowledge::Exact(vec![CallTarget {
                            symbol,
                            function: Some(drop_fn),
                            external_dep: None,
                        }]),
                    });
                }
                None => {
                    let reason = match ty.atom() {
                        Some(atom) => format!("drop glue of {atom} may run Drop impls"),
                        None => format!("drop glue of {} has an uninferred type", slot.name),
                    };
                    let emitted = self.emit(
                        at,
                        Spec::new(opcode, vec![value])
                            .effects(EffectMask::OPAQUE)
                            .opaque(OriginKind::DynamicCall, reason)
                            .results(0),
                    );
                    self.ir.calls.push(CallSite {
                        inst: emitted.inst,
                        targets: Knowledge::Unknown(emitted.origin.expect("drop origin")),
                    });
                }
            }
        }
    }

    /// Mark a by-value use of a place. Non-`Copy` locals are moved.
    pub(super) fn consume(&mut self, node: Node<'tree>, value: ValueId) -> ValueId {
        let node = strip_parens(node);
        let key = match node.kind() {
            "identifier" | "self" => self.names.get(self.text(node)).cloned(),
            _ => None,
        };
        let Some(key) = key else {
            return value;
        };
        if self.state.is_none() {
            return value;
        }
        let ty = self
            .slots
            .get(&key)
            .map_or(Ty::Unknown, |slot| slot.ty.clone());
        match self.units.table.is_copy(&ty) {
            Some(true) => value,
            Some(false) => {
                let moved = self.pure(span(node), "rs.move", vec![value]);
                self.alias(value, moved, AliasKind::Must);
                self.set_ty(moved, ty, false);
                self.state_mut().moved.insert(key, true);
                moved
            }
            None => {
                // Possibly moved: the drop at scope exit becomes flag-guarded.
                let state = self.state_mut();
                state.moved.entry(key).or_insert(false);
                value
            }
        }
    }

    // ----- blocks and statements ------------------------------------------------------

    pub(super) fn block_value(&mut self, node: Node<'tree>) -> ValueId {
        if self.state.is_none() {
            return self.unit_value;
        }
        let label = children(node)
            .find(|child| child.kind() == "label")
            .map(|label| self.text(label).to_owned());
        if let Some(label) = label {
            let result = self.fresh_key("block");
            self.loops.push(LoopFrame {
                label: Some(label),
                breaks: vec![],
                continues: None,
                scope_depth: self.scopes.len(),
                result: result.clone(),
            });
            let value = self.plain_block(node);
            if let Some(state) = self.state.as_mut() {
                state.env.insert(result.clone(), value);
            }
            let mut frame = self.loops.pop().expect("labeled block frame");
            frame.breaks.extend(self.leave(FlowKind::Normal));
            self.state = self.merge(frame.breaks, &span(node));
            return self.take_result(&result);
        }
        self.plain_block(node)
    }

    fn plain_block(&mut self, node: Node<'tree>) -> ValueId {
        self.push_scope();
        let statements: Vec<_> = children(node)
            .filter(|child| child.kind() != "label")
            .collect();
        let mut value = self.unit_value;
        for (index, statement) in statements.iter().enumerate() {
            if self.state.is_none() {
                break;
            }
            let last = index + 1 == statements.len();
            // A block-like expression in statement position without `;` is the tail.
            let tail = if last && is_expression(statement.kind()) {
                Some(*statement)
            } else if last
                && statement.kind() == "expression_statement"
                && !has_token(*statement, ";")
            {
                children(*statement).next()
            } else {
                None
            };
            if let Some(tail) = tail {
                let result = self.expression(tail);
                value = self.consume(tail, result);
            } else {
                self.statement(*statement);
            }
        }
        self.pop_scope(span_for_end(&span(node)));
        if self.state.is_none() {
            return self.unit_value;
        }
        value
    }

    pub(super) fn take_result(&mut self, key: &str) -> ValueId {
        let unit = self.unit_value;
        self.state
            .as_mut()
            .and_then(|state| state.env.remove(key))
            .unwrap_or(unit)
    }

    pub(super) fn statement(&mut self, node: Node<'tree>) {
        if self.state.is_none() {
            return;
        }
        match node.kind() {
            "expression_statement" => {
                for child in children(node) {
                    self.expression(child);
                }
            }
            "let_declaration" => self.let_declaration(node),
            "use_declaration" => self.use_declaration(node),
            "empty_statement" | "attribute_item" | "inner_attribute_item" => {}
            "const_item" | "static_item" => self.const_item(node),
            kind if crate::scope::item_boundary(kind) => {}
            "ERROR" => {
                for child in children(node) {
                    self.statement(child);
                }
            }
            _ => {
                self.expression(node);
            }
        }
    }

    pub(super) fn module_items(&mut self, node: Node<'tree>) {
        for item in children(node) {
            if self.state.is_none() {
                return;
            }
            match item.kind() {
                "use_declaration" => self.use_declaration(item),
                "const_item" | "static_item" => self.const_item(item),
                "mod_item" => {
                    if let Some(body) = item.child_by_field_name("body") {
                        self.module_items(body);
                    } else {
                        let name = item
                            .child_by_field_name("name")
                            .map_or("", |name| self.text(name))
                            .to_owned();
                        let dep = self.dependency(&format!("mod:{name}"));
                        let mut spec = Spec::new("rs.mod.external", vec![])
                            .effects(EffectMask::NONE)
                            .opaque(
                                OriginKind::ExternalModule,
                                format!("module {name} is defined in another file"),
                            );
                        spec.deps.push(dep);
                        self.emit(span(item), spec);
                    }
                }
                "struct_item" | "enum_item" | "union_item" | "type_item" | "trait_item"
                | "impl_item" | "function_item" | "macro_definition" => {
                    let opcode = match item.kind() {
                        "struct_item" => "rs.item.struct",
                        "enum_item" => "rs.item.enum",
                        "union_item" => "rs.item.union",
                        "type_item" => "rs.item.type",
                        "trait_item" => "rs.item.trait",
                        "impl_item" => "rs.item.impl",
                        "function_item" => "rs.item.fn",
                        _ => "rs.item.macro",
                    };
                    let label = item
                        .child_by_field_name("name")
                        .or_else(|| item.child_by_field_name("type"))
                        .map_or(String::new(), |name| self.text(name).to_owned());
                    let value = self.pure(span(item), opcode, vec![]);
                    let expr = self.symbolic(opcode, vec![], None, Some(label), None);
                    self.ir.values[value as usize].expr = Knowledge::Exact(expr);
                    if item.kind() == "impl_item" {
                        // Associated consts may hold closures; they are lowered as units.
                        if let Some(body) = item.child_by_field_name("body") {
                            for inner in children(body).filter(|c| c.kind() == "const_item") {
                                self.const_item(inner);
                            }
                        }
                    }
                }
                "expression_statement" | "macro_invocation" | "ERROR" => self.statement(item),
                _ => {}
            }
        }
    }

    fn const_item(&mut self, node: Node<'tree>) {
        let Some(value_node) = node.child_by_field_name("value") else {
            return;
        };
        let value = self.expression(value_node);
        if self.state.is_none() {
            return;
        }
        let is_static = node.kind() == "static_item";
        let name = node
            .child_by_field_name("name")
            .map_or(String::new(), |name| self.text(name).to_owned());
        let opcode = if is_static {
            "rs.static.init"
        } else {
            "rs.const.init"
        };
        let bound = self.pure(span(node), opcode, vec![value]);
        let expr = self.symbolic(opcode, vec![], None, Some(name), None);
        self.ir.values[bound as usize].expr = Knowledge::Exact(expr);
        self.alias(value, bound, AliasKind::Must);
        if let Some(ty) = node.child_by_field_name("type") {
            let ty = self.parse_type(ty);
            self.set_ty(bound, ty, false);
        }
    }

    fn use_declaration(&mut self, node: Node<'tree>) {
        let Some(argument) = node.child_by_field_name("argument") else {
            return;
        };
        let mut entries = vec![];
        use_tree(argument, self.source, &[], &mut entries);
        for entry in entries {
            let joined = entry.path.join("::");
            let label = if entry.alias == "*" {
                format!("{joined}::*")
            } else if entry.path.last() == Some(&entry.alias) {
                joined.clone()
            } else {
                format!("{joined} as {}", entry.alias)
            };
            let local = matches!(
                entry.path.first().map(String::as_str),
                Some("crate" | "self" | "super")
            ) || self
                .units
                .table
                .resolve(&self.unit.scope, &self.unit.module, &entry.path)
                .is_some_and(|resolved| !matches!(resolved, Resolved::External(_)));
            let value = if local {
                self.pure(span(node), "rs.use", vec![])
            } else {
                let root = entry.path.first().cloned().unwrap_or_default();
                let dep = self.dependency(&root);
                let mut spec = Spec::new("rs.use.external", vec![]).opaque(
                    OriginKind::ExternalModule,
                    format!("use {label} resolves outside this file"),
                );
                spec.deps.push(dep);
                self.emit(span(node), spec).value()
            };
            let expr = self.symbolic("rs.use", vec![], None, Some(label), None);
            if local {
                self.ir.values[value as usize].expr = Knowledge::Exact(expr);
            }
        }
    }

    fn let_declaration(&mut self, node: Node<'tree>) {
        let at = span(node);
        let declared = node
            .child_by_field_name("type")
            .map(|ty| self.parse_type(ty));
        let value = match node.child_by_field_name("value") {
            Some(init) => {
                let value = self.expression(init);
                self.consume(init, value)
            }
            None => self.pure(at.clone(), "rs.uninit", vec![]),
        };
        if self.state.is_none() {
            return;
        }
        let ty = declared.unwrap_or_else(|| self.ty(value));
        let mutable = children(node).any(|child| child.kind() == "mutable_specifier");
        let Some(pattern) = node.child_by_field_name("pattern") else {
            return;
        };
        if let Some(alternative) = node.child_by_field_name("alternative") {
            if let Some(test) = self.pattern_test(pattern, value) {
                let (yes, no) = self.branch(&at, test);
                self.state = self.merge(vec![no], &at);
                self.block_value(alternative);
                if self.state.is_some() {
                    // `let ... else` requires a diverging block.
                    self.effect(
                        at.clone(),
                        "rs.let_else.diverge",
                        vec![],
                        EffectMask::certain(EffectMask::DIVERGE),
                    );
                    self.leave(FlowKind::Raise);
                }
                self.state = self.merge(vec![yes], &at);
            }
        }
        self.bind_pattern(pattern, value, ty, mutable);
    }

    // ----- patterns -------------------------------------------------------------------

    fn is_binder(&self, node: Node<'_>) -> bool {
        match node.kind() {
            "identifier" => {
                let name = self.text(node);
                !name.starts_with(|c: char| c.is_uppercase())
                    && !matches!(
                        self.resolve_item(&[name.to_owned()]),
                        Some(Resolved::Const(..) | Resolved::Variant(..))
                    )
            }
            _ => true,
        }
    }

    pub(super) fn bind_pattern(
        &mut self,
        pattern: Node<'tree>,
        value: ValueId,
        ty: Ty,
        mutable: bool,
    ) {
        if self.state.is_none() {
            return;
        }
        let at = span(pattern);
        match pattern.kind() {
            "identifier" if self.is_binder(pattern) => {
                let name = self.text(pattern).to_owned();
                self.declare(&name, value, mutable, ty, at);
            }
            "self" => {
                self.declare("self", value, mutable, ty, at);
            }
            "mut_pattern" => {
                if let Some(inner) = children(pattern).find(|c| c.kind() != "mutable_specifier") {
                    self.bind_pattern(inner, value, ty, true);
                }
            }
            "ref_pattern" => {
                let mutable_ref = has_token(pattern, "mut")
                    || children(pattern).any(|c| c.kind() == "mutable_specifier");
                let borrowed = self.borrow_value(at, value, None, mutable_ref);
                if let Some(inner) = children(pattern).find(|c| c.kind() != "mutable_specifier") {
                    let inner_ty = Ty::Ref {
                        mutable: mutable_ref,
                        inner: Box::new(ty),
                    };
                    self.bind_pattern(inner, borrowed, inner_ty, false);
                }
            }
            "tuple_pattern" if matches!(ty, Ty::Tuple(_)) => {
                let Ty::Tuple(items) = ty else { unreachable!() };
                let parts: Vec<_> = children(pattern).collect();
                if parts.len() == items.len() {
                    for (index, (part, item_ty)) in parts.into_iter().zip(items).enumerate() {
                        let element = self.pure(span(part), "rs.tuple.get", vec![value]);
                        let index_expr =
                            self.symbolic("literal", vec![], None, Some(index.to_string()), None);
                        let base = self.value_expr(value);
                        let expr =
                            self.symbolic("rs.field", vec![base, index_expr], None, None, None);
                        self.ir.values[element as usize].expr = Knowledge::Exact(expr);
                        self.alias(value, element, AliasKind::May);
                        self.set_ty(element, item_ty.clone(), false);
                        self.bind_pattern(part, element, item_ty, mutable);
                    }
                } else {
                    self.destructure(pattern, value, mutable);
                }
            }
            "tuple_struct_pattern" if self.wrapped_part(pattern, &ty).is_some() => {
                let part_ty = self.wrapped_part(pattern, &ty).expect("checked");
                let Some(inner) =
                    children(pattern).find(|c| Some(*c) != pattern.child_by_field_name("type"))
                else {
                    return;
                };
                let part = self.pure(span(inner), "rs.pattern.payload", vec![value]);
                self.alias(value, part, AliasKind::May);
                self.set_ty(part, part_ty.clone(), false);
                self.bind_pattern(inner, part, part_ty, mutable);
            }
            _ => self.destructure(pattern, value, mutable),
        }
    }

    /// Payload type of `Some(p)`, `Ok(p)` and `Err(p)` patterns on known
    /// `Option`/`Result` scrutinees (through references: binding mode `ref`).
    fn wrapped_part(&self, pattern: Node<'_>, ty: &Ty) -> Option<Ty> {
        let name = pattern.child_by_field_name("type").map(|t| self.text(t))?;
        if children(pattern).count() != 2 {
            return None;
        }
        let (by_ref, base) = match ty {
            Ty::Ref { mutable, inner } => (Some(*mutable), inner.deref()),
            other => (None, other),
        };
        let Ty::External { args, .. } = base else {
            return None;
        };
        let index = match (base.head()?, name) {
            ("Option", "Some") | ("Result", "Ok") => 0,
            ("Result", "Err") => 1,
            _ => return None,
        };
        let part = args.get(index)?.clone();
        Some(match by_ref {
            Some(mutable) => Ty::Ref {
                mutable,
                inner: Box::new(part),
            },
            None => part,
        })
    }

    fn destructure(&mut self, pattern: Node<'tree>, value: ValueId, mutable: bool) {
        let binders: Vec<_> = binder_nodes(pattern)
            .into_iter()
            .filter(|node| self.is_binder(*node))
            .collect();
        if binders.is_empty() {
            return;
        }
        let emitted = self.emit(
            span(pattern),
            Spec::new("rs.pattern.bind", vec![value]).results(binders.len()),
        );
        for (binder, part) in binders.into_iter().zip(emitted.values) {
            self.alias(value, part, AliasKind::May);
            let name = self.text(binder).to_owned();
            let expr = self.symbolic("rs.pattern.binding", vec![], None, Some(name.clone()), None);
            self.ir.values[part as usize].expr = Knowledge::Exact(expr);
            let binder_mut = mutable || within(binder, pattern, "mut_pattern");
            self.declare(&name, part, binder_mut, Ty::Unknown, span(binder));
        }
    }

    pub(super) fn irrefutable(&self, pattern: Node<'_>) -> bool {
        match pattern.kind() {
            "identifier" => self.is_binder(pattern),
            "mut_pattern" | "ref_pattern" | "reference_pattern" | "tuple_pattern"
            | "captured_pattern" | "slice_pattern" => {
                if pattern.kind() == "slice_pattern" {
                    return children(pattern).any(|c| c.kind() == "remaining_field_pattern")
                        && children(pattern).all(|c| self.irrefutable(c));
                }
                children(pattern).all(|child| self.irrefutable(child))
            }
            "mutable_specifier" | "remaining_field_pattern" | "self" => true,
            "struct_pattern" | "tuple_struct_pattern" => {
                let Some(ty) = pattern.child_by_field_name("type") else {
                    return false;
                };
                let path = crate::types::segments(ty, self.source);
                let is_struct = matches!(
                    self.resolve_item(&path),
                    Some(Resolved::Type(local)) if self.units.table.types[&local].kind == "struct"
                ) || (path.len() == 1 && path[0] == "Self");
                is_struct
                    && children(pattern)
                        .filter(|child| Some(*child) != Some(ty))
                        .all(|child| match child.kind() {
                            "field_pattern" => child
                                .child_by_field_name("pattern")
                                .is_none_or(|inner| self.irrefutable(inner)),
                            _ => self.irrefutable(child),
                        })
            }
            _ => false,
        }
    }

    /// The boolean test of a refutable pattern, or `None` when it always matches.
    pub(super) fn pattern_test(&mut self, pattern: Node<'tree>, value: ValueId) -> Option<ValueId> {
        if self.irrefutable(pattern) || self.state.is_none() {
            return None;
        }
        let at = span(pattern);
        let literal = matches!(
            pattern.kind(),
            "integer_literal"
                | "float_literal"
                | "boolean_literal"
                | "char_literal"
                | "string_literal"
                | "negative_literal"
        );
        if literal {
            let constant = self.literal(pattern);
            let test = self.pure(at, "rs.pattern.eq", vec![value, constant]);
            let left = self.value_expr(value);
            let right = self.value_expr(constant);
            let expr = self.symbolic("eq", vec![left, right], None, None, None);
            self.ir.values[test as usize].expr = Knowledge::Exact(expr);
            self.set_exact(test, "bool");
            self.tys.insert(test, Ty::Prim("bool".into()));
            return Some(test);
        }
        let test = self.pure(at, "rs.pattern.test", vec![value]);
        self.set_exact(test, "bool");
        self.tys.insert(test, Ty::Prim("bool".into()));
        Some(test)
    }

    // ----- branches -------------------------------------------------------------------

    pub(super) fn branch(&mut self, at: &Span, value: ValueId) -> (Incoming, Incoming) {
        let is_bool = matches!(&self.ir.values[value as usize].types,
            Knowledge::Exact(types) if !types.open && types.atoms == ["bool"]);
        let value = if is_bool {
            value
        } else {
            let truth = self.pure(at.clone(), "rs.truth", vec![value]);
            self.set_exact(truth, "bool");
            self.tys.insert(truth, Ty::Prim("bool".into()));
            truth
        };
        self.effect(at.clone(), "rs.branch", vec![value], EffectMask::NONE);
        let leaf = self.symbolic("value", vec![], Some(value), None, None);
        let yes = self.constraint(leaf);
        let negated = self.symbolic("not", vec![leaf], None, None, None);
        let no = self.constraint(negated);
        let state = self.state.take().expect("reachable branch");
        (
            self.arc(&state, FlowKind::True, Some(yes)),
            self.arc(&state, FlowKind::False, Some(no)),
        )
    }

    /// Lower an `if`/`while` condition (including `let` chains). Leaves the
    /// builder on the true path and returns the false edges.
    pub(super) fn condition(&mut self, node: Node<'tree>) -> Vec<Incoming> {
        if self.state.is_none() {
            return vec![];
        }
        let at = span(node);
        match node.kind() {
            "let_condition" => {
                let value = node
                    .child_by_field_name("value")
                    .map_or(self.unit_value, |value| self.expression(value));
                let Some(pattern) = node.child_by_field_name("pattern") else {
                    return vec![];
                };
                if self.state.is_none() {
                    return vec![];
                }
                let mut falses = vec![];
                if let Some(test) = self.pattern_test(pattern, value) {
                    let (yes, no) = self.branch(&at, test);
                    self.state = self.merge(vec![yes], &at);
                    falses.push(no);
                }
                let ty = self.ty(value);
                self.bind_pattern(pattern, value, ty, false);
                falses
            }
            "let_chain" => {
                let mut falses = vec![];
                for child in children(node) {
                    falses.extend(self.condition(child));
                    if self.state.is_none() {
                        break;
                    }
                }
                falses
            }
            "binary_expression"
                if node
                    .child_by_field_name("operator")
                    .is_some_and(|op| op.kind() == "&&") =>
            {
                let mut falses = node
                    .child_by_field_name("left")
                    .map_or(vec![], |left| self.condition(left));
                if self.state.is_some() {
                    if let Some(right) = node.child_by_field_name("right") {
                        falses.extend(self.condition(right));
                    }
                }
                falses
            }
            "parenthesized_expression" => match children(node).next() {
                Some(inner) => self.condition(inner),
                None => vec![],
            },
            _ => {
                let value = self.expression(node);
                if self.state.is_none() {
                    return vec![];
                }
                let (yes, no) = self.branch(&at, value);
                self.state = self.merge(vec![yes], &at);
                vec![no]
            }
        }
    }

    pub(super) fn if_expression(&mut self, node: Node<'tree>) -> ValueId {
        let at = span(node);
        let result = self.fresh_key("if");
        self.push_scope();
        let falses = match node.child_by_field_name("condition") {
            Some(condition) => self.condition(condition),
            None => vec![],
        };
        if self.state.is_some() {
            let value = node
                .child_by_field_name("consequence")
                .map_or(self.unit_value, |block| self.block_value(block));
            if let Some(state) = self.state.as_mut() {
                state.env.insert(result.clone(), value);
            }
        }
        self.pop_scope(span_for_end(&at));
        let mut exits: Vec<_> = self.leave(FlowKind::Normal).into_iter().collect();
        self.state = self.merge(falses, &at);
        if self.state.is_some() {
            let alternative = node
                .child_by_field_name("alternative")
                .and_then(|clause| children(clause).next());
            let value = match alternative {
                Some(branch) if branch.kind() == "if_expression" => self.if_expression(branch),
                Some(branch) => self.block_value(branch),
                None => self.unit_value,
            };
            if let Some(state) = self.state.as_mut() {
                state.env.insert(result.clone(), value);
            }
            exits.extend(self.leave(FlowKind::Normal));
        }
        self.state = self.merge(exits, &at);
        self.take_result(&result)
    }

    pub(super) fn match_expression(&mut self, node: Node<'tree>) -> ValueId {
        let at = span(node);
        let scrutinee_node = node.child_by_field_name("value");
        let scrutinee = scrutinee_node.map_or(self.unit_value, |value| self.expression(value));
        let result = self.fresh_key("match");
        let arms: Vec<_> = node
            .child_by_field_name("body")
            .into_iter()
            .flat_map(children)
            .filter(|arm| arm.kind() == "match_arm")
            .collect();
        let scrutinee_ty = self.ty(scrutinee);
        let mut exits = vec![];
        for (index, arm) in arms.iter().enumerate() {
            if self.state.is_none() {
                break;
            }
            let arm_at = span(*arm);
            let pattern_node = arm.child_by_field_name("pattern");
            let guard = pattern_node.and_then(|p| p.child_by_field_name("condition"));
            let pattern = pattern_node.and_then(|p| children(p).find(|c| Some(*c) != guard));
            let last = index + 1 == arms.len();
            self.push_scope();
            let mut falses = vec![];
            if let Some(pattern) = pattern {
                if !last {
                    if let Some(test) = self.pattern_test(pattern, scrutinee) {
                        let (yes, no) = self.branch(&arm_at, test);
                        self.state = self.merge(vec![yes], &arm_at);
                        falses.push(no);
                    }
                }
                self.bind_pattern(pattern, scrutinee, scrutinee_ty.clone(), false);
            }
            if let Some(guard) = guard {
                falses.extend(self.condition(guard));
            }
            if self.state.is_some() {
                let value = match arm.child_by_field_name("value") {
                    Some(body) => {
                        let value = self.expression(body);
                        self.consume(body, value)
                    }
                    None => self.unit_value,
                };
                if let Some(state) = self.state.as_mut() {
                    state.env.insert(result.clone(), value);
                }
            }
            self.pop_scope(span_for_end(&arm_at));
            exits.extend(self.leave(FlowKind::Normal));
            self.state = self.merge(falses, &arm_at);
        }
        if self.state.is_some() {
            // Exhaustiveness is checked by rustc; our pattern tests are opaque.
            self.effect(
                at.clone(),
                "rs.match.exhausted",
                vec![scrutinee],
                EffectMask::certain(EffectMask::DIVERGE),
            );
            self.leave(FlowKind::Raise);
        }
        self.state = self.merge(exits, &at);
        self.take_result(&result)
    }

    // ----- loops ----------------------------------------------------------------------

    fn label_of(&self, node: Node<'_>) -> Option<String> {
        children(node)
            .find(|child| child.kind() == "label")
            .map(|label| self.text(label).to_owned())
    }

    fn loop_region(
        &mut self,
        at: Span,
        label: Option<String>,
        test: impl FnOnce(&mut Self) -> Vec<Incoming>,
        body: impl FnOnce(&mut Self),
    ) -> ValueId {
        let Some(initial) = self.leave(FlowKind::Normal) else {
            return self.unit_value;
        };
        let header = self.block();
        self.connect(std::slice::from_ref(&initial), header);
        let mut env = Env::new();
        let mut phis = vec![];
        for (name, value) in initial.env {
            let (index, current) = self.phi(
                header,
                &at,
                vec![PhiInput {
                    cfg_edge: initial.edge,
                    value,
                }],
            );
            env.insert(name.clone(), current);
            phis.push((name, index));
        }
        self.state = Some(State {
            block: header,
            env,
            moved: initial.moved,
        });
        let result = self.fresh_key("loop");
        self.loops.push(LoopFrame {
            label,
            breaks: vec![],
            continues: Some(vec![]),
            scope_depth: self.scopes.len(),
            result: result.clone(),
        });
        let exits = test(self);
        body(self);
        let mut frame = self.loops.pop().expect("active loop");
        let mut continues = frame.continues.take().unwrap_or_default();
        continues.extend(self.leave(FlowKind::Normal));
        self.connect(&continues, header);
        let unit = self.unit_value;
        for (name, index) in phis {
            let phi = &mut self.ir.blocks[header as usize].insts[index];
            for edge in &continues {
                phi.phi_inputs.push(PhiInput {
                    cfg_edge: edge.edge,
                    value: edge.env.get(&name).copied().unwrap_or(unit),
                });
            }
        }
        let mut leaving = exits;
        leaving.extend(frame.breaks);
        self.state = self.merge(leaving, &at);
        self.take_result(&result)
    }

    pub(super) fn loop_expression(&mut self, node: Node<'tree>) -> ValueId {
        let label = self.label_of(node);
        let body = node.child_by_field_name("body");
        self.loop_region(
            span(node),
            label,
            |_| vec![],
            |builder| {
                if let Some(body) = body {
                    builder.block_value(body);
                }
            },
        )
    }

    pub(super) fn while_expression(&mut self, node: Node<'tree>) -> ValueId {
        let label = self.label_of(node);
        let at = span(node);
        let condition = node.child_by_field_name("condition");
        let body = node.child_by_field_name("body");
        let depth = self.scopes.len();
        self.loop_region(
            at.clone(),
            label,
            |builder| {
                builder.push_scope();
                condition.map_or(vec![], |condition| builder.condition(condition))
            },
            |builder| {
                if let Some(body) = body {
                    builder.block_value(body);
                }
                while builder.scopes.len() > depth {
                    builder.pop_scope(span_for_end(&at));
                }
            },
        );
        self.unit_value
    }

    pub(super) fn for_expression(&mut self, node: Node<'tree>) -> ValueId {
        let label = self.label_of(node);
        let at = span(node);
        let Some(iterable_node) = node.child_by_field_name("value") else {
            return self.unit_value;
        };
        let iterable = self.expression(iterable_node);
        let iterable = self.consume(iterable_node, iterable);
        if self.state.is_none() {
            return self.unit_value;
        }
        let range = strip_parens(iterable_node).kind() == "range_expression";
        let iterator = if range {
            let value = self.pure(span(iterable_node), "rs.range.into_iter", vec![iterable]);
            let ty = self.ty(iterable);
            self.set_ty(value, ty, false);
            value
        } else {
            let emitted = self.emit(
                span(iterable_node),
                Spec::new("rs.iter.into_iter", vec![iterable])
                    .effects(EffectMask::OPAQUE)
                    .opaque(
                        OriginKind::DynamicCall,
                        "IntoIterator::into_iter dispatch is not resolved",
                    ),
            );
            self.alias(iterable, emitted.value(), AliasKind::May);
            self.ir.calls.push(CallSite {
                inst: emitted.inst,
                targets: Knowledge::Unknown(emitted.origin.clone().expect("origin")),
            });
            emitted.value()
        };
        let key = self.fresh_key("iter");
        self.state_mut().env.insert(key.clone(), iterator);
        let pattern = node.child_by_field_name("pattern");
        let body = node.child_by_field_name("body");
        let depth = self.scopes.len();
        self.loop_region(
            at.clone(),
            label,
            |builder| {
                let current = builder.state_mut().env[&key];
                let mut spec = Spec::new("rs.iter.next", vec![current]).results(3);
                spec.local = Some((current, current));
                spec.effects = EffectMask::certain(EffectMask::WRITE);
                if !range {
                    spec.effects = spec.effects.then(&EffectMask::OPAQUE);
                    spec = spec.opaque(
                        OriginKind::DynamicCall,
                        "Iterator::next may run user code; exhaustion is the false branch",
                    );
                }
                let emitted = builder.emit(at.clone(), spec);
                let (next, present, item) =
                    (emitted.values[0], emitted.values[1], emitted.values[2]);
                if !range {
                    builder.ir.calls.push(CallSite {
                        inst: emitted.inst,
                        targets: Knowledge::Unknown(emitted.origin.clone().expect("origin")),
                    });
                }
                if builder.state.is_none() {
                    return vec![];
                }
                builder.state_mut().env.insert(key.clone(), next);
                builder.set_exact(present, "bool");
                builder.tys.insert(present, Ty::Prim("bool".into()));
                if range {
                    let element = match builder.ty(current) {
                        Ty::External { args, .. } => args.first().cloned().unwrap_or(Ty::Unknown),
                        _ => Ty::Unknown,
                    };
                    builder.set_ty(item, element, false);
                }
                builder.alias(current, item, AliasKind::May);
                let (yes, no) = builder.branch(&at, present);
                builder.state = builder.merge(vec![yes], &at);
                builder.push_scope();
                if let Some(pattern) = pattern {
                    let ty = builder.ty(item);
                    builder.bind_pattern(pattern, item, ty, false);
                }
                vec![no]
            },
            |builder| {
                if let Some(body) = body {
                    builder.block_value(body);
                }
                while builder.scopes.len() > depth {
                    builder.pop_scope(span_for_end(&at));
                }
            },
        );
        self.unit_value
    }

    /// `break 'label` targets loops and labeled blocks; plain `break` the innermost loop.
    fn find_frame(&self, label: Option<&str>) -> Option<usize> {
        self.loops.iter().rposition(|frame| match label {
            Some(label) => frame.label.as_deref() == Some(label),
            None => frame.continues.is_some(),
        })
    }

    pub(super) fn break_expression(&mut self, node: Node<'tree>) -> ValueId {
        let at = span(node);
        let label = self.label_of(node);
        let value = match children(node).find(|child| child.kind() != "label") {
            Some(expr) => {
                let value = self.expression(expr);
                self.consume(expr, value)
            }
            None => self.unit_value,
        };
        if self.state.is_none() {
            return self.unit_value;
        }
        let Some(index) = self.find_frame(label.as_deref()) else {
            return self.dynamic_value(
                at,
                "rs.invalid_break",
                vec![],
                OriginKind::PartialParse,
                "break outside a loop or labeled block",
            );
        };
        let depth = self.loops[index].scope_depth;
        self.drop_to_depth(depth, at.clone());
        if self.state.is_none() {
            return self.unit_value;
        }
        let result = self.loops[index].result.clone();
        self.state_mut().env.insert(result, value);
        self.effect(at, "rs.break", vec![value], EffectMask::NONE);
        let edge = self.leave(FlowKind::Normal).expect("reachable break");
        self.loops[index].breaks.push(edge);
        self.unit_value
    }

    pub(super) fn continue_expression(&mut self, node: Node<'tree>) -> ValueId {
        let at = span(node);
        let label = self.label_of(node);
        let index = self.loops.iter().rposition(|frame| {
            frame.continues.is_some()
                && label
                    .as_deref()
                    .is_none_or(|label| frame.label.as_deref() == Some(label))
        });
        let Some(index) = index else {
            return self.dynamic_value(
                at,
                "rs.invalid_continue",
                vec![],
                OriginKind::PartialParse,
                "continue outside a loop",
            );
        };
        let depth = self.loops[index].scope_depth;
        self.drop_to_depth(depth, at.clone());
        if self.state.is_none() {
            return self.unit_value;
        }
        self.effect(at, "rs.continue", vec![], EffectMask::NONE);
        let edge = self.leave(FlowKind::Normal).expect("reachable continue");
        self.loops[index]
            .continues
            .as_mut()
            .expect("loop frame")
            .push(edge);
        self.unit_value
    }

    pub(super) fn return_value(&mut self, at: Span, value: ValueId) {
        if self.state.is_none() {
            return;
        }
        self.drop_to_depth(0, at.clone());
        if self.state.is_none() {
            return;
        }
        self.effect(at, "rs.return", vec![value], EffectMask::NONE);
        self.leave(FlowKind::Return);
    }

    pub(super) fn return_expression(&mut self, node: Node<'tree>) -> ValueId {
        let value = match children(node).next() {
            Some(expr) => {
                let value = self.expression(expr);
                self.consume(expr, value)
            }
            None => self.unit_value,
        };
        self.return_value(span(node), value);
        self.unit_value
    }

    /// `expr?`: continue with the output or exit early with the residual.
    pub(super) fn try_expression(&mut self, node: Node<'tree>) -> ValueId {
        let at = span(node);
        let Some(inner) = children(node).next() else {
            return self.unit_value;
        };
        let value = self.expression(inner);
        let value = self.consume(inner, value);
        if self.state.is_none() {
            return self.unit_value;
        }
        let emitted = self.emit(
            at.clone(),
            Spec::new("rs.try.branch", vec![value]).results(3),
        );
        let (proceed, output, residual) = (emitted.values[0], emitted.values[1], emitted.values[2]);
        self.set_exact(proceed, "bool");
        self.tys.insert(proceed, Ty::Prim("bool".into()));
        self.alias(value, output, AliasKind::May);
        self.alias(value, residual, AliasKind::May);
        if let Ty::External { args, .. } = self.ty(value) {
            if matches!(self.ty(value).head(), Some("Option" | "Result")) {
                if let Some(inner) = args.first() {
                    self.set_ty(output, inner.clone(), false);
                }
            }
        }
        let (yes, no) = self.branch(&at, proceed);
        self.state = self.merge(vec![no], &at);
        let converted = self
            .emit(
                at.clone(),
                Spec::new("rs.try.from_residual", vec![residual]).effects(EffectMask::possible(
                    EffectMask::ALLOC | EffectMask::EXTERNAL_CALL | EffectMask::DYNAMIC,
                )),
            )
            .value();
        if let Some((key, _)) = self.try_frames.last() {
            let key = key.clone();
            self.state_mut().env.insert(key, converted);
            let edge = self.leave(FlowKind::Exception).expect("reachable residual");
            self.try_frames.last_mut().expect("try frame").1.push(edge);
        } else {
            self.return_value(at.clone(), converted);
        }
        self.state = self.merge(vec![yes], &at);
        output
    }

    pub(super) fn try_block(&mut self, node: Node<'tree>) -> ValueId {
        let at = span(node);
        let key = self.fresh_key("try");
        self.try_frames.push((key.clone(), vec![]));
        let value = children(node)
            .next()
            .map_or(self.unit_value, |block| self.block_value(block));
        if let Some(state) = self.state.as_mut() {
            state.env.insert(key.clone(), value);
        }
        let (_, mut exits) = self.try_frames.pop().expect("try frame");
        exits.extend(self.leave(FlowKind::Normal));
        self.state = self.merge(exits, &at);
        self.take_result(&key)
    }

    /// Diverge with a panic edge.
    pub(super) fn panic(
        &mut self,
        at: Span,
        args: Vec<ValueId>,
        origin: Option<(OriginKind, String)>,
    ) {
        let mut spec = Spec::new("rs.panic", args)
            .effects(EffectMask::certain(EffectMask::RAISE | EffectMask::DIVERGE))
            .results(0);
        spec.opaque = origin;
        spec.split = false;
        self.emit(at, spec);
        self.leave(FlowKind::Raise);
    }
}

pub(super) fn strip_parens(mut node: Node<'_>) -> Node<'_> {
    while node.kind() == "parenthesized_expression" {
        match children(node).next() {
            Some(inner) => node = inner,
            None => break,
        }
    }
    node
}

fn within(node: Node<'_>, root: Node<'_>, kind: &str) -> bool {
    let mut current = node.parent();
    while let Some(parent) = current {
        if parent.kind() == kind {
            return true;
        }
        if parent == root {
            return false;
        }
        current = parent.parent();
    }
    false
}

pub(super) fn is_expression(kind: &str) -> bool {
    !matches!(
        kind,
        "let_declaration"
            | "expression_statement"
            | "use_declaration"
            | "empty_statement"
            | "attribute_item"
            | "inner_attribute_item"
            | "const_item"
            | "static_item"
            | "label"
    ) && !crate::scope::item_boundary(kind)
}
