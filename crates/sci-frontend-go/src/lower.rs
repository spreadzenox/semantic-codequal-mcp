mod expr;
mod flow;

use crate::scope::*;
use crate::types::*;
use sci_ir::*;
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

pub(super) fn module(path: &str, src: &str, root: Node<'_>) -> ModuleIr {
    let digest = blake3::hash(src.as_bytes()).to_hex().to_string();
    let file = File::collect(root, src);
    let functions = file
        .units
        .iter()
        .enumerate()
        .map(|(index, unit)| Builder::new(&file, unit, index as FnId, path, &digest, src).build())
        .collect();
    ModuleIr {
        schema_version: SCHEMA_VERSION_V2,
        language: Language::Go,
        files: vec![SourceFile {
            id: 0,
            path: path.into(),
            digest,
        }],
        functions,
    }
}

pub(super) fn span(node: Node<'_>) -> Span {
    Span {
        file: 0,
        start: node.start_byte() as u64,
        end: node.end_byte() as u64,
    }
}

pub(super) fn default_range() -> ValueRange {
    ValueRange {
        repr: "any".into(),
        lower: None,
        upper: None,
        finite: true,
        may_nan: true,
        may_neg_inf: true,
        may_pos_inf: true,
        may_neg_zero: true,
    }
}

#[derive(Clone)]
pub(super) struct Spec {
    pub opcode: String,
    pub args: Vec<ValueId>,
    pub effects: EffectMask,
    pub results: usize,
    pub result_types: Vec<String>,
    pub opaque: Option<(OriginKind, String)>,
    pub allocation: bool,
    pub target: Option<ValueId>,
    pub deps: Vec<DepId>,
    pub no_split: bool,
}

impl Spec {
    pub fn new(opcode: impl Into<String>) -> Self {
        Self {
            opcode: opcode.into(),
            args: vec![],
            effects: EffectMask::NONE,
            results: 1,
            result_types: vec![],
            opaque: None,
            allocation: false,
            target: None,
            deps: vec![],
            no_split: false,
        }
    }
    pub fn args(mut self, args: Vec<ValueId>) -> Self {
        self.args = args;
        self
    }
    pub fn effects(mut self, effects: EffectMask) -> Self {
        self.effects = effects;
        self
    }
    pub fn results(mut self, count: usize) -> Self {
        self.results = count;
        self
    }
    pub fn result_type(mut self, ty: impl Into<String>) -> Self {
        self.result_types = vec![ty.into()];
        self
    }
    pub fn opaque(mut self, kind: OriginKind, reason: impl Into<String>) -> Self {
        self.opaque = Some((kind, reason.into()));
        self
    }
    pub fn allocation(mut self) -> Self {
        self.effects = self.effects.then(&EffectMask::certain(EffectMask::ALLOC));
        self.allocation = true;
        self
    }
    pub fn target(mut self, target: ValueId) -> Self {
        self.target = Some(target);
        self
    }
    pub fn dep(mut self, dep: DepId) -> Self {
        self.deps.push(dep);
        self
    }
    pub fn no_split(mut self) -> Self {
        self.no_split = true;
        self
    }
}

pub(super) struct Emitted {
    pub inst: InstId,
    pub values: Vec<ValueId>,
    pub origin: Option<UnknownOrigin>,
}

impl Emitted {
    pub fn value(&self) -> ValueId {
        self.values[0]
    }
}

#[derive(Clone)]
pub(super) struct State {
    pub block: BlockId,
    pub env: BTreeMap<String, ValueId>,
}

pub(super) struct Incoming {
    pub edge: Id,
    pub env: BTreeMap<String, ValueId>,
}

#[derive(Clone)]
pub(super) struct Header {
    pub block: BlockId,
    pub slots: Vec<(String, usize)>,
}

