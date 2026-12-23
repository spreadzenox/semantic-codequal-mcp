//! Conservative lowering of Rust function units to SSA-form semantic IR.

mod expr;
mod flow;

use crate::scope::{children, free_names, text, unit_boundary, Unit, UnitKind, Units};
use crate::types::{Receiver, Ty};
use sci_ir::*;
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

const MEM: &str = "\0mem";

type Env = BTreeMap<String, ValueId>;
/// Slot key -> moved on every incoming path (`true`) or on some path (`false`).
type Moves = BTreeMap<String, bool>;

#[derive(Clone)]
struct State {
    block: BlockId,
    env: Env,
    moved: Moves,
}

struct Incoming {
    edge: Id,
    env: Env,
    moved: Moves,
}

#[derive(Clone)]
struct Slot {
    name: String,
    mutable: bool,
    ty: Ty,
    span: Span,
}

#[derive(Default)]
struct Scope {
    restore: Vec<(String, Option<String>)>,
    declared: Vec<String>,
}

struct LoopFrame {
    label: Option<String>,
    breaks: Vec<Incoming>,
    /// `None` for labeled blocks, which accept only `break`.
    continues: Option<Vec<Incoming>>,
    scope_depth: usize,
    result: String,
}

struct Spec<'a> {
    opcode: &'a str,
    args: Vec<ValueId>,
    effects: EffectMask,
    results: usize,
    opaque: Option<(OriginKind, String)>,
    allocation: bool,
    /// Memory mutation target (defaults to the memory state itself).
    target: Option<ValueId>,
    deps: Vec<DepId>,
    /// A write to a local owned value: `(target, before)`; result 0 is `after`.
    local: Option<(ValueId, ValueId)>,
    /// Slots whose value this operation may replace (mutable borrows, captures).
    refresh: Vec<String>,
    split: bool,
    /// Thread the memory state through reads/writes (off for local writes).
    thread_memory: bool,
}

impl<'a> Spec<'a> {
    fn new(opcode: &'a str, args: Vec<ValueId>) -> Self {
        Self {
            opcode,
            args,
            effects: EffectMask::NONE,
            results: 1,
            opaque: None,
            allocation: false,
            target: None,
            deps: vec![],
            local: None,
            refresh: vec![],
            split: true,
            thread_memory: true,
        }
    }

    fn effects(mut self, effects: EffectMask) -> Self {
        self.effects = effects;
        self
    }

    fn opaque(mut self, kind: OriginKind, reason: impl Into<String>) -> Self {
        self.opaque = Some((kind, reason.into()));
        self
    }

    fn allocation(mut self) -> Self {
        self.effects = self.effects.then(&EffectMask::possible(EffectMask::ALLOC));
        self.allocation = true;
        self
    }

    fn results(mut self, count: usize) -> Self {
        self.results = count;
        self
    }
}

struct Emitted {
    inst: InstId,
    values: Vec<ValueId>,
    origin: Option<UnknownOrigin>,
}

impl Emitted {
    fn value(&self) -> ValueId {
        self.values[0]
    }
}

struct Builder<'a, 'tree> {
    unit: &'a Unit<'tree>,
    units: &'a Units<'tree>,
    path: &'a str,
    digest: &'a str,
    source: &'a str,
    ir: FunctionIr,
    state: Option<State>,
    next_inst: InstId,
    unit_value: ValueId,
    slots: BTreeMap<String, Slot>,
    names: BTreeMap<String, String>,
    scopes: Vec<Scope>,
    next_slot: u32,
    tys: BTreeMap<ValueId, Ty>,
    bindings: BTreeMap<ValueId, FnId>,
    captures: BTreeMap<ValueId, Vec<String>>,
    mut_borrows: BTreeMap<ValueId, String>,
    external: BTreeMap<String, DepId>,
    loops: Vec<LoopFrame>,
    try_frames: Vec<(String, Vec<Incoming>)>,
    recovery: BTreeMap<usize, ValueId>,
    unsafe_depth: usize,
    next_key: u32,
    aliases: BTreeSet<(ValueId, ValueId)>,
    /// Owned results of opaque producers (calls, macros, awaits): their
    /// drop glue is unknown even when their type is.
    produced: BTreeSet<ValueId>,
}

