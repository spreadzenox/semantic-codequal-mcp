use super::*;

impl<'tree> Builder<'_, 'tree> {
    pub(super) fn statement(&mut self, n: Node<'tree>) {
        if self.state.is_none() {
            return;
        }
        match n.kind() {
            "program"
            | "statement_block"
            | "else_clause"
            | "finally_clause"
            | "expression_statement"
            | "ERROR" => {
                if n.kind() == "statement_block" {
                    self.enter(n)
                }
                for c in children(n) {
                    self.statement(c)
                }
            }
            "empty_statement"
            | "hash_bang_line"
            | "function_declaration"
            | "generator_function_declaration"
            | "function_signature"
            | "interface_declaration"
            | "type_alias_declaration"
            | "ambient_declaration" => {}
            "lexical_declaration" | "variable_declaration" => {
                for decl in children(n) {
                    if let Some(name) = field(decl, "name") {
                        let value = if let Some(rhs) = field(decl, "value") {
                            self.expression(rhs)
                        } else if n.kind() == "variable_declaration" {
                            continue;
                        } else {
                            self.undefined(span(decl))
                        };
                        self.store(name, value);
                        self.annotate_target(name, decl);
                    }
                }
            }
            "class_declaration" | "abstract_class_declaration" => {
                let v = self.expression(n);
                if let Some(name) = field(n, "name") {
                    self.store(name, v)
                }
            }
            "import_statement" => {
                if !token(n, "type") {
                    if let Some(s) = field(n, "source") {
                        let module = module_key(s, self.source);
                        if !self.external.contains_key(&module) {
                            self.import(n, &module, "*");
                        }
                    }
                }
            }
            "export_statement" => {
                if token(n, "type") || crate::type_syntax::type_star_export(n, self.source) {
                    return;
                }
                let mut args = vec![];
                if let Some(d) = field(n, "declaration") {
                    self.statement(d);
                    if let Some(name) = field(d, "name") {
                        args.push(self.load(name))
                    }
                    for decl in children(d).filter(|c| c.kind() == "variable_declarator") {
                        if let Some(name) = field(decl, "name") {
                            if let Some(v) = self.lookup(name) {
                                args.push(v)
                            }
                        }
                    }
                } else if let Some(s) = field(n, "source") {
                    args.push(self.import(n, &module_key(s, self.source), "*"))
                } else if let Some(v) = field(n, "value") {
                    args.push(self.expression(v))
                } else {
                    for c in children(n).flat_map(children) {
                        if let Some(name) = field(c, "name") {
                            args.push(self.load(name))
                        }
                    }
                }
                let op = if token(n, "default") {
                    "js.export.default"
                } else if field(n, "source").is_some() {
                    "js.reexport"
                } else {
                    "js.export"
                };
                self.effect(span(n), op, args, EffectMask::certain(EffectMask::WRITE))
            }
            "if_statement" => {
                let cond = self.field_value(n, "condition");
                self.branch_statements(
                    span(n),
                    cond,
                    |b| {
                        b.narrow(n, true);
                        if let Some(c) = field(n, "consequence") {
                            b.statement(c)
                        }
                    },
                    |b| {
                        b.narrow(n, false);
                        if let Some(c) = field(n, "alternative") {
                            b.statement(c)
                        }
                    },
                )
            }
            "labeled_statement" | "for_statement" | "for_in_statement" | "while_statement"
            | "do_statement" | "switch_statement" => self.region(n),
            "break_statement" | "continue_statement" => {
                let cont = n.kind() == "continue_statement";
                let label = field(n, "label").map(|l| text(l, self.source));
                let idx = self.loops.iter().rposition(|f| {
                    (!cont || f.iteration)
                        && label.map_or(f.breakable, |l| f.labels.iter().any(|s| s == l))
                });
                if let Some(i) = idx {
                    self.transfer(
                        if cont {
                            Transfer::Continue(i)
                        } else {
                            Transfer::Break(i)
                        },
                        span(n),
                    )
                } else {
                    self.opaque(n, "js.invalid_transfer", vec![], OriginKind::PartialParse);
                }
            }
            "try_statement" => self.try_statement(n),
            "return_statement" => {
                let v = children(n).next().map(|x| self.expression(x));
                self.return_value(span(n), v)
            }
            "throw_statement" => {
                let args = children(n).map(|x| self.expression(x)).collect();
                self.raise(span(n), args)
            }
            _ => {
                self.expression(n);
            }
        }
    }

    fn branch(&mut self, at: &Span, value: ValueId) -> (Incoming, Incoming) {
        let test = self
            .emit(at.clone(), Spec::new("js.truth", vec![value]))
            .value();
        self.ir.values[test as usize].types = Knowledge::Exact(TypeSet::closed(["bool"]));
        self.effect(at.clone(), "js.branch", vec![test], EffectMask::NONE);
        let yes = self.guard("eq", test);
        let no = self.guard("ne", test);
        let state = self.state.take().unwrap();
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
        let (yes_edge, no_edge) = self.branch(&at, value);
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

    fn region(&mut self, mut n: Node<'tree>) {
        let mut labels = vec![];
        while n.kind() == "labeled_statement" {
            if let Some(label) = field(n, "label") {
                labels.push(text(label, self.source).to_owned())
            }
            let Some(body) = field(n, "body") else { return };
            n = body;
        }
        let iteration = matches!(
            n.kind(),
            "for_statement" | "for_in_statement" | "while_statement" | "do_statement"
        );
        self.loops.push(LoopFrame {
            iteration,
            labels,
            breakable: iteration || n.kind() == "switch_statement",
            breaks: vec![],
            continues: vec![],
            cleanup_depth: self.cleanups.len(),
        });
        if iteration {
            self.iteration(n)
        } else if n.kind() == "switch_statement" {
            self.switch(n)
        } else {
            self.statement(n)
        }
        let mut exits = self.loops.pop().unwrap().breaks;
        exits.extend(self.leave(FlowKind::Normal));
        self.state = self.merge(exits, &span(n));
    }

    fn switch(&mut self, n: Node<'tree>) {
        let v = self.field_value(n, "value");
        let Some(body) = field(n, "body") else { return };
        self.enter(body);
        let at = span(n);
        let cases: Vec<_> = children(body).collect();
        let mut targets: Vec<Vec<Incoming>> = cases.iter().map(|_| vec![]).collect();
        let mut default = None;
        // Test in source order, only using default if every test failed.
        for (i, c) in cases.iter().enumerate() {
            if let Some(test) = field(*c, "value") {
                let rhs = self.expression(test);
                let cmp = self
                    .emit(span(test), Spec::new("js.binary.===", vec![v, rhs]))
                    .value();
                let (yes, no) = self.branch(&span(test), cmp);
                targets[i].push(yes);
                self.state = self.merge(vec![no], &at);
            } else {
                default = Some(i)
            }
        }
        let unmatched = self.leave(FlowKind::Normal).unwrap();
        if let Some(i) = default {
            targets[i].push(unmatched)
        } else {
            self.loops.last_mut().unwrap().breaks.push(unmatched)
        }
        for (case, mut edges) in cases.into_iter().zip(targets) {
            edges.extend(self.leave(FlowKind::Normal));
            self.state = self.merge(edges, &span(case));
            for c in children(case).filter(|c| Some(*c) != field(case, "value")) {
                self.statement(c)
            }
        }
    }

    fn iteration(&mut self, n: Node<'tree>) {
        let at = span(n);
        self.enter(n);
        if let Some(init) = field(n, "initializer") {
            self.statement(init)
        }
        let iterator = if n.kind() == "for_in_statement" {
            let rhs = self.field_value(n, "right");
            let op = if token(n, "of") {
                "js.for.of"
            } else {
                "js.for.in"
            };
            Some(self.opaque(n, op, vec![rhs], OriginKind::DynamicCall))
        } else {
            None
        };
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
            env.insert(name.clone(), current);
            phis.push((name, index));
        }
        self.state = Some(State { block: header, env });

        let post = n.kind() == "do_statement";
        if !post {
            let item = iterator.map(|iter| {
                let step = self.opaque(n, "js.iterator.next", vec![iter], OriginKind::DynamicCall);
                if token(n, "await") {
                    self.suspend(at.clone(), "js.await", vec![step])
                } else {
                    step
                }
            });
            let cond = if let Some(step) = item {
                Some(
                    self.emit(at.clone(), Spec::new("js.iterator.available", vec![step]))
                        .value(),
                )
            } else {
                field(n, "condition")
                    .filter(|c| c.kind() != "empty_statement")
                    .map(|c| self.expression(c))
            };
            if let Some(test) = cond {
                let (yes, no) = self.branch(&at, test);
                self.loops.last_mut().unwrap().breaks.push(no);
                self.state = self.merge(vec![yes], &at);
                self.narrow(n, true);
            }
            if let (Some(left), Some(step)) = (field(n, "left"), item) {
                let val = self.opaque(
                    n,
                    "js.iterator.value",
                    vec![step],
                    OriginKind::DynamicAttribute,
                );
                self.store(left, val);
            }
        }
        if let Some(body) = field(n, "body") {
            self.statement(body)
        }
        let mut next = std::mem::take(&mut self.loops.last_mut().unwrap().continues);
        next.extend(self.leave(FlowKind::Normal));
        self.state = self.merge(next, &at);
        if self.state.is_none() {
            return;
        }
        if let Some(incr) = field(n, "increment") {
            self.expression(incr);
        }
        let back = if post {
            let test = self.field_value(n, "condition");
            let (yes, no) = self.branch(&at, test);
            self.loops.last_mut().unwrap().breaks.push(no);
            yes
        } else {
            self.leave(FlowKind::Normal).unwrap()
        };
        self.connect(std::slice::from_ref(&back), header);
        for (name, index) in phis {
            let phi = &mut self.ir.blocks[header as usize].insts[index];
            phi.phi_inputs.push(PhiInput {
                cfg_edge: back.edge,
                value: back.env.get(&name).copied().unwrap_or(self.unbound),
            });
        }
    }

    pub(super) fn return_value(&mut self, at: Span, value: Option<ValueId>) {
        let value = value.unwrap_or_else(|| self.undefined(at.clone()));
        self.state_mut().env.insert(EXIT.into(), value);
        self.transfer(Transfer::Return, at)
    }
    fn transfer(&mut self, transfer: Transfer, at: Span) {
        let cleanup_depth = match transfer {
            Transfer::Return => 0,
            Transfer::Break(i) | Transfer::Continue(i) => self.loops[i].cleanup_depth,
        };
        if self.cleanups.len() > cleanup_depth {
            let args = if transfer == Transfer::Return {
                vec![self.state_mut().env[EXIT]]
            } else {
                vec![]
            };
            let opcode = match transfer {
                Transfer::Return => "js.return.pending",
                Transfer::Break(_) => "js.break.pending",
                Transfer::Continue(_) => "js.continue.pending",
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
                self.effect(at, "js.return", vec![value], EffectMask::NONE);
                self.leave(FlowKind::Return);
            }
            Transfer::Break(i) | Transfer::Continue(i) => {
                let opcode = if transfer == Transfer::Break(i) {
                    "js.break"
                } else {
                    "js.continue"
                };
                self.effect(at, opcode, vec![], EffectMask::NONE);
                let edge = self.leave(FlowKind::Normal).expect("reachable transfer");
                let active_loop = &mut self.loops[i];
                if transfer == Transfer::Break(i) {
                    active_loop.breaks.push(edge);
                } else {
                    active_loop.continues.push(edge);
                }
            }
        }
    }

    fn raise(&mut self, at: Span, args: Vec<ValueId>) {
        self.effect(at, "js.raise", args, EffectMask::certain(EffectMask::RAISE));
        if let Some(edge) = self.leave(FlowKind::Raise) {
            self.capture_exception(edge);
        }
    }

    pub(super) fn suspend(&mut self, at: Span, opcode: &str, args: Vec<ValueId>) -> ValueId {
        let effects = if opcode == "js.yield" {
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
        let cleanup = field(node, "finalizer");
        let handler = field(node, "handler");
        if cleanup.is_some() {
            self.cleanups.push(BTreeMap::new());
            self.catches.push(vec![])
        }
        if handler.is_some() {
            self.catches.push(vec![])
        }
        let at = span(node);
        if handler.is_some() {
            // A try body can raise from operations our abstract effects do not
            // model individually; keep the catch handler reachable so its
            // instructions and nested definitions are lowered.
            self.effect(
                at.clone(),
                "js.try.enter",
                vec![],
                EffectMask::possible(EffectMask::RAISE),
            );
        }
        if let Some(body) = field(node, "body") {
            self.statement(body)
        }
        let kind = if cleanup.is_some() {
            FlowKind::Finally
        } else {
            FlowKind::Normal
        };
        let mut normal: Vec<_> = self.leave(kind).into_iter().collect();
        if let Some(c) = handler {
            let caught = self.catches.pop().unwrap();
            self.state = self.merge(caught, &at);
            if self.state.is_some() {
                self.enter(c);
                let error = self.emit(span(c), Spec::new("js.catch", vec![])).value();
                if let Some(param) = field(c, "parameter") {
                    self.store(param, error)
                }
                if let Some(body) = field(c, "body") {
                    self.statement(body)
                }
                normal.extend(self.leave(kind));
            }
        }
        if let Some(cleanup) = cleanup {
            let mut pending = self.cleanups.pop().expect("finally transfers");
            let exceptional = self.catches.pop().expect("finally exceptions");
            self.state = self.merge(exceptional, &at);
            if self.state.is_some() {
                let error = self
                    .emit(at.clone(), Spec::new("js.exception.current", vec![]))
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
}