pub(super) struct Frame {
    pub label: String,
    pub looping: bool,
    pub breaks: Vec<Incoming>,
    pub continues: Vec<Incoming>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Binding {
    Function { id: FnId, guarded: bool },
    Import(DepId),
    Builtin(String),
}

#[derive(Clone)]
pub(super) enum CallKind {
    Direct {
        targets: Vec<CallTarget>,
        receiver_index: Option<usize>,
        receiver_pointer: bool,
    },
    Builtin {
        name: String,
        result_type: String,
    },
    External {
        dep: DepId,
        symbol: String,
    },
    Dynamic {
        reason: String,
        kind: OriginKind,
        deps: Vec<DepId>,
    },
}

#[derive(Clone)]
pub(super) struct CallPlan {
    pub span: Span,
    pub kind: CallKind,
    pub args: Vec<ValueId>,
    pub arg_count: usize,
    pub result_types: Vec<String>,
}

#[derive(Clone)]
pub(super) struct DeferredCall {
    pub plan: CallPlan,
    pub span: Span,
}

pub(super) struct Builder<'a, 't> {
    pub file: &'a File<'t>,
    pub unit: &'a Unit<'t>,
    pub path: &'a str,
    pub digest: &'a str,
    pub src: &'a str,
    pub ir: FunctionIr,
    pub state: Option<State>,
    pub next_inst: InstId,
    pub unbound: ValueId,
    pub bindings: BTreeMap<ValueId, Binding>,
    pub concrete: BTreeMap<ValueId, String>,
    pub open_values: BTreeSet<ValueId>,
    pub type_hints: BTreeMap<ValueId, String>,
    pub recovery: BTreeMap<usize, ValueId>,
    pub labels: BTreeMap<String, Header>,
    pub pending_gotos: BTreeMap<String, Vec<Incoming>>,
    pub frames: Vec<Frame>,
    pub deferred: Vec<DeferredCall>,
    pub dynamic_defer: bool,
    pub exception_edges: Vec<Incoming>,
    pub in_cleanup: bool,
}

impl<'a, 't> Builder<'a, 't> {
    pub fn new(
        file: &'a File<'t>,
        unit: &'a Unit<'t>,
        id: FnId,
        path: &'a str,
        digest: &'a str,
        src: &'a str,
    ) -> Self {
        let fn_span = if unit.kind == UnitKind::Package {
            Span {
                file: 0,
                start: 0,
                end: src.len() as u64,
            }
        } else {
            span(unit.node)
        };
        let ir = FunctionIr {
            id,
            span: fn_span,
            entry: 0,
            params: vec![],
            values: vec![],
            blocks: vec![Block {
                id: 0,
                insts: vec![],
            }],
            cfg: vec![],
            dfg: vec![],
            pdg: vec![],
            expressions: vec![],
            constraints: vec![],
            aliases: vec![],
            assumptions: vec![],
            unknowns: vec![],
            calls: vec![],
            external_deps: file.deps.clone(),
        };
        Self {
            file,
            unit,
            path,
            digest,
            src,
            ir,
            state: Some(State {
                block: 0,
                env: BTreeMap::new(),
            }),
            next_inst: 0,
            unbound: 0,
            bindings: BTreeMap::new(),
            concrete: BTreeMap::new(),
            open_values: BTreeSet::new(),
            type_hints: BTreeMap::new(),
            recovery: BTreeMap::new(),
            labels: BTreeMap::new(),
            pending_gotos: BTreeMap::new(),
            frames: vec![],
            deferred: vec![],
            dynamic_defer: false,
            exception_edges: vec![],
            in_cleanup: false,
        }
    }

    pub fn build(mut self) -> FunctionIr {
        self.initialize();
        self.diagnostics(self.unit.node, true);
        self.lower_unit_body();
        self.finalize()
    }

    pub fn symbolic(
        &mut self,
        op: &str,
        args: Vec<ExprId>,
        value: Option<ValueId>,
        literal: Option<String>,
        symbol: Option<SymbolId>,
    ) -> ExprId {
        let id = self.ir.expressions.len() as ExprId;
        self.ir.expressions.push(SymbolicExpr {
            id,
            op: op.to_owned(),
            args,
            value,
            literal,
            symbol,
        });
        id
    }

