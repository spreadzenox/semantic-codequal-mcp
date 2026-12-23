use super::*;
use crate::scope::fields;

impl<'tree> Builder<'_, 'tree> {
    pub(super) fn statement(&mut self, node: Node<'tree>) {
        if self.state.is_none() {
            return;
        }
        match node.kind() {
            "module" | "block" | "ERROR" => {
                for child in children(node) {
                    self.statement(child);
                }
            }
            "expression_statement" => {
                for expression in children(node) {
                    self.expression(expression);
                }
            }
            "assignment" | "augmented_assignment" => {
                self.assignment(node);
            }
            "function_definition" | "class_definition" => {
                self.define(node, &[]);
            }
            "decorated_definition" => {
                if let Some(definition) = node.child_by_field_name("definition") {
                    let decorators: Vec<_> = children(node)
                        .filter(|child| child.kind() == "decorator")
                        .collect();
                    self.define(definition, &decorators);
                }
            }
            "import_statement" | "import_from_statement" => self.import(node),
            "if_statement" => {
                let alternatives: Vec<_> = fields(node, "alternative").collect();
                self.if_branch(node, &alternatives);
            }
            "for_statement" | "while_statement" => self.loop_statement(node),
            "break_statement" => self.transfer(Transfer::Break, span(node)),
            "continue_statement" => self.transfer(Transfer::Continue, span(node)),
            "try_statement" => self.try_statement(node),
            "with_statement" => {
                let items: Vec<_> = children(node)
                    .find(|child| child.kind() == "with_clause")
                    .into_iter()
                    .flat_map(children)
                    .collect();
                self.with_items(node, &items);
            }
            "return_statement" => {
                let value = children(node).next().map(|value| self.expression(value));
                self.return_value(span(node), value);
            }
            "raise_statement" => {
                let args = children(node).map(|child| self.expression(child)).collect();
                self.raise(span(node), args);
            }
            "delete_statement" => children(node).for_each(|target| self.remove(target)),
            "global_statement" | "nonlocal_statement" | "pass_statement" => {
                let opcode = match node.kind() {
                    "global_statement" => "py.global",
                    "nonlocal_statement" => "py.nonlocal",
                    _ => "py.pass",
                };
                let names = children(node).map(|name| self.literal_name(name)).collect();
                self.effect(span(node), opcode, names, EffectMask::NONE);
            }
            _ if node.is_missing() => {}
            _ => {
                self.expression(node);
            }
        }
    }

    fn if_branch(&mut self, node: Node<'tree>, remaining: &[Node<'tree>]) {
        let condition = self.field_value(node, "condition");
        self.branch_statements(
            span(node),
            condition,
            |yes| {
                if let Some(consequence) = node.child_by_field_name("consequence") {
                    yes.statement(consequence);
                }
            },
            |no| {
                if let Some((alternative, tail)) = remaining.split_first() {
                    if alternative.kind() == "elif_clause" {
                        no.if_branch(*alternative, tail);
                    } else if let Some(block) =
                        children(*alternative).find(|child| child.kind() == "block")
                    {
                        no.statement(block);
                    }
                }
            },
        );
    }

    fn branch(&mut self, at: &Span, value: ValueId, checked: bool) -> (Incoming, Incoming) {
        let value = if checked {
            value
        } else {
            let primitive = matches!(&self.ir.values[value as usize].types, Knowledge::Exact(types)
                if !types.open && types.atoms.iter().all(|atom| matches!(atom.as_str(),
                    "builtins.bool" | "builtins.int" | "builtins.NoneType" | "builtins.float" | "builtins.str"
                    | "builtins.list" | "builtins.dict" | "builtins.tuple" | "builtins.set")));
            let result = if primitive {
                self.emit(at.clone(), Spec::new("py.truth", vec![value]))
                    .value()
            } else {
                self.dynamic_value(
                    at.clone(),
                    "py.truth",
                    vec![value],
                    OriginKind::DynamicCall,
                    "truth test may call __bool__ or __len__",
                )
            };
            self.ir.values[result as usize].types =
                Knowledge::Exact(TypeSet::closed(["builtins.bool"]));
            result
        };
        self.effect(at.clone(), "py.branch", vec![value], EffectMask::NONE);
        let yes = self.guard("py.truth", value);
        let no = self.guard("py.falsy", value);
        let state = self.state.take().expect("reachable branch");
        (
            self.arc(&state, FlowKind::True, Some(yes)),
            self.arc(&state, FlowKind::False, Some(no)),
        )
    }

    pub(super) fn branch_statements(
        &mut self,
        at: Span,
        value: ValueId,
        yes: impl FnOnce(&mut Self),
        no: impl FnOnce(&mut Self),
    ) {
        let (yes_edge, no_edge) = self.branch(&at, value, false);
        self.state = self.merge(vec![yes_edge], &at);
        yes(self);
        let yes_exit = self.leave(FlowKind::Normal);
        self.state = self.merge(vec![no_edge], &at);
        no(self);
        let no_exit = self.leave(FlowKind::Normal);
        self.state = self.merge(yes_exit.into_iter().chain(no_exit).collect(), &at);
    }

    pub(super) fn select(
        &mut self,
        at: Span,
        value: ValueId,
        yes: impl FnOnce(&mut Self) -> ValueId,
        no: impl FnOnce(&mut Self) -> ValueId,
    ) -> ValueId {
        let saved = self.state_mut().env.get(EXIT).copied();
        self.branch_statements(
            at,
            value,
            |builder| {
                let value = yes(builder);
                builder.state_mut().env.insert(EXIT.into(), value);
            },
            |builder| {
                let value = no(builder);
                builder.state_mut().env.insert(EXIT.into(), value);
            },
        );
        let value = self
            .state_mut()
            .env
            .remove(EXIT)
            .expect("expression branch result");
        if let Some(saved) = saved {
            self.state_mut().env.insert(EXIT.into(), saved);
        }
        value
    }

    fn loop_statement(&mut self, node: Node<'tree>) {
        let at = span(node);
        let asynchronous = node.child(0).is_some_and(|child| child.kind() == "async");
        let iterator = if node.kind() == "for_statement" {
            let values = vec![self.field_value(node, "right")];
            Some(if asynchronous {
                self.dynamic_value(
                    at.clone(),
                    "py.aiter",
                    values,
                    OriginKind::DynamicCall,
                    "async iterator acquisition",
                )
            } else {
                self.iterator(at.clone(), values)
            })
        } else {
            None
        };
        self.loop_region(
            at.clone(),
            |builder| {
                if let Some(iterator) = iterator {
                    builder.iter_step(at.clone(), iterator, asynchronous)
                } else {
                    (builder.field_value(node, "condition"), None)
                }
            },
            |builder, item| {
                if let (Some(target), Some(item)) = (node.child_by_field_name("left"), item) {
                    builder.store(target, item);
                }
                if let Some(body) = node.child_by_field_name("body") {
                    builder.statement(body);
                }
            },
            |builder| {
                if let Some(alternative) = node.child_by_field_name("alternative") {
                    if let Some(block) = children(alternative).find(|child| child.kind() == "block")
                    {
                        builder.statement(block);
                    }
                }
            },
        );
    }

    pub(super) fn iterator(&mut self, at: Span, args: Vec<ValueId>) -> ValueId {
        self.dynamic_value(
            at,
            "py.iter",
            args,
            OriginKind::DynamicCall,
            "iteration may invoke Python iterator hooks",
        )
    }

    pub(super) fn iter_step(
        &mut self,
        at: Span,
        iterator: ValueId,
        asynchronous: bool,
    ) -> (ValueId, Option<ValueId>) {
        if asynchronous {
            let pending = self.dynamic_value(
                at.clone(),
                "py.async_iter.next",
                vec![iterator],
                OriginKind::DynamicCall,
                "async iterator can run user code",
            );
            let item = self.suspend(at.clone(), "py.await", vec![pending]);
            let present = self
                .emit(at, Spec::new("py.async_iter.available", vec![item]))
                .value();
            return (present, Some(item));
        }
        let mut spec = Spec::new("py.iter.next", vec![iterator])
            .effects(EffectMask::OPAQUE)
            .opaque(
                OriginKind::DynamicCall,
                "iteration step may mutate or raise; exhaustion is the false branch",
            );
        spec.results = 2;
        let results = self.emit(at, spec);
        self.ir.values[results.values[0] as usize].types =
            Knowledge::Exact(TypeSet::closed(["builtins.bool"]));
        (results.values[0], Some(results.values[1]))
    }

    pub(super) fn loop_region(
        &mut self,
        at: Span,
        test: impl FnOnce(&mut Self) -> (ValueId, Option<ValueId>),
        body: impl FnOnce(&mut Self, Option<ValueId>),
        else_body: impl FnOnce(&mut Self),
    ) {
        let Some(initial) = self.leave(FlowKind::Normal) else {
            return;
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
            if !name.starts_with('\0') {
                self.maybe_unbound.insert(current);
            }
            env.insert(name.clone(), current);
            phis.push((name, index));
        }
        self.state = Some(State { block: header, env });
        let (condition, item) = test(self);
        let (yes, no) = self.branch(&at, condition, item.is_some());
        self.state = self.merge(vec![yes], &at);
        self.loops.push(LoopFrame {
            breaks: vec![],
            continues: vec![],
            cleanup_depth: self.cleanups.len(),
        });
        body(self, item);
        let mut loops = self.loops.pop().expect("active loop");
        loops.continues.extend(self.leave(FlowKind::Normal));
        self.connect(&loops.continues, header);
        for (name, index) in phis {
            let phi = &mut self.ir.blocks[header as usize].insts[index];
            for edge in &loops.continues {
                phi.phi_inputs.push(PhiInput {
                    cfg_edge: edge.edge,
                    value: edge.env.get(&name).copied().unwrap_or(self.unbound),
                });
            }
        }
        self.state = self.merge(vec![no], &at);
        else_body(self);
        loops.breaks.extend(self.leave(FlowKind::Normal));
        self.state = self.merge(loops.breaks, &at);
    }

    pub(super) fn return_value(&mut self, at: Span, value: Option<ValueId>) {
        let value = value.unwrap_or_else(|| {
            let value = self.emit(at.clone(), Spec::new("py.none", vec![])).value();
            self.ir.values[value as usize].types =
                Knowledge::Exact(TypeSet::closed(["builtins.NoneType"]));
            value
        });
        self.state_mut().env.insert(EXIT.into(), value);
        self.transfer(Transfer::Return, at);
    }

    fn transfer(&mut self, transfer: Transfer, at: Span) {
        let cleanup_depth = if transfer == Transfer::Return {
            0
        } else if let Some(active_loop) = self.loops.last() {
            active_loop.cleanup_depth
        } else {
            self.dynamic_value(
                at,
                "py.invalid_loop_transfer",
                vec![],
                OriginKind::PartialParse,
                "break or continue outside a loop",
            );
            return;
        };
        if self.cleanups.len() > cleanup_depth {
            let args = if transfer == Transfer::Return {
                vec![self.state_mut().env[EXIT]]
            } else {
                vec![]
            };
            let opcode = match transfer {
                Transfer::Return => "py.return.pending",
                Transfer::Break => "py.break.pending",
                Transfer::Continue => "py.continue.pending",
            };
            self.effect(at, opcode, args, EffectMask::NONE);
            let edge = self.leave(FlowKind::Finally).expect("reachable transfer");
            self.cleanups
                .last_mut()
                .expect("cleanup is active")
                .entry(transfer)
                .or_default()
                .push(edge);
            return;
        }
        match transfer {
            Transfer::Return => {
                let value = self.state_mut().env[EXIT];
                self.effect(at, "py.return", vec![value], EffectMask::NONE);
                self.leave(FlowKind::Return);
            }
            Transfer::Break | Transfer::Continue => {
                let opcode = if transfer == Transfer::Break {
                    "py.break"
                } else {
                    "py.continue"
                };
                self.effect(at, opcode, vec![], EffectMask::NONE);
                let edge = self.leave(FlowKind::Normal).expect("reachable transfer");
                let active_loop = self.loops.last_mut().expect("matching loop");
                if transfer == Transfer::Break {
                    active_loop.breaks.push(edge);
                } else {
                    active_loop.continues.push(edge);
                }
            }
        }
    }

    fn raise(&mut self, at: Span, args: Vec<ValueId>) {
        self.effect(at, "py.raise", args, EffectMask::certain(EffectMask::RAISE));
        if let Some(edge) = self.leave(FlowKind::Raise) {
            self.capture_exception(edge);
        }
    }

    pub(super) fn suspend(&mut self, at: Span, opcode: &str, args: Vec<ValueId>) -> ValueId {
        let effects = if opcode == "py.yield" {
            EffectMask::certain(EffectMask::SUSPEND)
        } else {
            EffectMask::OPAQUE.then(&EffectMask::certain(EffectMask::SUSPEND))
        };
        let value = self
            .emit(at.clone(), Spec::new(opcode, args).effects(effects))
            .value();
        let state = self.state.take().expect("reachable suspension");
        self.arc(&state, FlowKind::Yield, None);
        let exception = self.arc(&state, FlowKind::Exception, None);
        self.capture_exception(exception);
        let resume = self.arc(&state, FlowKind::Resume, None);
        self.state = self.merge(vec![resume], &at);
        value
    }

    fn try_statement(&mut self, node: Node<'tree>) {
        let clauses: Vec<_> = children(node).collect();
        let handlers: Vec<_> = clauses
            .iter()
            .copied()
            .filter(|child| child.kind() == "except_clause")
            .collect();
        let otherwise = clauses
            .iter()
            .copied()
            .find(|child| child.kind() == "else_clause")
            .and_then(clause_body);
        let cleanup = clauses
            .iter()
            .copied()
            .find(|child| child.kind() == "finally_clause")
            .and_then(clause_body);
        if cleanup.is_some() {
            self.cleanups.push(BTreeMap::new());
            self.catches.push(vec![]);
        }
        if !handlers.is_empty() {
            self.catches.push(vec![]);
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.statement(body);
        }
        let caught = if handlers.is_empty() {
            vec![]
        } else {
            self.catches.pop().expect("try body handler")
        };
        if let Some(body) = otherwise {
            self.statement(body);
        }
        let at = span(node);
        let normal_kind = if cleanup.is_some() {
            FlowKind::Finally
        } else {
            FlowKind::Normal
        };
        let mut normal: Vec<_> = self.leave(normal_kind).into_iter().collect();
        self.state = self.merge(caught, &at);
        if self.state.is_some() {
            normal.extend(self.handlers(&handlers, &at, normal_kind));
        }
        if let Some(cleanup) = cleanup {
            let mut pending = self.cleanups.pop().expect("finally transfers");
            let exceptional = self.catches.pop().expect("finally exceptions");
            self.state = self.merge(exceptional, &at);
            if self.state.is_some() {
                let error = self
                    .emit(at.clone(), Spec::new("py.exception.current", vec![]))
                    .value();
                self.statement(cleanup);
                if self.state.is_some() {
                    self.raise(at.clone(), vec![error]);
                }
            }
            for (transfer, origins) in std::mem::take(&mut pending) {
                self.state = self.merge(origins, &at);
                self.statement(cleanup);
                if self.state.is_some() {
                    self.transfer(transfer, at.clone());
                }
            }
            self.state = self.merge(normal, &at);
            self.statement(cleanup);
        } else {
            self.state = self.merge(normal, &at);
        }
    }

    fn handlers(
        &mut self,
        handlers: &[Node<'tree>],
        at: &Span,
        normal_kind: FlowKind,
    ) -> Vec<Incoming> {
        let error = self
            .emit(at.clone(), Spec::new("py.exception.current", vec![]))
            .value();
        let mut normal = vec![];
        for &handler in handlers {
            let mut alias = handler.child_by_field_name("alias");
            let mut types = vec![error];
            for filter in fields(handler, "value") {
                if filter.kind() == "as_pattern" {
                    alias = filter.child_by_field_name("alias");
                    if let Some(value) = children(filter).next() {
                        types.push(self.expression(value));
                    }
                } else {
                    types.push(self.expression(filter));
                }
            }
            let reroute = if types.len() > 1 {
                let condition = self.dynamic_value(
                    span(handler),
                    "py.exception.match",
                    types,
                    OriginKind::DynamicCall,
                    "exception type expression or subclass check can raise",
                );
                let (matches, misses) = self.branch(&span(handler), condition, true);
                self.state = self.merge(vec![matches], at);
                Some(misses)
            } else {
                None
            };
            self.handler_suite(handler, alias, error);
            normal.extend(self.leave(normal_kind));
            let Some(reroute) = reroute else {
                return normal;
            };
            self.state = self.merge(vec![reroute], at);
        }
        if self.state.is_some() {
            self.raise(at.clone(), vec![error]);
        }
        normal
    }

    fn handler_suite(&mut self, handler: Node<'tree>, alias: Option<Node<'tree>>, error: ValueId) {
        let name = alias.and_then(|alias| {
            if alias.kind() == "identifier" {
                Some(alias)
            } else {
                children(alias).find(|child| child.kind() == "identifier")
            }
        });
        if let Some(name) = name {
            self.store(name, error);
            self.cleanups.push(BTreeMap::new());
            self.catches.push(vec![]);
        }
        if let Some(body) = clause_body(handler) {
            self.statement(body);
        }
        let Some(name) = name else {
            return;
        };
        let at = span(name);
        let normal = self.leave(FlowKind::Normal);
        let transfers = self.cleanups.pop().expect("handler alias transfers");
        let exceptions = self.catches.pop().expect("handler alias exceptions");
        self.state = self.merge(exceptions, &at);
        if self.state.is_some() {
            let exception = self
                .emit(at.clone(), Spec::new("py.exception.current", vec![]))
                .value();
            self.clear_exception_alias(name);
            self.raise(at.clone(), vec![exception]);
        }
        for (transfer, origins) in transfers {
            self.state = self.merge(origins, &at);
            self.clear_exception_alias(name);
            self.transfer(transfer, at.clone());
        }
        self.state = self.merge(normal.into_iter().collect(), &at);
        if self.state.is_some() {
            self.clear_exception_alias(name);
        }
    }

    fn clear_exception_alias(&mut self, name: Node<'tree>) {
        let symbol = text(name, self.source).to_owned();
        let external = self.unit.globals.contains(&symbol) || self.unit.nonlocals.contains(&symbol);
        let mutable = external
            || self.unit.id == 0
            || self.unit.node.kind() == "class_definition"
            || self.unit.writable_cells.contains(&symbol);
        let label = self.literal_name(name);
        let effects = if mutable {
            EffectMask::certain(EffectMask::WRITE)
        } else {
            EffectMask::NONE
        };
        self.effect(
            span(name),
            "py.exception.clear_binding",
            vec![label],
            effects,
        );
        if !external {
            let unbound = self.unbound;
            self.state_mut().env.insert(symbol, unbound);
        }
    }

    fn with_items(&mut self, node: Node<'tree>, items: &[Node<'tree>]) {
        let Some((item, rest)) = items.split_first() else {
            if let Some(body) = node.child_by_field_name("body") {
                self.statement(body);
            }
            return;
        };
        let at = span(*item);
        let value = item.child_by_field_name("value");
        let alias = value
            .filter(|value| value.kind() == "as_pattern")
            .and_then(|value| value.child_by_field_name("alias"));
        let manager = value
            .and_then(|value| {
                if alias.is_some() {
                    children(value).next()
                } else {
                    Some(value)
                }
            })
            .map_or(self.unbound, |value| self.expression(value));
        let asynchronous = node.child(0).is_some_and(|child| child.kind() == "async");
        let exit = self.dynamic_value(
            at.clone(),
            if asynchronous {
                "py.with.aexit_method"
            } else {
                "py.with.exit_method"
            },
            vec![manager],
            OriginKind::DynamicAttribute,
            "capture the special exit method before entering the context",
        );
        let mut entered = self.dynamic_value(
            at.clone(),
            if asynchronous {
                "py.with.aenter"
            } else {
                "py.with.enter"
            },
            vec![manager],
            OriginKind::DynamicCall,
            "context-manager enter dispatch",
        );
        if asynchronous {
            entered = self.suspend(at.clone(), "py.await", vec![entered]);
        }
        self.cleanups.push(BTreeMap::new());
        self.catches.push(vec![]);
        if let Some(alias) = alias {
            self.store(alias, entered);
        }
        self.with_items(node, rest);
        let normal = self.leave(FlowKind::Finally);
        let transfers = self.cleanups.pop().expect("context-manager transfers");
        let exceptions = self.catches.pop().expect("context-manager exceptions");
        let mut done = vec![];
        self.state = self.merge(exceptions, &at);
        if self.state.is_some() {
            let error = self
                .emit(at.clone(), Spec::new("py.exception.current", vec![]))
                .value();
            let suppressed = self.with_exit(at.clone(), asynchronous, vec![exit, manager, error]);
            let (yes, no) = self.branch(&at, suppressed, false);
            done.push(yes);
            self.state = self.merge(vec![no], &at);
            self.raise(at.clone(), vec![error]);
        }
        for (transfer, entries) in transfers {
            self.state = self.merge(entries, &at);
            self.with_exit(at.clone(), asynchronous, vec![exit, manager]);
            self.transfer(transfer, at.clone());
        }
        self.state = self.merge(normal.into_iter().collect(), &at);
        if self.state.is_some() {
            self.with_exit(at.clone(), asynchronous, vec![exit, manager]);
            done.extend(self.leave(FlowKind::Normal));
        }
        self.state = self.merge(done, &at);
    }

    fn with_exit(&mut self, at: Span, asynchronous: bool, args: Vec<ValueId>) -> ValueId {
        let opcode = if asynchronous {
            "py.with.aexit"
        } else {
            "py.with.exit"
        };
        let value = self.dynamic_value(
            at.clone(),
            opcode,
            args,
            OriginKind::DynamicCall,
            "context-manager exit dispatch",
        );
        if asynchronous {
            self.suspend(at, "py.await", vec![value])
        } else {
            value
        }
    }
}

fn clause_body(node: Node<'_>) -> Option<Node<'_>> {
    node.child_by_field_name("body")
        .or_else(|| children(node).find(|child| child.kind() == "block"))
}
