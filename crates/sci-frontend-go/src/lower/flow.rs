use super::*;
use tree_sitter::Node;

fn is_statement_kind(kind: &str) -> bool {
    matches!(
        kind,
        "statement_list"
            | "block"
            | "var_declaration"
            | "const_declaration"
            | "var_spec_list"
            | "var_spec"
            | "const_spec"
            | "short_var_declaration"
            | "assignment_statement"
            | "expression_statement"
            | "send_statement"
            | "receive_statement"
            | "inc_statement"
            | "dec_statement"
            | "go_statement"
            | "defer_statement"
            | "return_statement"
            | "if_statement"
            | "for_statement"
            | "expression_switch_statement"
            | "type_switch_statement"
            | "select_statement"
            | "break_statement"
            | "continue_statement"
            | "goto_statement"
            | "labeled_statement"
            | "fallthrough_statement"
            | "empty_statement"
            | "type_declaration"
            | "package_clause"
            | "import_declaration"
    )
}

fn local_decl_names(node: Node<'_>, src: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for child in children(node) {
        walk_decls(child, src, &mut out, true);
    }
    out
}

fn walk_decls(node: Node<'_>, src: &str, out: &mut BTreeSet<String>, top: bool) {
    if !top
        && matches!(
            node.kind(),
            "block"
                | "func_literal"
                | "function_declaration"
                | "method_declaration"
                | "if_statement"
                | "for_statement"
                | "expression_switch_statement"
                | "type_switch_statement"
                | "select_statement"
        )
    {
        return;
    }
    match node.kind() {
        "short_var_declaration" => {
            if let Some(left) = field(node, "left") {
                for target in expr_nodes(left) {
                    if target.kind() == "identifier" && text(target, src) != "_" {
                        out.insert(text(target, src).to_owned());
                    }
                }
            }
        }
        "var_spec" | "const_spec" => {
            for name in fields(node, "name") {
                let name = text(name, src).trim();
                if !name.is_empty() && name != "_" {
                    out.insert(name.to_owned());
                }
            }
        }
        _ => {}
    }
    for child in children(node) {
        walk_decls(child, src, out, false);
    }
}

fn init_decl_names(node: Node<'_>, src: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if matches!(
        node.kind(),
        "short_var_declaration" | "var_spec" | "const_spec"
    ) {
        walk_decls(node, src, &mut out, true);
    }
    out
}

fn range_define(c: Node<'_>, src: &str) -> bool {
    field(c, "left").is_some_and(|left| {
        field(c, "right").is_some_and(|right| {
            src.get(left.end_byte()..right.start_byte())
                .unwrap_or("")
                .contains(":=")
        })
    })
}

fn receive_define(node: Node<'_>, src: &str) -> bool {
    field(node, "left").is_some_and(|left| {
        field(node, "right").is_some_and(|right| {
            src.get(left.end_byte()..right.start_byte())
                .unwrap_or("")
                .contains(":=")
        })
    })
}

type SavedScope = BTreeMap<String, Option<ValueId>>;

impl<'a, 't> Builder<'a, 't> {
    pub fn initialize(&mut self) {
        let start = Span {
            end: self.ir.span.start,
            ..self.ir.span.clone()
        };
        // Parameters are values without defining instructions; receiver first.
        let mut receiver_param = None;
        if let Some((recv_name, recv_ty)) = self.unit.receiver.clone() {
            let value = self.param_value(&recv_ty);
            self.open_values.insert(value);
            receiver_param = Some((recv_name, recv_ty, value));
        }
        let params = self.unit.params.clone();
        for (name, ty) in params {
            let value = self.param_value(&ty);
            self.open_values.insert(value);
            if !name.is_empty() && name != "_" {
                if let Some(state) = self.state.as_mut() {
                    state.env.insert(name, value);
                }
            }
        }
        // Memory, defer stack and the unbound sentinel all dominate the body.
        let memory = self
            .emit(start.clone(), Spec::new("go.mem").results(1).no_split())
            .value();
        if let Some(state) = self.state.as_mut() {
            state.env.insert("$mem".into(), memory);
        }
        let stack = self
            .emit(
                start.clone(),
                Spec::new("go.defer.empty")
                    .results(1)
                    .result_type("stack")
                    .no_split(),
            )
            .value();
        if let Some(state) = self.state.as_mut() {
            state.env.insert("$stack".into(), stack);
        }
        let unbound = self
            .emit(start.clone(), Spec::new("go.unbound").results(1).no_split())
            .value();
        self.unbound = unbound;

        if let Some((recv_name, recv_ty, param)) = receiver_param {
            let (op, kind) = if recv_ty.trim_start_matches('*').len() != recv_ty.trim().len() {
                ("go.receiver.pointer", AliasKind::Must)
            } else {
                ("go.receiver.copy", AliasKind::Disjoint)
            };
            let local = self
                .emit(
                    start.clone(),
                    Spec::new(op)
                        .args(vec![param])
                        .results(1)
                        .result_type(recv_ty.as_str())
                        .no_split(),
                )
                .value();
            if recv_ty.starts_with('*') {
                self.type_hints.insert(local, recv_ty.trim().to_owned());
            }
            self.add_alias(param, local, kind);
            if !recv_name.is_empty() && recv_name != "_" {
                if let Some(state) = self.state.as_mut() {
                    state.env.insert(recv_name, local);
                }
            }
        }

        for (name, ty) in self.unit.results.clone() {
            let zero = self
                .emit(
                    start.clone(),
                    Spec::new("go.zero")
                        .results(1)
                        .result_type(ty.as_str())
                        .no_split(),
                )
                .value();
            if !ty.is_empty() {
                self.type_hints.insert(zero, ty.clone());
            }
            if !name.is_empty() && name != "_" {
                self.open_values.insert(zero);
                if let Some(state) = self.state.as_mut() {
                    state.env.insert(name, zero);
                }
            }
        }

        for name in self.unit.captures.clone() {
            let value = self
                .emit(
                    start.clone(),
                    Spec::new("go.capture")
                        .results(1)
                        .effects(EffectMask::possible(EffectMask::READ))
                        .no_split(),
                )
                .value();
            self.open_values.insert(value);
            if let Some(state) = self.state.as_mut() {
                state.env.insert(name, value);
            }
        }
    }