    pub fn param_value(&mut self, ty: &str) -> ValueId {
        let id = self.ir.values.len() as ValueId;
        let types = if ty.is_empty() {
            Knowledge::Approx(TypeSet::any())
        } else {
            Knowledge::Approx(TypeSet::closed([ty]))
        };
        let declared_types = if ty.is_empty() {
            None
        } else {
            Some(TypeSet::closed([ty]))
        };
        let expr = self.symbolic("value", vec![], Some(id), None, None);
        self.ir.values.push(Value {
            id,
            declared_types,
            types,
            range: Knowledge::Approx(default_range()),
            expr: Knowledge::Exact(expr),
        });
        self.ir.params.push(id);
        if !ty.is_empty() {
            self.type_hints.insert(id, ty.to_owned());
        }
        id
    }

    pub fn value(
        &mut self,
        id: ValueId,
        types: Knowledge<TypeSet>,
        expr: Knowledge<ExprId>,
        declared_types: Option<TypeSet>,
        ty_hint: Option<&str>,
    ) -> ValueId {
        debug_assert_eq!(id as usize, self.ir.values.len());
        self.ir.values.push(Value {
            id,
            declared_types,
            types,
            range: Knowledge::Approx(default_range()),
            expr,
        });
        if let Some(ty) = ty_hint {
            if !ty.is_empty() {
                self.type_hints.insert(id, ty.to_owned());
            }
        }
        id
    }

    #[allow(clippy::too_many_arguments)]
    pub fn origin(
        &mut self,
        kind: OriginKind,
        reason: String,
        span: Span,
        inst: Option<InstId>,
        operands: Vec<ValueId>,
        effects: EffectMask,
        results: Vec<ValueId>,
        deps: Vec<DepId>,
    ) -> UnknownOrigin {
        let ordinal = self.ir.unknowns.len() as u32;
        let id = symbol_id(
            "go/opaque",
            &[
                self.path.as_bytes(),
                self.digest.as_bytes(),
                &self.ir.id.to_le_bytes(),
                &span.start.to_le_bytes(),
                &span.end.to_le_bytes(),
                &ordinal.to_le_bytes(),
                reason.as_bytes(),
            ],
        );
        let origin = UnknownOrigin {
            id,
            kind,
            reason,
            span,
            inst,
            operands,
            results,
            dependencies: deps,
            effects,
            causes: vec![],
        };
        self.ir.unknowns.push(origin.clone());
        origin
    }