pub(crate) fn lower<'a, 'tree>(
    unit: &'a Unit<'tree>,
    units: &'a Units<'tree>,
    path: &'a str,
    digest: &'a str,
    source: &'a str,
) -> FunctionIr {
    let span = if unit.kind == UnitKind::Module {
        Span {
            file: 0,
            start: 0,
            end: source.len() as u64,
        }
    } else {
        span(unit.node)
    };
    let mut builder = Builder {
        unit,
        units,
        path,
        digest,
        source,
        ir: FunctionIr {
            id: unit.id,
            span,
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
            external_deps: vec![],
        },
        state: Some(State {
            block: 0,
            env: Env::new(),
            moved: Moves::new(),
        }),
        next_inst: 0,
        unit_value: 0,
        slots: BTreeMap::new(),
        names: BTreeMap::new(),
        scopes: vec![Scope::default()],
        next_slot: 0,
        tys: BTreeMap::new(),
        bindings: BTreeMap::new(),
        captures: BTreeMap::new(),
        mut_borrows: BTreeMap::new(),
        external: BTreeMap::new(),
        loops: vec![],
        try_frames: vec![],
        recovery: BTreeMap::new(),
        unsafe_depth: 0,
        next_key: 0,
        aliases: BTreeSet::new(),
        produced: BTreeSet::new(),
    };
    builder.initialize();
    builder.diagnostics(unit.node, true);
    let end = span_for_end(&builder.ir.span);
    match unit.kind {
        UnitKind::Module => {
            builder.module_items(unit.node);
            if builder.state.is_some() {
                let value = builder.unit_value;
                builder.return_value(end, value);
            }
        }
        UnitKind::Function | UnitKind::Async => {
            let body = unit
                .node
                .child_by_field_name("body")
                .or_else(|| children(unit.node).find(|child| child.kind() == "block"));
            let value = match body {
                Some(body) => builder.block_value(body),
                None => builder.unit_value,
            };
            if builder.state.is_some() {
                builder.return_value(end, value);
            }
        }
        UnitKind::Closure => {
            let value = match unit.node.child_by_field_name("body") {
                Some(body) => {
                    let value = builder.expression(body);
                    builder.consume(body, value)
                }
                None => builder.unit_value,
            };
            if builder.state.is_some() {
                builder.return_value(end, value);
            }
        }
    }
    builder.finish()
}

fn span(node: Node<'_>) -> Span {
    Span {
        file: 0,
        start: node.start_byte() as u64,
        end: node.end_byte() as u64,
    }
}

fn span_for_end(span: &Span) -> Span {
    Span {
        file: span.file,
        start: span.end,
        end: span.end,
    }
}