    pub fn diagnostics(&mut self, node: Node<'t>, root: bool) {
        if !root && node.id() != self.unit.node.id() && self.file.by_node.contains_key(&node.id()) {
            return;
        }
        if node.is_error() || node.is_missing() {
            let reason = if node.is_missing() {
                format!("Tree-sitter MISSING {}", node.kind())
            } else {
                "Tree-sitter ERROR in Go source".to_owned()
            };
            let raw = span(node);
            let start = raw.start.clamp(self.ir.span.start, self.ir.span.end);
            let end = raw.end.clamp(start, self.ir.span.end);
            let at = Span {
                file: 0,
                start,
                end,
            };
            let emitted = self.emit(
                at,
                Spec::new("go.syntax.unknown")
                    .effects(EffectMask::OPAQUE)
                    .opaque(OriginKind::PartialParse, reason)
                    .results(1)
                    .no_split(),
            );
            self.recovery.insert(node.id(), emitted.value());
        }
        if node.has_error() {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if child.kind() == "comment" {
                    continue;
                }
                self.diagnostics(child, false);
            }
        }
    }

    pub fn lower_unit_body(&mut self) {
        match self.unit.kind {
            UnitKind::Package => {
                let root = self.unit.node;
                let root_children = children(root);
                for child in root_children {
                    match child.kind() {
                        "package_clause" => {
                            let name = self.file.package.clone();
                            let lit = self.make_literal(span(child), &name, "string");
                            self.effect(span(child), "go.package", vec![lit], EffectMask::NONE);
                        }
                        "import_declaration" => self.lower_import_declaration(child),
                        "var_declaration" | "const_declaration" => self.statement(child),
                        "function_declaration" | "method_declaration" | "type_declaration" => {}
                        kind if is_statement_kind(kind) => {
                            if !self.recovery.contains_key(&child.id()) {
                                self.statement(child);
                            }
                        }
                        "ERROR" => {}
                        _ => {}
                    }
                }
            }
            _ => {
                if let Some(body) = body(self.unit.node) {
                    self.statement(body);
                } else {
                    let span = span(self.unit.node);
                    let _ = self.emit(
                        span,
                        Spec::new("go.extern")
                            .effects(EffectMask::OPAQUE)
                            .opaque(
                                OriginKind::ExternalModule,
                                "declaration has no body in this snapshot",
                            )
                            .results(1)
                            .no_split(),
                    );
                }
            }
        }
        if self.state.is_some() {
            let end = Span {
                file: 0,
                start: self.ir.span.end,
                end: self.ir.span.end,
            };
            let values = self.named_result_values(end.clone());
            self.finish_return(end, values);
        }
    }

    fn lower_import_declaration(&mut self, node: Node<'t>) {
        fn specs<'n>(n: Node<'n>, out: &mut Vec<Node<'n>>) {
            if n.kind() == "import_spec" {
                out.push(n);
                return;
            }
            for child in children(n) {
                specs(child, out);
            }
        }
        let mut list = vec![];
        specs(node, &mut list);
        for spec in list {
            let raw = part(spec, "path", self.src).trim().trim_matches(['"', '`']);
            let path_value = self.make_literal(span(spec), raw, "string");
            self.effect(
                span(spec),
                "go.import",
                vec![path_value],
                EffectMask::possible(EffectMask::IO | EffectMask::EXTERNAL_CALL),
            );
            let _ = self.file.deps.iter().find(|dep| dep.key == raw);
        }
    }

    fn named_result_values(&mut self, at: Span) -> Vec<ValueId> {
        let mut out = vec![];
        for (name, ty) in self.unit.results.clone() {
            let value = if !name.is_empty() && name != "_" {
                self.state
                    .as_ref()
                    .and_then(|state| state.env.get(&name).copied())
            } else {
                None
            };
            let value = value.unwrap_or_else(|| {
                self.emit(
                    at.clone(),
                    Spec::new("go.zero")
                        .results(1)
                        .result_type(ty.as_str())
                        .no_split(),
                )
                .value()
            });
            out.push(value);
        }
        out
    }

    fn save_scope(&self, node: Node<'t>) -> SavedScope {
        let names = local_decl_names(node, self.src);
        let mut saved = BTreeMap::new();
        if let Some(state) = &self.state {
            for name in names {
                saved.insert(name.clone(), state.env.get(&name).copied());
            }
        }
        saved
    }

    fn restore_scope(&mut self, saved: SavedScope) {
        if let Some(state) = &mut self.state {
            for (name, old) in saved {
                match old {
                    Some(value) => {
                        state.env.insert(name, value);
                    }
                    None => {
                        state.env.remove(&name);
                    }
                }
            }
        }
    }

    fn save_names(&self, names: &BTreeSet<String>) -> SavedScope {
        let mut saved = BTreeMap::new();
        if let Some(state) = &self.state {
            for name in names {
                saved.insert(name.clone(), state.env.get(name).copied());
            }
        }
        saved
    }

    pub fn statement(&mut self, node: Node<'t>) {
        if self.state.is_none() {
            if node.kind() == "labeled_statement" {
                self.labeled_stmt(node);
            }
            return;
        }
        if self.recovery.contains_key(&node.id()) && node.has_error() {
            for child in children(node) {
                if child.is_error() || child.is_missing() {
                    continue;
                }
                if is_statement_kind(child.kind()) {
                    self.statement(child);
                }
            }
            return;
        }
        match node.kind() {
            "statement_list" => {
                for child in children(node) {
                    self.statement(child);
                }
            }
            "block" => {
                let saved = self.save_scope(node);
                for child in children(node) {
                    self.statement(child);
                }
                self.restore_scope(saved);
            }
            "var_declaration" | "const_declaration" => {
                for child in children(node) {
                    match child.kind() {
                        "var_spec" | "const_spec" => self.var_spec(child),
                        "var_spec_list" | "const_spec_list" => {
                            for spec in children(child) {
                                self.var_spec(spec);
                            }
                        }
                        _ => {}
                    }
                }
            }
            "var_spec" | "const_spec" => self.var_spec(node),
            "short_var_declaration" | "assignment_statement" => self.assign_stmt(node),
            "expression_statement" => {
                if let Some(child) = children(node).first() {
                    let _ = self.expression(*child);
                }
            }
            "send_statement" => self.send_stmt(node),
            "receive_statement" => self.receive_stmt(node),
            "inc_statement" | "dec_statement" => self.inc_dec(node),
            "go_statement" => self.go_stmt(node),
            "defer_statement" => self.defer_stmt(node),
            "return_statement" => self.return_stmt(node),
            "if_statement" => self.if_stmt(node),
            "for_statement" => self.for_stmt(node, ""),
            "expression_switch_statement" => self.expr_switch(node, ""),
            "type_switch_statement" => self.type_switch(node, ""),
            "select_statement" => self.select_stmt(node, ""),
            "break_statement" | "continue_statement" => self.transfer_stmt(node),
            "goto_statement" => self.goto_stmt(node),
            "labeled_statement" => self.labeled_stmt(node),
            "fallthrough_statement"
            | "empty_statement"
            | "package_clause"
            | "import_declaration"
            | "type_declaration"
            | "ERROR" => {}
            "function_declaration" | "method_declaration" => {}
            _ => {
                let _ = self.expression(node);
            }
        }
    }

    fn statement_with_label(&mut self, node: Node<'t>, label: &str) {
        match node.kind() {
            "for_statement" => self.for_stmt(node, label),
            "expression_switch_statement" => self.expr_switch(node, label),
            "type_switch_statement" => self.type_switch(node, label),
            "select_statement" => self.select_stmt(node, label),
            _ => self.statement(node),
        }
    }

    fn var_spec(&mut self, node: Node<'t>) {
        if self.state.is_none() {
            return;
        }
        let names: Vec<String> = fields(node, "name")
            .into_iter()
            .map(|name| text(name, self.src).trim().to_owned())
            .collect();
        let ty = part(node, "type", self.src).trim().to_owned();
        let value_nodes: Vec<Node<'t>> = field(node, "value").map(expr_nodes).unwrap_or_default();
        if value_nodes.is_empty() {
            for name in names {
                let (zero, at) = if self.state.is_some() {
                    let at = self.ir.span.clone();
                    let zero = self
                        .emit(
                            at.clone(),
                            Spec::new("go.zero")
                                .results(1)
                                .result_type(ty.as_str())
                                .no_split(),
                        )
                        .value();
                    (zero, at)
                } else {
                    return;
                };
                if name != "_" {
                    self.store_local_bind(
                        &name,
                        zero,
                        span(node),
                        if ty.is_empty() {
                            None
                        } else {
                            Some(ty.as_str())
                        },
                    );
                } else {
                    let _ = at;
                }
            }
            return;
        }
        let values = self.eval_rhs_for_targets(span(node), &names, &value_nodes);
        for (index, name) in names.iter().enumerate() {
            let Some(&value) = values.get(index).or_else(|| values.last()) else {
                continue;
            };
            if name == "_" {
                continue;
            }
            self.store_local_bind(
                name,
                value,
                span(node),
                if ty.is_empty() {
                    None
                } else {
                    Some(ty.as_str())
                },
            );
        }
    }

    pub fn eval_rhs_for_targets(
        &mut self,
        at: Span,
        targets: &[String],
        rhs_nodes: &[Node<'t>],
    ) -> Vec<ValueId> {
        if rhs_nodes.len() == 1 && targets.len() != 1 {
            let rhs = rhs_nodes[0];
            if targets.len() == 2 && rhs.kind() == "type_assertion_expression" {
                if let Some((value, ok)) = self.type_assertion_pair(rhs) {
                    return vec![value, ok];
                }
            }
            let base = self.expression(rhs);
            let mut out = vec![];
            for index in 0..targets.len() {
                let projected = self.emit_value(
                    at.clone(),
                    &format!("go.tuple.get {index}"),
                    vec![base],
                    EffectMask::NONE,
                    "",
                );
                out.push(projected);
            }
            return out;
        }
        rhs_nodes
            .iter()
            .map(|node| self.expression(*node))
            .collect()
    }

    fn assign_stmt(&mut self, node: Node<'t>) {
        let Some(left) = field(node, "left") else {
            return;
        };
        let targets = expr_nodes(left);
        let Some(right) = field(node, "right") else {
            return;
        };
        let rhs_nodes = expr_nodes(right);
        let is_short = node.kind() == "short_var_declaration";
        let operator = if is_short {
            ":=".to_owned()
        } else {
            part(node, "operator", self.src).trim().to_owned()
        };
        let target_names: Vec<String> = targets
            .iter()
            .map(|target| text(*target, self.src).trim().to_owned())
            .collect();
        if operator == ":=" || operator == "=" {
            let values = self.eval_rhs_for_targets(span(node), &target_names, &rhs_nodes);
            for (index, target) in targets.iter().enumerate() {
                let Some(&value) = values.get(index).or_else(|| values.last()) else {
                    continue;
                };
                if target.kind() == "identifier" && text(*target, self.src) == "_" {
                    continue;
                }
                if target.kind() == "identifier" {
                    self.store_local_bind(&target_names[index], value, span(*target), None);
                } else {
                    self.store_target(*target, value, span(*target), None);
                }
            }
            return;
        }
        // Compound assignment: evaluate target and RHS before updating.
        let Some(target) = targets.first().copied() else {
            return;
        };
        let old = self.expression(target);
        let rhs = rhs_nodes
            .first()
            .map(|node| self.expression(*node))
            .unwrap_or(self.unbound);
        let base_op = operator.trim_end_matches('=').to_owned();
        let result = self.binary_value(span(node), &base_op, old, rhs);
        if target.kind() == "identifier" {
            let name = text(target, self.src).trim();
            if name != "_" {
                self.store_local_bind(name, result, span(target), None);
            }
        } else {
            self.store_target(target, result, span(target), None);
        }
    }

    pub fn store_local_bind(
        &mut self,
        name: &str,
        value: ValueId,
        at: Span,
        declared_ty: Option<&str>,
    ) -> ValueId {
        if name.is_empty() || name == "_" {
            return value;
        }
        let bound = self
            .emit(
                at.clone(),
                Spec::new("go.bind").args(vec![value]).results(1).no_split(),
            )
            .value();
        if let Some(ty) = declared_ty.filter(|ty| !ty.is_empty()) {
            self.ir.values[bound as usize].types = Knowledge::Approx(TypeSet::closed([ty]));
            self.ir.values[bound as usize].declared_types = Some(TypeSet::closed([ty]));
            self.type_hints.insert(bound, ty.to_owned());
        } else {
            let src = &self.ir.values[value as usize];
            let types = src.types.clone();
            let range = src.range.clone();
            let declared = src.declared_types.clone();
            let hint = self.type_hints.get(&value).cloned();
            let dst = &mut self.ir.values[bound as usize];
            dst.types = types;
            dst.range = range;
            dst.declared_types = declared;
            if let Some(hint) = hint {
                self.type_hints.insert(bound, hint);
            }
        }
        self.add_alias(value, bound, AliasKind::Must);
        if let Some(binding) = self.bindings.get(&value).cloned() {
            self.bindings.insert(bound, binding);
        }
        if let Some(concrete) = self.concrete.get(&value).cloned() {
            self.concrete.insert(bound, concrete);
        }
        if self.open_values.contains(&value) {
            self.open_values.insert(bound);
        }
        if self.unit.captures.iter().any(|capture| capture == name) {
            self.effect(
                at,
                "go.capture.store",
                vec![bound],
                EffectMask::possible(EffectMask::WRITE),
            );
        }
        if let Some(state) = self.state.as_mut() {
            state.env.insert(name.to_owned(), bound);
        }
        bound
    }

    pub fn store_target(
        &mut self,
        target: Node<'t>,
        value: ValueId,
        at: Span,
        declared_ty: Option<&str>,
    ) {
        match target.kind() {
            "identifier" => {
                let name = text(target, self.src).trim();
                if name != "_" {
                    self.store_local_bind(name, value, at, declared_ty);
                }
            }
            "parenthesized_expression" => {
                if let Some(child) = children(target).first() {
                    self.store_target(*child, value, at, declared_ty);
                }
            }
            "selector_expression" => {
                let receiver = field(target, "operand")
                    .map(|node| self.expression(node))
                    .unwrap_or(self.unbound);
                let field_name = part(target, "field", self.src).trim().to_owned();
                self.emit(
                    span(target),
                    Spec::new(format!("go.set_field.{field_name}"))
                        .args(vec![receiver, value])
                        .effects(EffectMask::possible(EffectMask::WRITE))
                        .target(receiver)
                        .results(0)
                        .no_split(),
                );
            }
            "index_expression" => {
                let operand = field(target, "operand")
                    .map(|node| self.expression(node))
                    .unwrap_or(self.unbound);
                let index = field(target, "index")
                    .map(|node| self.expression(node))
                    .unwrap_or(self.unbound);
                self.add_alias(operand, value, AliasKind::May);
                self.emit(
                    span(target),
                    Spec::new("go.set_index")
                        .args(vec![operand, index, value])
                        .effects(EffectMask::possible(EffectMask::WRITE))
                        .target(operand)
                        .results(0)
                        .no_split(),
                );
            }
            "unary_expression" if part(target, "operator", self.src).trim() == "*" => {
                let pointer = field(target, "operand")
                    .map(|node| self.expression(node))
                    .unwrap_or(self.unbound);
                self.emit(
                    span(target),
                    Spec::new("go.store.ptr")
                        .args(vec![pointer, value])
                        .effects(EffectMask::possible(EffectMask::WRITE))
                        .target(pointer)
                        .results(0)
                        .no_split(),
                );
            }
            _ => {
                let _ = self.expression(target);
                let _ = self.emit(
                    at,
                    Spec::new("go.store.unknown")
                        .args(vec![value])
                        .effects(EffectMask::OPAQUE)
                        .opaque(
                            OriginKind::DynamicAttribute,
                            "assignment target is not statically addressable",
                        )
                        .target(value)
                        .results(0),
                );
            }
        }
    }

    fn send_stmt(&mut self, node: Node<'t>) {
        let channel_node = field(node, "channel");
        let value_node = field(node, "value");
        let channel = channel_node.map(|node| self.expression(node));
        let value = value_node.map(|node| self.expression(node));
        if let (Some(channel), Some(value)) = (channel, value) {
            self.emit(
                span(node),
                Spec::new("go.send")
                    .args(vec![channel, value])
                    .effects(EffectMask::possible(channel_bits()))
                    .results(0)
                    .no_split(),
            );
        }
    }

    fn receive_stmt(&mut self, node: Node<'t>) {
        let Some(right) = field(node, "right") else {
            return;
        };
        let channel_node = if right.kind() == "unary_expression"
            && part(right, "operator", self.src).trim() == "<-"
        {
            field(right, "operand").unwrap_or(right)
        } else {
            right
        };
        let channel = self.expression(channel_node);
        let received = self.emit_value(
            span(node),
            "go.receive",
            vec![channel],
            EffectMask::possible(channel_bits()),
            "",
        );
        let ok = self.emit_value(
            span(node),
            "go.receive.ok",
            vec![received],
            EffectMask::NONE,
            "bool",
        );
        self.set_bool(ok);
        if let Some(left) = field(node, "left") {
            let targets = expr_nodes(left);
            let define = receive_define(node, self.src);
            let old = if define {
                let names: BTreeSet<String> = targets
                    .iter()
                    .filter(|t| t.kind() == "identifier")
                    .map(|t| text(*t, self.src).trim().to_owned())
                    .collect();
                let saved = self.save_names(&names);
                Some(saved)
            } else {
                None
            };
            let values = [received, ok];
            for (index, target) in targets.into_iter().enumerate() {
                let value = values.get(index).copied().unwrap_or(received);
                if target.kind() == "identifier" && text(target, self.src) == "_" {
                    continue;
                }
                if target.kind() == "identifier" {
                    let name = text(target, self.src).trim();
                    self.store_local_bind(name, value, span(target), None);
                } else {
                    self.store_target(target, value, span(target), None);
                }
            }
            if let Some(saved) = old {
                // The short declaration remains bound in the containing block.
                let _ = saved;
            }
        }
    }

    fn inc_dec(&mut self, node: Node<'t>) {
        let Some(child) = children(node).first().copied() else {
            return;
        };
        let old = self.expression(child);
        let one = self.make_literal(span(node), "1", "int");
        let op = if node.kind() == "inc_statement" {
            "+"
        } else {
            "-"
        };
        let result = self.binary_value(span(node), op, old, one);
        if child.kind() == "identifier" {
            let name = text(child, self.src).trim();
            if name != "_" {
                self.store_local_bind(name, result, span(child), None);
            }
        } else {
            self.store_target(child, result, span(child), None);
        }
    }

    fn go_stmt(&mut self, node: Node<'t>) {
        if let Some(child) = children(node).first().copied() {
            self.lower_go_expression(child);
        }
    }

    fn defer_stmt(&mut self, node: Node<'t>) {
        if let Some(child) = children(node).first().copied() {
            self.lower_defer_expression(child, span(node));
        }
    }

    fn if_stmt(&mut self, node: Node<'t>) {
        let init = field(node, "initializer");
        let names: BTreeSet<String> = init
            .map(|n| init_decl_names(n, self.src))
            .unwrap_or_default();
        let saved = self.save_names(&names);
        if let Some(init) = init {
            self.statement(init);
        }
        if self.state.is_none() {
            return;
        }
        let condition = field(node, "condition")
            .map(|n| self.expression(n))
            .unwrap_or(self.unbound);
        let (yes, no) = self.branch(span(node), condition);
        self.state = self.merge(vec![yes], &span(node));
        if let Some(consequence) = field(node, "consequence") {
            self.statement(consequence);
        }
        let yes_exit = self.leave(FlowKind::Normal);
        self.state = self.merge(vec![no], &span(node));
        if let Some(alternative) = field(node, "alternative") {
            if alternative.kind() == "if_statement" {
                self.if_stmt(alternative);
            } else {
                self.statement(alternative);
            }
        }
        let no_exit = self.leave(FlowKind::Normal);
        self.state = self.merge(yes_exit.into_iter().chain(no_exit).collect(), &span(node));
        self.restore_scope(saved);
    }

    fn for_stmt(&mut self, node: Node<'t>, label: &str) {
        let body_node = field(node, "body");
        let clause = children(node)
            .into_iter()
            .find(|child| Some(*child) != body_node && child.id() != node.id());
        let mut saved_names = BTreeSet::new();
        let mut cond_node = None;
        let mut update_node = None;
        let mut range_info: Option<(Node<'t>, Node<'t>, bool, bool)> = None;
        let mut iterator: Option<(ValueId, String, bool)> = None;
        if let Some(clause) = clause {
            match clause.kind() {
                "for_clause" => {
                    if let Some(init) = field(clause, "initializer") {
                        saved_names.extend(init_decl_names(init, self.src));
                        self.statement(init);
                    }
                    cond_node = field(clause, "condition");
                    update_node = field(clause, "update");
                }
                "range_clause" => {
                    let define = range_define(clause, self.src);
                    if define {
                        if let Some(left) = field(clause, "left") {
                            for target in expr_nodes(left) {
                                if target.kind() == "identifier" {
                                    let name = text(target, self.src).trim();
                                    if !name.is_empty() && name != "_" {
                                        saved_names.insert(name.to_owned());
                                    }
                                }
                            }
                        }
                    }
                    if let Some(right) = field(clause, "right") {
                        let value = self.expression(right);
                        let ty = self.range_value_type(right, value);
                        let underlying = self.file.underlying(&ty, self.src);
                        let base = underlying.trim_start_matches('*').trim();
                        let (op, bits, barrier) = if base.starts_with("map[") {
                            ("go.range.map", map_range_bits(), true)
                        } else if base.starts_with("chan") || base.starts_with("<-chan") {
                            ("go.range.channel", channel_bits(), true)
                        } else if base.starts_with('[') {
                            ("go.range.slice", EffectMask::READ, false)
                        } else if base == "string" {
                            ("go.range.string", EffectMask::READ, false)
                        } else if matches!(
                            base,
                            "int"
                                | "int8"
                                | "int16"
                                | "int32"
                                | "int64"
                                | "uint"
                                | "uint8"
                                | "uint16"
                                | "uint32"
                                | "uint64"
                                | "uintptr"
                                | "byte"
                                | "rune"
                        ) {
                            ("go.range.int", EffectMask::READ, false)
                        } else {
                            ("go.range.unknown", EffectMask::ALL, true)
                        };
                        let iter = if op == "go.range.unknown" {
                            self.emit(
                                span(clause),
                                Spec::new(op)
                                    .args(vec![value])
                                    .effects(EffectMask::OPAQUE)
                                    .opaque(
                                        OriginKind::DynamicCall,
                                        "range operand type is not locally known",
                                    )
                                    .results(1)
                                    .no_split(),
                            )
                            .value()
                        } else {
                            self.emit(
                                span(clause),
                                Spec::new(op)
                                    .args(vec![value])
                                    .effects(EffectMask::possible(bits))
                                    .results(1)
                                    .result_type("iterator")
                                    .no_split(),
                            )
                            .value()
                        };
                        if barrier && op == "go.range.unknown" {
                            // origin already carries OPAQUE conservative effects
                        }
                        range_info = Some((clause, right, define, true));
                        iterator = Some((iter, op.to_owned(), barrier));
                    }
                }
                _ => cond_node = Some(clause),
            }
        }
        let saved_scope = self.save_names(&saved_names);
        let Some(initial) = self.leave(FlowKind::Normal) else {
            return;
        };
        let Some(header) = self.create_header(vec![initial], &span(node)) else {
            return;
        };
        let mut exits: Vec<Incoming> = vec![];
        let mut body_edge: Option<Incoming> = None;
        let mut body_ready = false;
        if let Some((iter, op, _)) = iterator.as_ref() {
            let next = self.emit_value(
                span(node),
                "go.range.next",
                vec![*iter],
                EffectMask::NONE,
                "",
            );
            let ok = self.emit_value(
                span(node),
                "go.range.ok",
                vec![next],
                EffectMask::NONE,
                "bool",
            );
            self.set_bool(ok);
            let (yes, no) = self.branch(span(node), ok);
            exits.push(no);
            if let Some((clause, _, _, _)) = range_info {
                self.state = self.merge(vec![yes], &span(node));
                body_ready = true;
                if let Some(left) = field(clause, "left") {
                    let targets = expr_nodes(left);
                    let key = self.emit_value(
                        span(clause),
                        "go.range.key",
                        vec![next],
                        EffectMask::NONE,
                        "",
                    );
                    let value = self.emit_value(
                        span(clause),
                        "go.range.value",
                        vec![next],
                        EffectMask::NONE,
                        "",
                    );
                    let one_is_value = op == "go.range.channel";
                    let chosen: Vec<ValueId> = match targets.len() {
                        0 => vec![],
                        1 => vec![if one_is_value { value } else { key }],
                        _ => vec![key, value],
                    };
                    for (index, target) in targets.into_iter().enumerate() {
                        let Some(value) = chosen.get(index).copied() else {
                            continue;
                        };
                        if target.kind() == "identifier" && text(target, self.src) == "_" {
                            continue;
                        }
                        if target.kind() == "identifier" {
                            let name = text(target, self.src).trim();
                            self.store_local_bind(name, value, span(target), None);
                        } else {
                            self.store_target(target, value, span(target), None);
                        }
                    }
                }
            }
        } else if let Some(cond) = cond_node {
            let value = self.expression(cond);
            let (yes, no) = self.branch(span(node), value);
            body_edge = Some(yes);
            exits.push(no);
        } else {
            let truth = self.make_literal(span(node), "true", "bool");
            let (yes, _) = self.branch(span(node), truth);
            body_edge = Some(yes);
        }
        self.frames.push(Frame {
            label: label.into(),
            looping: true,
            breaks: vec![],
            continues: vec![],
        });
        if body_ready {
            if let Some(body) = body_node {
                self.statement(body);
            }
        } else if let Some(edge) = body_edge {
            self.state = self.merge(vec![edge], &span(node));
            if let Some(body) = body_node {
                self.statement(body);
            }
        }
        let mut frame = self.frames.pop().expect("loop frame");
        if self.state.is_some() {
            if let Some(normal_end) = self.leave(FlowKind::Normal) {
                frame.continues.push(normal_end);
            }
        }
        if let Some(update) = update_node {
            if let Some(post) = self.merge(frame.continues, &span(node)) {
                self.state = Some(post);
                self.statement(update);
                if let Some(back) = self.leave(FlowKind::Normal) {
                    self.connect_back(&header, back.edge, &back.env);
                }
            }
        } else {
            for edge in frame.continues {
                self.connect_back(&header, edge.edge, &edge.env);
            }
        }
        exits.extend(frame.breaks);
        self.state = self.merge(exits, &span(node));
        self.restore_scope(saved_scope);
        let _ = header;
    }

    fn range_value_type(&self, node: Node<'t>, value: ValueId) -> String {
        let from_value = self.type_text(value);
        if !from_value.is_empty() {
            return from_value;
        }
        match node.kind() {
            "composite_literal" => part(node, "type", self.src).trim().to_owned(),
            "call_expression" => {
                let function = field(node, "function")
                    .map(|n| text(n, self.src).trim())
                    .unwrap_or("");
                if function == "make" || function == "new" {
                    field(node, "arguments")
                        .and_then(|args| children(args).first().copied())
                        .map(|ty| text(ty, self.src).trim().to_owned())
                        .unwrap_or_default()
                } else {
                    String::new()
                }
            }
            "unary_expression" => {
                let operand = field(node, "operand")
                    .map(|n| self.expression_type_text(n))
                    .unwrap_or_default();
                if part(node, "operator", self.src).trim() == "*" {
                    operand.trim_start_matches('*').to_owned()
                } else {
                    operand
                }
            }
            _ => self.expression_type_text(node),
        }
    }

    fn expression_type_text(&self, node: Node<'t>) -> String {
        if node.kind() == "identifier" {
            let name = text(node, self.src).trim();
            if let Some(state) = &self.state {
                if let Some(&value) = state.env.get(name) {
                    return self.type_text(value);
                }
            }
            if let Some(ty) = self.file.globals.get(name) {
                return ty.clone();
            }
        }
        String::new()
    }

    fn expr_switch(&mut self, node: Node<'t>, label: &str) {
        let init = field(node, "initializer");
        let init_names: BTreeSet<String> = init
            .map(|n| init_decl_names(n, self.src))
            .unwrap_or_default();
        let saved_init = self.save_names(&init_names);
        if let Some(init) = init {
            self.statement(init);
        }
        let tag = field(node, "value").map(|n| self.expression(n));
        let cases: Vec<Node<'t>> = children(node)
            .into_iter()
            .filter(|child| matches!(child.kind(), "expression_case" | "default_case"))
            .collect();
        let mut paths: BTreeMap<usize, Vec<Incoming>> = BTreeMap::new();
        let mut ends: Vec<Incoming> = vec![];
        for case in &cases {
            if case.kind() == "default_case" {
                continue;
            }
            let tests: Vec<Node<'t>> = field(*case, "value").map(expr_nodes).unwrap_or_default();
            for test in tests {
                if self.state.is_none() {
                    break;
                }
                let matched = if let Some(tag) = tag {
                    let x = self.expression(test);
                    self.binary_value(span(test), "==", tag, x)
                } else {
                    self.expression(test)
                };
                let (yes, no) = self.branch(span(test), matched);
                paths.entry(case.id()).or_default().push(yes);
                self.state = self.merge(vec![no], &span(test));
            }
        }
        if self.state.is_some() {
            if let Some(rest) = self.leave(FlowKind::Normal) {
                if let Some(default_case) = cases
                    .iter()
                    .copied()
                    .find(|case| case.kind() == "default_case")
                {
                    paths.entry(default_case.id()).or_default().push(rest);
                } else {
                    ends.push(rest);
                }
            }
        }
        self.frames.push(Frame {
            label: label.into(),
            looping: false,
            breaks: vec![],
            continues: vec![],
        });
        let mut fall: Option<Incoming> = None;
        for case in cases {
            let mut inputs = paths.remove(&case.id()).unwrap_or_default();
            if let Some(fall_edge) = fall.take() {
                inputs.push(fall_edge);
            }
            self.state = self.merge(inputs, &span(case));
            if self.state.is_some() {
                let body = children(case)
                    .into_iter()
                    .find(|child| child.kind() == "statement_list");
                let old = body.map(|b| self.save_scope(b)).unwrap_or_default();
                let mut through = false;
                if let Some(body) = body {
                    for stmt in children(body) {
                        if stmt.kind() == "fallthrough_statement" {
                            if self.state.is_some() {
                                self.effect(span(stmt), "go.fallthrough", vec![], EffectMask::NONE);
                                through = true;
                            }
                            break;
                        }
                        self.statement(stmt);
                    }
                }
                self.restore_scope(old);
                if through {
                    if self.state.is_some() {
                        if let Some(edge) = self.leave(FlowKind::Normal) {
                            fall = Some(edge);
                        }
                    }
                } else if let Some(edge) = self.leave(FlowKind::Normal) {
                    ends.push(edge);
                }
            }
        }
        if let Some(fall) = fall {
            ends.push(fall);
        }
        let frame = self.frames.pop().expect("switch frame");
        ends.extend(frame.breaks);
        self.state = self.merge(ends, &span(node));
        self.restore_scope(saved_init);
    }

    fn type_switch(&mut self, node: Node<'t>, label: &str) {
        let init = field(node, "initializer");
        let init_names: BTreeSet<String> = init
            .map(|n| init_decl_names(n, self.src))
            .unwrap_or_default();
        let saved_init = self.save_names(&init_names);
        if let Some(init) = init {
            self.statement(init);
        }
        let Some(value_node) = field(node, "value") else {
            return;
        };
        let value = self.expression(value_node);
        let alias_node = field(node, "alias");
        let alias_name = alias_node
            .and_then(|alias| expr_nodes(alias).into_iter().next())
            .filter(|n| n.kind() == "identifier")
            .map(|n| text(n, self.src).trim().to_owned());
        let alias_old = alias_name.as_ref().map(|name| {
            let mut set = BTreeSet::new();
            set.insert(name.clone());
            self.save_names(&set)
        });
        let cases: Vec<Node<'t>> = children(node)
            .into_iter()
            .filter(|child| matches!(child.kind(), "type_case" | "default_case"))
            .collect();
        let mut paths: BTreeMap<usize, Vec<Incoming>> = BTreeMap::new();
        let mut ends: Vec<Incoming> = vec![];
        for case in &cases {
            if case.kind() == "default_case" {
                continue;
            }
            let types = fields(*case, "type");
            for ty in types {
                if self.state.is_none() {
                    break;
                }
                let ty_text = text(ty, self.src).trim();
                let cond = self.emit_value(
                    span(ty),
                    &format!("go.type.case {ty_text}"),
                    vec![value],
                    EffectMask::NONE,
                    "bool",
                );
                self.set_bool(cond);
                let (yes, no) = self.branch(span(ty), cond);
                paths.entry(case.id()).or_default().push(yes);
                self.state = self.merge(vec![no], &span(ty));
            }
        }
        if self.state.is_some() {
            if let Some(rest) = self.leave(FlowKind::Normal) {
                if let Some(default_case) = cases
                    .iter()
                    .copied()
                    .find(|case| case.kind() == "default_case")
                {
                    paths.entry(default_case.id()).or_default().push(rest);
                } else {
                    ends.push(rest);
                }
            }
        }
        self.frames.push(Frame {
            label: label.into(),
            looping: false,
            breaks: vec![],
            continues: vec![],
        });
        for case in cases {
            let inputs = paths.remove(&case.id()).unwrap_or_default();
            self.state = self.merge(inputs, &span(case));
            if self.state.is_some() {
                let old = children(case)
                    .into_iter()
                    .find(|child| child.kind() == "statement_list")
                    .map(|b| self.save_scope(b))
                    .unwrap_or_default();
                if let Some(name) = &alias_name {
                    let ty = fields(case, "type");
                    let ty_text = if ty.len() == 1 {
                        text(ty[0], self.src).trim().to_owned()
                    } else {
                        String::new()
                    };
                    let narrowed = self.emit_value(
                        span(case),
                        "go.type.case.bind",
                        vec![value],
                        EffectMask::NONE,
                        ty_text.as_str(),
                    );
                    if name != "_" && !name.is_empty() {
                        self.store_local_bind(name, narrowed, span(case), None);
                    }
                }
                if let Some(body) = children(case)
                    .into_iter()
                    .find(|child| child.kind() == "statement_list")
                {
                    for stmt in children(body) {
                        self.statement(stmt);
                    }
                }
                self.restore_scope(old);
                if let Some(edge) = self.leave(FlowKind::Normal) {
                    ends.push(edge);
                }
            }
        }
        let frame = self.frames.pop().expect("type switch frame");
        ends.extend(frame.breaks);
        self.state = self.merge(ends, &span(node));
        if let Some(saved) = alias_old {
            self.restore_scope(saved);
        }
        self.restore_scope(saved_init);
    }

    fn select_stmt(&mut self, node: Node<'t>, label: &str) {
        let cases: Vec<Node<'t>> = children(node)
            .into_iter()
            .filter(|child| matches!(child.kind(), "communication_case" | "default_case"))
            .collect();
        if cases.is_empty() {
            self.emit(
                span(node),
                Spec::new("go.select.empty")
                    .effects(EffectMask::certain(EffectMask::DIVERGE))
                    .results(0)
                    .no_split(),
            );
            let _ = self.leave(FlowKind::Normal);
            return;
        }
        let mut prepared: BTreeMap<usize, (bool, Vec<ValueId>)> = BTreeMap::new();
        let mut select_args = vec![];
        for case in &cases {
            let Some(comm) = field(*case, "communication") else {
                continue;
            };
            if comm.kind() == "send_statement" {
                let channel = field(comm, "channel")
                    .map(|n| self.expression(n))
                    .unwrap_or(self.unbound);
                let value = field(comm, "value")
                    .map(|n| self.expression(n))
                    .unwrap_or(self.unbound);
                select_args.push(channel);
                select_args.push(value);
                prepared.insert(case.id(), (true, vec![channel, value]));
            } else {
                let right = field(comm, "right");
                let channel_node = right
                    .and_then(|right| {
                        if right.kind() == "unary_expression"
                            && part(right, "operator", self.src).trim() == "<-"
                        {
                            field(right, "operand")
                        } else {
                            Some(right)
                        }
                    })
                    .unwrap_or(comm);
                let channel = self.expression(channel_node);
                select_args.push(channel);
                prepared.insert(case.id(), (false, vec![channel]));
            }
        }
        let select_result = self.emit_value(
            span(node),
            "go.select",
            select_args,
            EffectMask::possible(barrier_bits()),
            "int",
        );
        let _ = select_result;
        let state = self.state.take().expect("select state");
        let mut edges = vec![];
        for case in &cases {
            let kind = if case.kind() == "default_case" {
                FlowKind::False
            } else {
                FlowKind::True
            };
            edges.push((case.id(), self.arc(&state, kind, None)));
        }
        self.frames.push(Frame {
            label: label.into(),
            looping: false,
            breaks: vec![],
            continues: vec![],
        });
        let mut ends = vec![];
        for case in cases {
            let operands = prepared.remove(&case.id()).map(|(_, values)| values);
            let Some(index) = edges.iter().position(|(id, _)| *id == case.id()) else {
                continue;
            };
            let (_, incoming) = edges.remove(index);
            self.state = self.merge(vec![incoming], &span(case));
            if self.state.is_none() {
                continue;
            }
            let mut names = children(case)
                .into_iter()
                .find(|child| child.kind() == "statement_list")
                .map(|b| local_decl_names(b, self.src))
                .unwrap_or_default();
            if let Some(comm) = field(case, "communication") {
                if comm.kind() != "send_statement" && receive_define(comm, self.src) {
                    if let Some(left) = field(comm, "left") {
                        for target in expr_nodes(left) {
                            if target.kind() == "identifier" {
                                let name = text(target, self.src).trim();
                                if !name.is_empty() && name != "_" {
                                    names.insert(name.to_owned());
                                }
                            }
                        }
                    }
                }
            }
            let old = self.save_names(&names);
            if let Some(comm) = field(case, "communication") {
                if comm.kind() == "send_statement" {
                    if let Some(operands) = operands.filter(|values| values.len() >= 2) {
                        self.emit(
                            span(comm),
                            Spec::new("go.send")
                                .args(operands)
                                .effects(EffectMask::possible(channel_bits()))
                                .results(0)
                                .no_split(),
                        );
                    }
                } else if let Some(operands) = operands.filter(|values| !values.is_empty()) {
                    let received = self.emit_value(
                        span(comm),
                        "go.receive",
                        vec![operands[0]],
                        EffectMask::possible(channel_bits()),
                        "",
                    );
                    let ok = self.emit_value(
                        span(comm),
                        "go.receive.ok",
                        vec![received],
                        EffectMask::NONE,
                        "bool",
                    );
                    self.set_bool(ok);
                    if let Some(left) = field(comm, "left") {
                        let targets = expr_nodes(left);
                        let values = [received, ok];
                        for (index, target) in targets.into_iter().enumerate() {
                            let value = values.get(index).copied().unwrap_or(received);
                            if target.kind() == "identifier" && text(target, self.src) == "_" {
                                continue;
                            }
                            if target.kind() == "identifier" {
                                let name = text(target, self.src).trim();
                                self.store_local_bind(name, value, span(target), None);
                            } else {
                                self.store_target(target, value, span(target), None);
                            }
                        }
                    }
                }
            }
            if let Some(body) = children(case)
                .into_iter()
                .find(|child| child.kind() == "statement_list")
            {
                for stmt in children(body) {
                    self.statement(stmt);
                }
            }
            self.restore_scope(old);
            if let Some(edge) = self.leave(FlowKind::Normal) {
                ends.push(edge);
            }
        }
        let frame = self.frames.pop().expect("select frame");
        ends.extend(frame.breaks);
        self.state = self.merge(ends, &span(node));
    }

    fn return_stmt(&mut self, node: Node<'t>) {
        if self.state.is_none() {
            return;
        }
        let raw_args: Vec<Node<'t>> = children(node).into_iter().flat_map(expr_nodes).collect();
        let result_count = self.unit.results.len();
        let values = if raw_args.is_empty() {
            self.named_result_values(span(node))
        } else if raw_args.len() == 1 && result_count > 1 {
            let rhs = raw_args[0];
            if rhs.kind() == "type_assertion_expression" && result_count == 2 {
                if let Some((value, ok)) = self.type_assertion_pair(rhs) {
                    vec![value, ok]
                } else {
                    vec![self.expression(rhs)]
                }
            } else {
                let base = self.expression(rhs);
                let mut out = vec![];
                for index in 0..result_count {
                    let ty = self
                        .unit
                        .results
                        .get(index)
                        .map(|(_, ty)| ty.clone())
                        .unwrap_or_default();
                    out.push(self.emit_value(
                        span(node),
                        &format!("go.tuple.get {index}"),
                        vec![base],
                        EffectMask::NONE,
                        ty.as_str(),
                    ));
                }
                out
            }
        } else {
            raw_args.iter().map(|node| self.expression(*node)).collect()
        };
        self.finish_return(span(node), values);
    }

    pub fn finish_return(&mut self, at: Span, values: Vec<ValueId>) {
        if self.state.is_none() {
            return;
        }
        if self.deferred.is_empty() {
            self.emit(
                at.clone(),
                Spec::new("go.return").args(values).results(0).no_split(),
            );
            let _ = self.leave(FlowKind::Return);
            return;
        }
        self.run_deferred_cleanup(at.clone(), false);
        if self.state.is_some() {
            self.emit(
                at,
                Spec::new("go.return").args(values).results(0).no_split(),
            );
            let _ = self.leave(FlowKind::Return);
        }
    }

    pub fn run_deferred_cleanup(&mut self, at: Span, _panic: bool) {
        let deferred = self.deferred.clone();
        for (index, call) in deferred.iter().enumerate().rev() {
            if self.state.is_none() {
                break;
            }
            let stack = self
                .state
                .as_ref()
                .and_then(|state| state.env.get("$stack").copied())
                .unwrap_or(self.unbound);
            let has = self
                .emit(
                    at.clone(),
                    Spec::new(format!("go.defer.has {index}"))
                        .args(vec![stack])
                        .results(1)
                        .result_type("bool")
                        .no_split(),
                )
                .value();
            self.set_bool(has);
            let (yes, no) = self.branch(at.clone(), has);
            self.state = self.merge(vec![yes], &at);
            if self.state.is_some() {
                let stack_now = self
                    .state
                    .as_ref()
                    .and_then(|state| state.env.get("$stack").copied())
                    .unwrap_or(self.unbound);
                let popped = self
                    .emit(
                        at.clone(),
                        Spec::new(format!("go.defer.pop {index}"))
                            .args(vec![stack_now])
                            .results(1)
                            .result_type("stack")
                            .no_split(),
                    )
                    .value();
                if let Some(state) = self.state.as_mut() {
                    state.env.insert("$stack".into(), popped);
                }
                let mut args = vec![];
                for arg_index in 0..call.plan.arg_count {
                    let arg = self
                        .emit(
                            at.clone(),
                            Spec::new(format!("go.defer.arg {index}.{arg_index}"))
                                .args(vec![stack_now])
                                .results(1)
                                .result_type("")
                                .no_split(),
                        )
                        .value();
                    args.push(arg);
                }
                let _ = self.invoke_prepared(&call.plan, args, true);
            }
            let yes_exit = self.leave(FlowKind::Finally);
            self.state = self.merge(vec![no], &at);
            let no_exit = self.leave(FlowKind::Normal);
            self.state = self.merge(yes_exit.into_iter().chain(no_exit).collect(), &at);
            let _ = call.span;
        }
        if self.state.is_some() && self.dynamic_defer {
            let stack = self
                .state
                .as_ref()
                .and_then(|state| state.env.get("$stack").copied())
                .unwrap_or(self.unbound);
            let _ = self.dynamic_value(
                at,
                "go.defer.drain",
                vec![stack],
                OriginKind::DynamicCall,
                "defer inside a loop has a dynamic stack depth",
            );
        }
    }

    pub fn build_exception_handler(&mut self) {
        let edges = std::mem::take(&mut self.exception_edges);
        if edges.is_empty() {
            return;
        }
        self.state = None;
        let span = self.ir.span.clone();
        self.state = self.merge(edges, &span);
        if self.state.is_none() {
            return;
        }
        self.in_cleanup = true;
        self.run_deferred_cleanup(span.clone(), true);
        if self.state.is_some() {
            self.emit(
                span,
                Spec::new("go.raise")
                    .results(0)
                    .effects(EffectMask::certain(EffectMask::RAISE))
                    .no_split(),
            );
            let _ = self.leave(FlowKind::Raise);
        }
        self.in_cleanup = false;
    }

    fn transfer_stmt(&mut self, node: Node<'t>) {
        let continue_stmt = node.kind() == "continue_statement";
        let label = children(node)
            .first()
            .map(|child| text(*child, self.src).trim().to_owned())
            .unwrap_or_default();
        self.effect(
            span(node),
            if continue_stmt {
                "go.continue"
            } else {
                "go.break"
            },
            vec![],
            EffectMask::NONE,
        );
        let Some(edge) = self.leave(FlowKind::Normal) else {
            return;
        };
        let target = self.frames.iter_mut().rev().find(|frame| {
            (!continue_stmt || frame.looping) && (label.is_empty() || frame.label == label)
        });
        if let Some(frame) = target {
            if continue_stmt {
                frame.continues.push(edge);
            } else {
                frame.breaks.push(edge);
            }
        }
    }

    fn goto_stmt(&mut self, node: Node<'t>) {
        let label = children(node)
            .first()
            .map(|child| text(*child, self.src).trim().to_owned())
            .unwrap_or_default();
        self.effect(span(node), "go.goto", vec![], EffectMask::NONE);
        let Some(edge) = self.leave(FlowKind::Normal) else {
            return;
        };
        if let Some(header) = self.labels.get(&label).cloned() {
            self.connect_back(&header, edge.edge, &edge.env);
        } else {
            self.pending_gotos.entry(label).or_default().push(edge);
        }
    }

    fn labeled_stmt(&mut self, node: Node<'t>) {
        let label_field = field(node, "label");
        let label = label_field
            .map(|n| text(n, self.src).trim().to_owned())
            .unwrap_or_default();
        let inner = children(node)
            .into_iter()
            .find(|child| Some(child.id()) != label_field.map(|l| l.id()));
        let mut incoming = self.pending_gotos.remove(&label).unwrap_or_default();
        if self.state.is_some() {
            if let Some(edge) = self.leave(FlowKind::Normal) {
                incoming.push(edge);
            }
        }
        if incoming.is_empty() {
            if let Some(inner) = inner {
                self.statement_with_label(inner, &label);
            }
            return;
        }
        let Some(header) = self.create_header(incoming, &span(node)) else {
            return;
        };
        self.labels.insert(label.clone(), header);
        self.effect(span(node), "go.label", vec![], EffectMask::NONE);
        if let Some(inner) = inner {
            self.statement_with_label(inner, &label);
        }
    }
}