    pub fn emit(&mut self, span: Span, mut spec: Spec) -> Emitted {
        let id = self.next_inst;
        self.next_inst += 1;
        let block = self
            .state
            .as_ref()
            .expect("instruction requires reachable block")
            .block;
        let bits = spec.effects.may;
        let reads_memory = bits & (EffectMask::READ | EffectMask::WRITE) != 0;
        let writes_memory = bits & EffectMask::WRITE != 0;
        if reads_memory {
            let memory = *self
                .state
                .as_ref()
                .expect("reachable state")
                .env
                .get("$mem")
                .expect("memory state initialized");
            spec.args.push(memory);
        }
        let primary_count = spec.results;
        let total_count = primary_count + usize::from(writes_memory);
        let first_value = self.ir.values.len() as ValueId;
        let all_results: Vec<ValueId> = (0..total_count)
            .map(|offset| first_value + offset as ValueId)
            .collect();

        let origin = if let Some((kind, reason)) = spec.opaque.take() {
            let mut item = self.origin(
                kind,
                reason,
                span.clone(),
                Some(id),
                spec.args.clone(),
                spec.effects.clone(),
                all_results.clone(),
                spec.deps.clone(),
            );
            let symbol = self.symbolic("symbol", vec![], None, None, Some(item.id.clone()));
            let reason = self.symbolic("literal", vec![], None, Some(item.reason.clone()), None);
            self.symbolic("go.origin_reason", vec![symbol, reason], None, None, None);
            item.causes = vec![];
            Some(item)
        } else {
            None
        };

        for (index, value_id) in all_results.iter().copied().enumerate() {
            let is_memory = writes_memory && index == primary_count;
            if is_memory {
                let expr = self.symbolic("value", vec![], Some(value_id), None, None);
                self.value(
                    value_id,
                    Knowledge::Approx(TypeSet::closed(["memory"])),
                    Knowledge::Exact(expr),
                    None,
                    None,
                );
            } else if let Some(origin) = &origin {
                self.value(
                    value_id,
                    Knowledge::Unknown(origin.clone()),
                    Knowledge::Unknown(origin.clone()),
                    None,
                    None,
                );
            } else {
                let ty = spec.result_types.get(index).cloned().unwrap_or_default();
                let (types, declared) = if ty.is_empty() {
                    (Knowledge::Approx(TypeSet::any()), None)
                } else {
                    (Knowledge::Approx(TypeSet::closed([ty.as_str()])), None)
                };
                let expr = self.symbolic("value", vec![], Some(value_id), None, None);
                self.value(
                    value_id,
                    types,
                    Knowledge::Exact(expr),
                    declared,
                    if ty.is_empty() {
                        None
                    } else {
                        Some(ty.as_str())
                    },
                );
            }
        }

        let allocation = if spec.allocation {
            let object = all_results.first().copied();
            object.map(|object| {
                let size = self.symbolic("go.sizeof", vec![], Some(object), None, None);
                Allocation {
                    object,
                    size_bytes: Knowledge::Approx(size),
                    escapes: Knowledge::Approx(true),
                }
            })
        } else {
            None
        };

        let mut mutations = vec![];
        if writes_memory {
            let before = *spec.args.last().expect("memory state operand");
            let after = *all_results.last().expect("memory state result");
            mutations.push(Mutation {
                target: spec.target.unwrap_or(before),
                before,
                after,
                guard: None,
            });
            self.state
                .as_mut()
                .expect("reachable state")
                .env
                .insert("$mem".into(), after);
        }

        let raises = if bits & EffectMask::RAISE == 0 {
            Knowledge::Exact(TypeSet::closed(Vec::<String>::new()))
        } else if let Some(origin) = &origin {
            Knowledge::Unknown(origin.clone())
        } else {
            Knowledge::Approx(TypeSet::any())
        };

        let instruction = Instruction {
            id,
            opcode: spec.opcode.clone(),
            args: spec.args,
            results: all_results.clone(),
            phi_inputs: vec![],
            effects: spec.effects,
            mutations,
            raises,
            allocation,
            span: span.clone(),
        };
        self.ir.blocks[block as usize].insts.push(instruction);

        if !spec.no_split
            && !self.in_cleanup
            && bits & EffectMask::RAISE != 0
            && spec.opcode != "go.panic"
            && !spec.opcode.starts_with("go.syntax.unknown")
        {
            self.split_exception();
        }

        let primary = all_results[..primary_count].to_vec();
        Emitted {
            inst: id,
            values: primary,
            origin,
        }
    }

    pub fn effect(&mut self, span: Span, opcode: &str, args: Vec<ValueId>, effects: EffectMask) {
        self.emit(
            span,
            Spec::new(opcode)
                .args(args)
                .effects(effects)
                .results(0)
                .no_split(),
        );
    }

    pub fn emit_value(
        &mut self,
        span: Span,
        opcode: &str,
        args: Vec<ValueId>,
        effects: EffectMask,
        ty: &str,
    ) -> ValueId {
        self.emit(
            span,
            Spec::new(opcode)
                .args(args)
                .effects(effects)
                .result_type(ty),
        )
        .value()
    }

    pub fn emit_inst_only(
        &mut self,
        span: Span,
        opcode: &str,
        args: Vec<ValueId>,
        effects: EffectMask,
        ty: &str,
    ) -> ValueId {
        self.emit(
            span,
            Spec::new(opcode)
                .args(args)
                .effects(effects)
                .result_type(ty)
                .no_split(),
        )
        .value()
    }

    pub fn ensure_bool(&mut self, span: Span, value: ValueId) -> ValueId {
        if let Knowledge::Exact(types) = &self.ir.values[value as usize].types {
            if !types.open && types.atoms.len() == 1 && types.atoms[0] == "bool" {
                return value;
            }
        }
        let out = self.emit_value(span, "go.truth", vec![value], EffectMask::NONE, "bool");
        self.ir.values[out as usize].types = Knowledge::Exact(TypeSet::closed(["bool"]));
        out
    }