impl<'tree> Builder<'_, 'tree> {
    fn text(&self, node: Node<'_>) -> &str {
        text(node, self.source)
    }

    fn initialize(&mut self) {
        let start = Span {
            end: self.ir.span.start,
            ..self.ir.span.clone()
        };
        let memory = self
            .emit(start.clone(), Spec::new("mem.state", vec![]))
            .value();
        self.state_mut().env.insert(MEM.to_owned(), memory);
        self.unit_value = self
            .emit(start.clone(), Spec::new("rs.unit", vec![]))
            .value();
        self.set_exact(self.unit_value, "()");
        self.tys.insert(self.unit_value, Ty::Unit);
        let unit = self.unit;
        match unit.kind {
            UnitKind::Function => {
                if let Some(params) = unit.node.child_by_field_name("parameters") {
                    for param in children(params) {
                        self.parameter(param);
                    }
                }
            }
            UnitKind::Closure => {
                if let Some(params) = unit.node.child_by_field_name("parameters") {
                    for param in children(params) {
                        self.parameter(param);
                    }
                }
                self.capture_params(start.clone());
            }
            UnitKind::Async => self.capture_params(start.clone()),
            UnitKind::Module => {}
        }
        if unit.is_unsafe {
            self.unsafe_barrier(
                start.clone(),
                "unsafe fn body may break aliasing and validity invariants",
            );
        }
        if unit.is_async || unit.kind == UnitKind::Async {
            // A future's body runs only when polled: an explicit suspension point.
            let mut spec = Spec::new("rs.async.start", vec![])
                .effects(EffectMask::possible(EffectMask::SUSPEND))
                .results(0);
            spec.split = false;
            self.emit(start, spec);
        }
    }

    fn capture_params(&mut self, start: Span) {
        for name in free_names(self.unit.node, self.source) {
            if name != "self" && self.resolve_item(std::slice::from_ref(&name)).is_some() {
                continue;
            }
            let origin = self.origin(
                OriginKind::Widening,
                format!("captured variable {name} from enclosing scope"),
                start.clone(),
                None,
                vec![],
                EffectMask::NONE,
            );
            let value = self.value(&origin, None);
            self.ir.params.push(value);
            let label = self.symbolic("rs.capture", vec![], None, Some(name.clone()), None);
            self.ir.values[value as usize].expr = Knowledge::Exact(label);
            let ty = if name == "self" {
                self.unit
                    .self_ty
                    .clone()
                    .map_or(Ty::Unknown, |inner| Ty::Ref {
                        mutable: false,
                        inner: Box::new(inner),
                    })
            } else {
                Ty::Unknown
            };
            self.declare(&name, value, true, ty, start.clone());
        }
    }

    fn parameter(&mut self, param: Node<'tree>) {
        let at = span(param);
        let (pattern, ty, mutable) = match param.kind() {
            "self_parameter" => {
                let spelled = self.text(param).to_owned();
                let self_ty = self.unit.self_ty.clone().unwrap_or(Ty::Unknown);
                let ty = match self.unit.receiver {
                    Receiver::Ref => Ty::Ref {
                        mutable: false,
                        inner: Box::new(self_ty),
                    },
                    Receiver::RefMut => Ty::Ref {
                        mutable: true,
                        inner: Box::new(self_ty),
                    },
                    _ => self_ty,
                };
                let origin = self.origin(
                    OriginKind::Widening,
                    "receiver supplied by caller".into(),
                    at.clone(),
                    None,
                    vec![],
                    EffectMask::NONE,
                );
                let value = self.value(&origin, None);
                self.ir.params.push(value);
                if let Some(atom) = ty.atom() {
                    self.ir.values[value as usize].declared_types = Some(TypeSet::closed([atom]));
                }
                let label =
                    self.symbolic("rs.param.self", vec![], None, Some(spelled.clone()), None);
                self.ir.values[value as usize].expr = Knowledge::Exact(label);
                let mutable = !spelled.starts_with('&') && spelled.starts_with("mut");
                self.declare("self", value, mutable, ty, at);
                return;
            }
            "parameter" => (
                param.child_by_field_name("pattern"),
                param.child_by_field_name("type"),
                false,
            ),
            _ => (Some(param), None, false),
        };
        let declared = ty.map(|ty| self.parse_type(ty));
        let origin = self.origin(
            OriginKind::Widening,
            "parameter value depends on caller".into(),
            at.clone(),
            None,
            vec![],
            EffectMask::NONE,
        );
        let value = self.value(&origin, None);
        self.ir.params.push(value);
        if let Some(ty_node) = ty {
            let spelled = self.text(ty_node).to_owned();
            let atom = declared.as_ref().and_then(Ty::atom).unwrap_or(spelled);
            self.ir.values[value as usize].declared_types = Some(TypeSet::closed([atom.clone()]));
            self.ir.values[value as usize].types = Knowledge::Approx(TypeSet::closed([atom]));
        }
        let ty = declared.unwrap_or(Ty::Unknown);
        self.tys.insert(value, ty.clone());
        let name = pattern.map_or(String::new(), |p| self.text(p).to_owned());
        let label = self.symbolic("rs.param", vec![], None, Some(name), None);
        self.ir.values[value as usize].expr = Knowledge::Exact(label);
        if let Some(pattern) = pattern {
            self.bind_pattern(pattern, value, ty, mutable);
        }
    }

    fn parse_type(&self, node: Node<'_>) -> Ty {
        self.units.table.parse_type(
            node,
            &self.unit.scope,
            &self.unit.module,
            self.unit.self_ty.as_ref(),
            &self.unit.generics,
        )
    }

    fn diagnostics(&mut self, node: Node<'tree>, root: bool) {
        if !root && unit_boundary(node.kind()) {
            return;
        }
        if node.is_error() || node.is_missing() {
            let reason = if node.is_missing() {
                format!("Tree-sitter MISSING {}", node.kind())
            } else {
                "Tree-sitter ERROR in Rust source".to_owned()
            };
            let spec = Spec::new("rs.syntax.unknown", vec![])
                .effects(EffectMask::OPAQUE)
                .opaque(OriginKind::PartialParse, reason);
            let value = self.emit(span(node), spec).value();
            self.recovery.insert(node.id(), value);
        }
        if node.has_error() {
            let mut cursor = node.walk();
            let nodes: Vec<_> = node.children(&mut cursor).collect();
            for child in nodes {
                self.diagnostics(child, false);
            }
        }
    }

    fn state_mut(&mut self) -> &mut State {
        self.state.as_mut().expect("instruction in reachable block")
    }

    fn fresh_key(&mut self, label: &str) -> String {
        self.next_key += 1;
        format!("\0{label}#{}", self.next_key)
    }

    fn symbolic(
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

    fn value_expr(&mut self, value: ValueId) -> ExprId {
        match self.ir.values[value as usize].expr {
            Knowledge::Exact(id) => id,
            _ => self.symbolic("value", vec![], Some(value), None, None),
        }
    }

    fn constraint(&mut self, predicate: ExprId) -> ConstraintId {
        let id = self.ir.constraints.len() as ConstraintId;
        self.ir.constraints.push(Constraint { id, predicate });
        id
    }

    fn origin(
        &mut self,
        kind: OriginKind,
        reason: String,
        span: Span,
        inst: Option<InstId>,
        operands: Vec<ValueId>,
        effects: EffectMask,
    ) -> UnknownOrigin {
        let ordinal = self.ir.unknowns.len() as u32;
        let id = symbol_id(
            "rust/opaque",
            &[
                self.path.as_bytes(),
                self.digest.as_bytes(),
                &self.unit.id.to_le_bytes(),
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
            results: vec![],
            dependencies: vec![],
            effects,
            causes: vec![],
        };
        self.ir.unknowns.push(origin.clone());
        origin
    }

    fn value(&mut self, origin: &UnknownOrigin, exact_type: Option<&str>) -> ValueId {
        let id = self.ir.values.len() as ValueId;
        let types = if let Some(atom) = exact_type {
            Knowledge::Exact(TypeSet::closed([atom]))
        } else if matches!(
            origin.kind,
            OriginKind::DynamicCall
                | OriginKind::Eval
                | OriginKind::PartialParse
                | OriginKind::DynamicAttribute
                | OriginKind::ExternalModule
        ) {
            Knowledge::Unknown(origin.clone())
        } else {
            Knowledge::Approx(TypeSet::any())
        };
        let expr = if matches!(types, Knowledge::Unknown(_)) {
            Knowledge::Unknown(origin.clone())
        } else {
            Knowledge::Exact(self.symbolic("value", vec![], Some(id), None, None))
        };
        self.ir.values.push(Value {
            id,
            declared_types: None,
            types,
            range: Knowledge::Unknown(origin.clone()),
            expr,
        });
        id
    }

    fn set_exact(&mut self, value: ValueId, atom: &str) {
        if value == self.unit_value && !self.ir.values.is_empty() && atom != "()" {
            return;
        }
        self.ir.values[value as usize].types = Knowledge::Exact(TypeSet::closed([atom]));
    }

    /// Record a static type; the IR fact is exact only for closed, known atoms.
    fn set_ty(&mut self, value: ValueId, ty: Ty, exact: bool) {
        if value == self.unit_value {
            return;
        }
        if let Some(atom) = ty.atom() {
            let facts = &mut self.ir.values[value as usize];
            if facts.types.origin().is_none() || exact {
                facts.types = if exact {
                    Knowledge::Exact(TypeSet::closed([atom]))
                } else {
                    Knowledge::Approx(TypeSet::closed([atom]))
                };
            }
        }
        if ty != Ty::Unknown {
            self.tys.insert(value, ty);
        }
    }

    fn ty(&self, value: ValueId) -> Ty {
        self.tys.get(&value).cloned().unwrap_or(Ty::Unknown)
    }

    fn emit(&mut self, span: Span, mut spec: Spec<'_>) -> Emitted {
        if self.state.is_none() {
            // Unreachable code after divergence: nothing is emitted.
            return Emitted {
                inst: InstId::MAX,
                values: vec![self.unit_value; spec.results.max(1)],
                origin: None,
            };
        }
        let id = self.next_inst;
        self.next_inst += 1;
        if !spec.refresh.is_empty() {
            spec.effects = spec.effects.then(&EffectMask::possible(EffectMask::WRITE));
        }
        let block = self.state_mut().block;
        let bits = spec.effects.may;
        let memory = (spec.thread_memory && bits & (EffectMask::READ | EffectMask::WRITE) != 0)
            .then(|| self.state_mut().env[MEM]);
        spec.args.extend(memory);
        let writes_memory = memory.is_some() && bits & EffectMask::WRITE != 0;
        let refreshed: Vec<(String, ValueId)> = spec
            .refresh
            .iter()
            .filter_map(|key| self.state_mut().env.get(key).map(|&v| (key.clone(), v)))
            .collect();
        let output_count = spec.results + refreshed.len() + usize::from(writes_memory);
        let base = self.ir.values.len() as ValueId;
        let results: Vec<ValueId> = (0..output_count as ValueId).map(|o| base + o).collect();
        let mut origin = None;
        if let Some((kind, reason)) = spec.opaque.take() {
            let mut item = self.origin(
                kind,
                reason,
                span.clone(),
                Some(id),
                spec.args.clone(),
                spec.effects.clone(),
            );
            item.results.clone_from(&results);
            item.dependencies.clone_from(&spec.deps);
            *self.ir.unknowns.last_mut().expect("fresh origin") = item.clone();
            origin = Some(item);
        }
        let widening = if origin.is_none() && !results.is_empty() {
            let mut item = self.origin(
                OriginKind::Widening,
                "value range has no established bound".to_owned(),
                span.clone(),
                Some(id),
                spec.args.clone(),
                spec.effects.clone(),
            );
            item.results.clone_from(&results);
            *self.ir.unknowns.last_mut().expect("fresh origin") = item.clone();
            Some(item)
        } else {
            None
        };
        for expected in &results {
            let source = origin
                .as_ref()
                .or(widening.as_ref())
                .expect("result origin");
            let value = self.value(&source.clone(), None);
            debug_assert_eq!(value, *expected);
        }
        let allocation = spec.allocation.then(|| {
            let fact = self.origin(
                OriginKind::Widening,
                "allocation size and escape are unbounded".to_owned(),
                span.clone(),
                Some(id),
                spec.args.clone(),
                spec.effects.clone(),
            );
            Allocation {
                object: results[0],
                size_bytes: Knowledge::Unknown(fact.clone()),
                escapes: Knowledge::Unknown(fact),
            }
        });
        let mut mutations = vec![];
        if let Some((target, before)) = spec.local {
            mutations.push(Mutation {
                target,
                before,
                after: results[0],
                guard: None,
            });
        }
        for (index, (key, before)) in refreshed.iter().enumerate() {
            let after = results[spec.results + index];
            mutations.push(Mutation {
                target: *before,
                before: *before,
                after,
                guard: None,
            });
            if let Some(ty) = self.tys.get(before).cloned() {
                self.tys.insert(after, ty);
            }
            let state = self.state_mut();
            state.env.insert(key.clone(), after);
            state.moved.remove(key);
        }
        if let Some(before) = memory.filter(|_| writes_memory) {
            let after = results[output_count - 1];
            mutations.push(Mutation {
                target: spec.target.unwrap_or(before),
                before,
                after,
                guard: None,
            });
            self.state_mut().env.insert(MEM.to_owned(), after);
        }
        let raises = if bits & EffectMask::RAISE == 0 {
            Knowledge::Exact(TypeSet::closed(Vec::<String>::new()))
        } else if let Some(item) = &origin {
            Knowledge::Unknown(item.clone())
        } else {
            Knowledge::Approx(TypeSet::closed(["panic"]))
        };
        self.ir.blocks[block as usize].insts.push(Instruction {
            id,
            opcode: spec.opcode.to_owned(),
            args: spec.args,
            results: results.clone(),
            phi_inputs: vec![],
            effects: spec.effects,
            mutations,
            raises,
            allocation,
            span,
        });
        if bits & EffectMask::RAISE != 0 && spec.split {
            self.split_exception();
        }
        Emitted {
            inst: id,
            values: results,
            origin,
        }
    }

    fn effect(&mut self, span: Span, opcode: &str, args: Vec<ValueId>, effects: EffectMask) {
        self.emit(span, Spec::new(opcode, args).effects(effects).results(0));
    }

    /// A pure operation with one result.
    fn pure(&mut self, span: Span, opcode: &str, args: Vec<ValueId>) -> ValueId {
        self.emit(span, Spec::new(opcode, args)).value()
    }

    fn dynamic_value(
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

    fn unsafe_barrier(&mut self, at: Span, reason: &str) {
        let spec = Spec::new("rs.unsafe.barrier", vec![])
            .effects(EffectMask::possible(
                EffectMask::READ | EffectMask::WRITE | EffectMask::NONDETERMINISTIC,
            ))
            .opaque(OriginKind::DynamicCall, reason)
            .results(0);
        self.emit(at, spec);
    }

    fn dependency(&mut self, key: &str) -> DepId {
        if let Some(id) = self.external.get(key) {
            return *id;
        }
        let id = self.ir.external_deps.len() as DepId;
        self.ir.external_deps.push(ExternalDep {
            id,
            key: key.to_owned(),
            digest: None,
        });
        self.external.insert(key.to_owned(), id);
        id
    }

    fn alias(&mut self, left: ValueId, right: ValueId, kind: AliasKind) {
        let pair = (left.min(right), left.max(right));
        if left == right || !self.aliases.insert(pair) {
            return;
        }
        self.ir.aliases.push(Alias {
            left: pair.0,
            right: pair.1,
            fact: Knowledge::Exact(kind),
        });
    }

    fn split_exception(&mut self) {
        let state = self.state.take().expect("reachable operation");
        self.arc(&state, FlowKind::Exception, None);
        let normal = self.arc(&state, FlowKind::Normal, None);
        self.state = self.merge(vec![normal], &self.ir.span.clone());
    }

    fn arc(&mut self, state: &State, kind: FlowKind, guard: Option<ConstraintId>) -> Incoming {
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
            moved: state.moved.clone(),
        }
    }

    fn leave(&mut self, kind: FlowKind) -> Option<Incoming> {
        let state = self.state.take()?;
        Some(self.arc(&state, kind, None))
    }

    fn block(&mut self) -> BlockId {
        let id = self.ir.blocks.len() as BlockId;
        self.ir.blocks.push(Block { id, insts: vec![] });
        id
    }

    fn connect(&mut self, edges: &[Incoming], target: BlockId) {
        for incoming in edges {
            self.ir.cfg[incoming.edge as usize].to = Some(target);
        }
    }

    /// Join control flow. Only names live on every incoming edge survive:
    /// Rust scoping guarantees that the others are dead after the join.
    fn merge(&mut self, edges: Vec<Incoming>, span: &Span) -> Option<State> {
        if edges.is_empty() {
            return None;
        }
        let block = self.block();
        self.connect(&edges, block);
        let mut env = Env::new();
        let keys: Vec<String> = edges[0]
            .env
            .keys()
            .filter(|key| edges.iter().all(|edge| edge.env.contains_key(*key)))
            .cloned()
            .collect();
        for name in keys {
            let inputs: Vec<_> = edges
                .iter()
                .map(|edge| PhiInput {
                    cfg_edge: edge.edge,
                    value: edge.env[&name],
                })
                .collect();
            let first = inputs[0].value;
            let value = if inputs.iter().all(|input| input.value == first) {
                first
            } else {
                self.phi(block, span, inputs).1
            };
            env.insert(name, value);
        }
        let mut moved = Moves::new();
        for edge in &edges {
            for key in edge.moved.keys() {
                let must = edges
                    .iter()
                    .all(|other| other.moved.get(key).copied().unwrap_or(false));
                moved.insert(key.clone(), must);
            }
        }
        Some(State { block, env, moved })
    }

    fn phi(&mut self, block: BlockId, span: &Span, inputs: Vec<PhiInput>) -> (usize, ValueId) {
        let inst_id = self.next_inst;
        self.next_inst += 1;
        let origin = self.origin(
            OriginKind::Join,
            "SSA join across CFG edges".to_owned(),
            span.clone(),
            Some(inst_id),
            inputs.iter().map(|input| input.value).collect(),
            EffectMask::NONE,
        );
        let value = self.value(&origin, None);
        if inputs.len() > 1 {
            self.join_phi_facts(value, &inputs, origin);
        }
        let first = self.tys.get(&inputs[0].value).cloned();
        if let Some(ty) = first.filter(|ty| {
            inputs
                .iter()
                .all(|input| self.tys.get(&input.value) == Some(ty))
        }) {
            self.tys.insert(value, ty);
        }
        let insts = &mut self.ir.blocks[block as usize].insts;
        let index = insts.len();
        insts.push(Instruction {
            id: inst_id,
            opcode: "phi".into(),
            args: vec![],
            results: vec![value],
            phi_inputs: inputs,
            effects: EffectMask::NONE,
            mutations: vec![],
            raises: Knowledge::Exact(TypeSet::closed(Vec::<String>::new())),
            allocation: None,
            span: span.clone(),
        });
        (index, value)
    }

    fn join_phi_facts(&mut self, value: ValueId, inputs: &[PhiInput], mut site: UnknownOrigin) {
        let mut types = inputs
            .iter()
            .map(|input| self.ir.values[input.value as usize].types.clone());
        let mut ranges = inputs
            .iter()
            .map(|input| self.ir.values[input.value as usize].range.clone());
        let Some(first_type) = types.next() else {
            return;
        };
        let first_range = ranges.next().expect("phi range");
        let type_result = types.fold(first_type, |left, right| left.join(&right, site.clone()));
        let range_result = ranges.fold(first_range, |left, right| left.join(&right, site.clone()));
        let is_join =
            |origin: Option<&UnknownOrigin>| origin.is_some_and(|origin| origin.id == site.id);
        let (joined_type, joined_range) = (
            is_join(type_result.origin()),
            is_join(range_result.origin()),
        );
        if joined_type || joined_range {
            site.causes = inputs
                .iter()
                .flat_map(|input| {
                    let facts = &self.ir.values[input.value as usize];
                    [facts.types.origin(), facts.range.origin()]
                        .into_iter()
                        .flatten()
                        .map(|origin| origin.id.clone())
                })
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            site.results = vec![value];
            let index = self
                .ir
                .unknowns
                .iter()
                .rposition(|origin| origin.id == site.id)
                .expect("registered phi origin");
            self.ir.unknowns[index] = site.clone();
        }
        let facts = &mut self.ir.values[value as usize];
        facts.types = if joined_type {
            Knowledge::Unknown(site.clone())
        } else {
            type_result
        };
        facts.range = if joined_range {
            Knowledge::Unknown(site.clone())
        } else {
            range_result
        };
        if matches!(facts.expr, Knowledge::Unknown(_)) {
            facts.expr = Knowledge::Unknown(site);
        }
    }

    /// Route every panic and exceptional edge into one unwind block that
    /// resumes unwinding out of the function.
    fn unwind(&mut self) {
        let dangling: Vec<usize> = self
            .ir
            .cfg
            .iter()
            .enumerate()
            .filter(|(_, edge)| {
                edge.to.is_none() && matches!(edge.kind, FlowKind::Exception | FlowKind::Raise)
            })
            .map(|(index, _)| index)
            .collect();
        if dangling.is_empty() {
            return;
        }
        let block = self.block();
        for index in dangling {
            self.ir.cfg[index].to = Some(block);
        }
        let id = self.next_inst;
        self.next_inst += 1;
        self.ir.blocks[block as usize].insts.push(Instruction {
            id,
            opcode: "rs.unwind".into(),
            args: vec![],
            results: vec![],
            phi_inputs: vec![],
            effects: EffectMask::certain(EffectMask::RAISE | EffectMask::DIVERGE),
            mutations: vec![],
            raises: Knowledge::Approx(TypeSet::closed(["panic"])),
            allocation: None,
            span: span_for_end(&self.ir.span),
        });
        let edge = self.ir.cfg.len() as Id;
        self.ir.cfg.push(CfgEdge {
            id: edge,
            from: block,
            to: None,
            kind: FlowKind::Raise,
            guard: None,
        });
    }

    fn finish(mut self) -> FunctionIr {
        self.unwind();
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
                    if target != inst {
                        pdg.insert((inst, target, Dependence::Effect));
                    }
                } else {
                    work.push(next);
                }
            }
        }
    }
}