    pub fn set_bool(&mut self, value: ValueId) {
        self.ir.values[value as usize].types = Knowledge::Exact(TypeSet::closed(["bool"]));
    }

    pub fn add_alias(&mut self, left: ValueId, right: ValueId, kind: AliasKind) {
        if left == right && kind == AliasKind::Disjoint {
            return;
        }
        let (l, r) = (left.min(right), left.max(right));
        if self
            .ir
            .aliases
            .iter()
            .any(|a| a.left.min(a.right) == l && a.left.max(a.right) == r)
        {
            return;
        }
        self.ir.aliases.push(Alias {
            left: l,
            right: r,
            fact: Knowledge::Exact(kind),
        });
    }

    pub fn add_call_site(&mut self, inst: InstId, targets: Knowledge<Vec<CallTarget>>) {
        self.ir.calls.push(CallSite { inst, targets });
    }

    pub fn arc(&mut self, state: &State, kind: FlowKind, guard: Option<ConstraintId>) -> Incoming {
        let edge = self.ir.cfg.len() as Id;
        self.ir.cfg.push(CfgEdge {
            id: edge,
            from: state.block,
            to: None,
            kind,
            guard,
        });
        Incoming {
            edge,
            env: state.env.clone(),
        }
    }

    pub fn leave(&mut self, kind: FlowKind) -> Option<Incoming> {
        let state = self.state.take()?;
        Some(self.arc(&state, kind, None))
    }

    pub fn branch(&mut self, span: Span, value: ValueId) -> (Incoming, Incoming) {
        let cond = self.ensure_bool(span.clone(), value);
        let predicate = self.symbolic("value", vec![], Some(cond), None, None);
        let positive = self.ir.constraints.len() as ConstraintId;
        self.ir.constraints.push(Constraint {
            id: positive,
            predicate,
        });
        let negative_expr = self.symbolic("not", vec![predicate], None, None, None);
        let negative = self.ir.constraints.len() as ConstraintId;
        self.ir.constraints.push(Constraint {
            id: negative,
            predicate: negative_expr,
        });
        self.effect(span, "go.branch", vec![cond], EffectMask::NONE);
        let state = self.state.take().expect("reachable branch");
        (
            self.arc(&state, FlowKind::True, Some(positive)),
            self.arc(&state, FlowKind::False, Some(negative)),
        )
    }

    pub fn split_exception(&mut self) {
        let Some(state) = self.state.take() else {
            return;
        };
        let exceptional = self.arc(&state, FlowKind::Exception, None);
        self.exception_edges.push(exceptional);
        let normal = self.arc(&state, FlowKind::Normal, None);
        self.state = self.merge(vec![normal], &self.ir.span.clone());
    }

    pub fn new_block(&mut self) -> BlockId {
        let id = self.ir.blocks.len() as BlockId;
        self.ir.blocks.push(Block { id, insts: vec![] });
        id
    }

    pub fn connect(&mut self, edge: Id, to: BlockId) {
        self.ir.cfg[edge as usize].to = Some(to);
    }

    pub fn type_text(&self, value: ValueId) -> String {
        if let Some(ty) = self.type_hints.get(&value) {
            return ty.clone();
        }
        if let Some(ty) = self.ir.values[value as usize]
            .declared_types
            .as_ref()
            .and_then(|t| t.atoms.first())
        {
            return ty.clone();
        }
        match &self.ir.values[value as usize].types {
            Knowledge::Exact(t) | Knowledge::Approx(t) | Knowledge::Conditional(t, _) => {
                if !t.open && t.atoms.len() == 1 {
                    t.atoms[0].clone()
                } else {
                    String::new()
                }
            }
            Knowledge::Unknown(_) => String::new(),
        }
    }

    pub fn make_phi(&mut self, block: BlockId, span: Span, inputs: Vec<PhiInput>) -> ValueId {
        let inst_id = self.next_inst;
        self.next_inst += 1;
        let value_id = self.ir.values.len() as ValueId;
        let mut ty: Option<String> = None;
        let mut same = true;
        for input in &inputs {
            let text = self.type_text(input.value);
            match &ty {
                None => ty = Some(text),
                Some(existing) if existing != &text => same = false,
                _ => {}
            }
        }
        let known_type = if same {
            ty.as_deref().filter(|t| !t.is_empty()).map(str::to_owned)
        } else {
            None
        };
        let types = if let Some(ty) = &known_type {
            Knowledge::Approx(TypeSet::closed([ty.as_str()]))
        } else {
            Knowledge::Approx(TypeSet::any())
        };
        let expr = self.symbolic("value", vec![], Some(value_id), None, None);
        self.value(
            value_id,
            types,
            Knowledge::Exact(expr),
            None,
            known_type.as_deref(),
        );
        let inst = Instruction {
            id: inst_id,
            opcode: "phi".into(),
            args: vec![],
            results: vec![value_id],
            phi_inputs: inputs,
            effects: EffectMask::NONE,
            mutations: vec![],
            raises: Knowledge::Exact(TypeSet::closed(Vec::<String>::new())),
            allocation: None,
            span,
        };
        self.ir.blocks[block as usize].insts.push(inst);
        value_id
    }

    pub fn merge(&mut self, edges: Vec<Incoming>, span: &Span) -> Option<State> {
        if edges.is_empty() {
            return None;
        }
        let block = self.new_block();
        for edge in &edges {
            self.connect(edge.edge, block);
        }
        let keys: BTreeSet<String> = edges
            .iter()
            .flat_map(|edge| edge.env.keys().cloned())
            .collect();
        let mut env = BTreeMap::new();
        for key in keys {
            let inputs: Vec<PhiInput> = edges
                .iter()
                .map(|edge| PhiInput {
                    cfg_edge: edge.edge,
                    value: edge.env.get(&key).copied().unwrap_or(self.unbound),
                })
                .collect();
            let first = inputs[0].value;
            let value = if inputs.iter().all(|input| input.value == first) {
                first
            } else {
                self.make_phi(block, span.clone(), inputs)
            };
            env.insert(key, value);
        }
        Some(State { block, env })
    }

    pub fn create_header(&mut self, edges: Vec<Incoming>, span: &Span) -> Option<Header> {
        if edges.is_empty() {
            return None;
        }
        let block = self.new_block();
        for edge in &edges {
            self.connect(edge.edge, block);
        }
        let keys: BTreeSet<String> = edges
            .iter()
            .flat_map(|edge| edge.env.keys().cloned())
            .collect();
        let mut env = BTreeMap::new();
        let mut slots = vec![];
        for key in keys {
            let inputs: Vec<PhiInput> = edges
                .iter()
                .map(|edge| PhiInput {
                    cfg_edge: edge.edge,
                    value: edge.env.get(&key).copied().unwrap_or(self.unbound),
                })
                .collect();
            let value = self.make_phi(block, span.clone(), inputs);
            let inst_index = self.ir.blocks[block as usize].insts.len() - 1;
            slots.push((key.clone(), inst_index));
            env.insert(key, value);
        }
        self.state = Some(State { block, env });
        Some(Header { block, slots })
    }

    pub fn connect_back(&mut self, header: &Header, edge: Id, env: &BTreeMap<String, ValueId>) {
        self.ir.cfg[edge as usize].to = Some(header.block);
        for (key, inst_index) in &header.slots {
            let value = env.get(key).copied().unwrap_or(self.unbound);
            let inst = &mut self.ir.blocks[header.block as usize].insts[*inst_index];
            inst.phi_inputs.push(PhiInput {
                cfg_edge: edge,
                value,
            });
        }
    }

    fn finalize(mut self) -> FunctionIr {
        self.build_exception_handler();
        self.finish()
    }

    fn finish(mut self) -> FunctionIr {
        let mut definition = BTreeMap::new();
        for inst in self.ir.blocks.iter().flat_map(|block| &block.insts) {
            for &value in &inst.results {
                definition.insert(value, inst.id);
            }
        }
        let mut pdg = BTreeSet::new();
        for block in &self.ir.blocks {
            for inst in &block.insts {
                let args = inst.args.iter().map(|&value| (value, None));
                let phis = inst
                    .phi_inputs
                    .iter()
                    .map(|input| (input.value, Some(input.cfg_edge)));
                for (operand, (value, via)) in args.chain(phis).enumerate() {
                    self.ir.dfg.push(DfgEdge {
                        value,
                        user: inst.id,
                        operand: operand as u32,
                        via,
                    });
                    if let Some(&from) = definition.get(&value) {
                        pdg.insert((from, inst.id, Dependence::Data));
                    }
                }
                for mutation in &inst.mutations {
                    if let Some(&previous) = definition.get(&mutation.before) {
                        pdg.insert((previous, inst.id, Dependence::Memory));
                    }
                }
                if inst.effects.may & (EffectMask::READ | EffectMask::WRITE) != 0 {
                    if let Some(&producer) =
                        inst.args.last().and_then(|value| definition.get(value))
                    {
                        pdg.insert((producer, inst.id, Dependence::Memory));
                    }
                }
            }
        }
        let mut outgoing = BTreeMap::<_, Vec<_>>::new();
        for edge in &self.ir.cfg {
            outgoing.entry(edge.from).or_default().push(edge);
        }
        for block in &self.ir.blocks {
            let Some(source) = block.insts.last() else {
                continue;
            };
            for edge in outgoing.get(&block.id).into_iter().flatten() {
                let kind = match edge.kind {
                    FlowKind::Exception | FlowKind::Raise | FlowKind::Finally => {
                        Some(Dependence::Exception)
                    }
                    FlowKind::True | FlowKind::False | FlowKind::Yield | FlowKind::Resume => {
                        Some(Dependence::Control)
                    }
                    _ => None,
                };
                let Some(kind) = kind else {
                    continue;
                };
                let mut pending: Vec<_> = edge.to.into_iter().collect();
                let mut visited = BTreeSet::new();
                while let Some(next) = pending.pop() {
                    if next == block.id || !visited.insert(next) {
                        continue;
                    }
                    let to = &self.ir.blocks[next as usize];
                    for target in &to.insts {
                        pdg.insert((source.id, target.id, kind));
                    }
                    if to.insts.is_empty() {
                        pending.extend(
                            outgoing
                                .get(&next)
                                .into_iter()
                                .flatten()
                                .filter_map(|edge| edge.to),
                        );
                    }
                }
            }
        }
        add_effect_edges(&self.ir, &outgoing, &mut pdg);
        self.ir.pdg = pdg
            .into_iter()
            .map(|(from, to, kind)| PdgEdge { from, to, kind })
            .collect();
        self.ir
    }
}

fn add_effect_edges(
    ir: &FunctionIr,
    outgoing: &BTreeMap<BlockId, Vec<&CfgEdge>>,
    pdg: &mut BTreeSet<(InstId, InstId, Dependence)>,
) {
    let mut first = BTreeMap::new();
    let mut last = BTreeMap::new();
    for block in &ir.blocks {
        for inst in block
            .insts
            .iter()
            .filter(|inst| inst.effects.may & !EffectMask::READ != 0)
        {
            first.entry(block.id).or_insert(inst.id);
            if let Some(previous) = last.insert(block.id, inst.id) {
                pdg.insert((previous, inst.id, Dependence::Effect));
            }
        }
    }
    for (block, inst) in last {
        let mut work = vec![block];
        let mut visited = BTreeSet::new();
        while let Some(current) = work.pop() {
            if !visited.insert(current) {
                continue;
            }
            for next in outgoing
                .get(&current)
                .into_iter()
                .flatten()
                .filter_map(|edge| edge.to)
            {
                if let Some(&target) = first.get(&next) {
                    pdg.insert((inst, target, Dependence::Effect));
                } else {
                    work.push(next);
                }
            }
        }
    }
}
