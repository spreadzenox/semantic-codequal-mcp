mod expr;
mod flow;

use crate::scope::*;
use sci_ir::*;
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

const MEM: &str = "\0memory";
const EXIT: &str = "\0exit";

type Env = BTreeMap<String, ValueId>;

#[derive(Clone)]
struct State {
    block: BlockId,
    env: Env,
}

struct Incoming {
    edge: Id,
    env: Env,
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Transfer {
    Return,
    Break(usize),
    Continue(usize),
}

struct LoopFrame {
    labels: Vec<String>,
    iteration: bool,
    breakable: bool,
    breaks: Vec<Incoming>,
    continues: Vec<Incoming>,
    cleanup_depth: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Binding {
    Function { id: FnId, guarded: bool },
    Class(String),
    Import(String, String),
}

struct Spec<'a> {
    opcode: &'a str,
    args: Vec<ValueId>,
    effects: EffectMask,
    results: usize,
    opaque: Option<(OriginKind, String)>,
    allocation: Option<&'a str>,
    target: Option<ValueId>,
    deps: Vec<DepId>,
}

impl<'a> Spec<'a> {
    fn new(opcode: &'a str, args: Vec<ValueId>) -> Self {
        Self {
            opcode,
            args,
            effects: EffectMask::NONE,
            results: 1,
            opaque: None,
            allocation: None,
            target: None,
            deps: vec![],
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

    fn allocation(mut self, kind: &'a str) -> Self {
        self.effects = self.effects.then(&EffectMask::certain(EffectMask::ALLOC));
        self.allocation = Some(kind);
        self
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
    unbound: ValueId,
    bindings: BTreeMap<ValueId, Binding>,
    maybe_unbound: BTreeSet<ValueId>,
    receivers: BTreeMap<ValueId, ValueId>,
    recovery: BTreeMap<usize, ValueId>,
    external: BTreeMap<String, DepId>,
    catches: Vec<Vec<Incoming>>,
    cleanups: Vec<BTreeMap<Transfer, Vec<Incoming>>>,
    loops: Vec<LoopFrame>,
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

pub(crate) fn module(input: Input<'_>, root: Node<'_>) -> ModuleIr {
    let digest = blake3::hash(input.source.as_bytes()).to_hex().to_string();
    let functions = if crate::exclude::declaration(&input.path.to_ascii_lowercase()) {
        vec![]
    } else {
        let units = Units::new(root, input.source);
        units
            .items
            .iter()
            .map(|u| lower(u, &units, input.path, &digest, input.source))
            .collect()
    };
    ModuleIr {
        schema_version: SCHEMA_VERSION_V2,
        language: input.dialect.language(),
        files: vec![SourceFile {
            id: 0,
            path: input.path.into(),
            digest,
        }],
        functions,
    }
}

fn lower<'a, 'tree>(
    unit: &'a Unit<'tree>,
    units: &'a Units<'tree>,
    path: &'a str,
    digest: &'a str,
    source: &'a str,
) -> FunctionIr {
    let fn_span = if unit.id == 0 {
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
            external_deps: vec![],
        },
        state: Some(State {
            block: 0,
            env: Env::new(),
        }),
        next_inst: 0,
        unbound: 0,
        bindings: BTreeMap::new(),
        maybe_unbound: BTreeSet::new(),
        receivers: BTreeMap::new(),
        recovery: BTreeMap::new(),
        external: BTreeMap::new(),
        catches: vec![],
        cleanups: vec![],
        loops: vec![],
    };
    builder.initialize();
    builder.diagnostics(unit.node, true);
    if unit.id == 0 {
        builder.statement(unit.node);
    } else if let Some(code) = field(unit.node, "body") {
        if code.kind() == "statement_block" {
            builder.statement(code)
        } else {
            let value = builder.expression(code);
            builder.return_value(span(code), Some(value));
        }
    }
    if builder.state.is_some() {
        let end = span_for_end(&builder.ir.span);
        builder.return_value(end, None);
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
    fn initialize(&mut self) {
        let n = self.unit.node;
        let start = Span {
            end: self.ir.span.start,
            ..self.ir.span.clone()
        };
        let mem = self
            .emit(start.clone(), Spec::new("mem.state", vec![]))
            .value();
        self.state_mut().env.insert(MEM.into(), mem);
        self.unbound = self.emit(start, Spec::new("js.unbound", vec![])).value();
        self.maybe_unbound.insert(self.unbound);
        self.enter(n);
        if self.unit.id != 0 {
            let op = if n.kind() == "arrow_function" {
                "js.this.lexical"
            } else {
                "js.this"
            };
            let this = self.emit(span(n), Spec::new(op, vec![])).value();
            if let Some(receiver) = &self.unit.receiver {
                self.ir.values[this as usize].types = crate::types::hint(receiver);
            }
            self.state_mut().env.insert("this".into(), this);
        }
        for p in params(n) {
            let pat = pattern(p);
            if pat.kind() == "this" {
                continue;
            }
            let origin = self.origin(
                OriginKind::Widening,
                "caller parameter".into(),
                span(p),
                None,
                vec![],
                EffectMask::NONE,
            );
            let value = self.value(&origin, (pat.kind() == "rest_pattern").then_some("Array"));
            self.ir.params.push(value);
            let label = self.symbolic(
                "js.param",
                vec![],
                None,
                Some(text(pat, self.source).into()),
                None,
            );
            self.ir.values[value as usize].expr = Knowledge::Exact(label);
            self.annotate(value, p);
            let default = field(p, "value").or_else(|| field(p, "right"));
            let value = self.default_value(value, default);
            self.store(pat, value);
        }
    }

    fn enter(&mut self, n: Node<'tree>) {
        let Some(decls) = self.units.scopes.get(&n.id()) else {
            return;
        };
        for (name, decl) in decls {
            let v = match decl {
                Decl::Lexical | Decl::Param => self.unbound,
                Decl::Var => self.undefined(span(n)),
                Decl::Function(f) => self.function(*f),
                Decl::Class(name) => self.class_reference(n, name),
                Decl::Import(module, member) => self.import(n, module, member),
            };
            self.state_mut().env.insert(key(n, name), v);
        }
    }

    fn diagnostics(&mut self, node: Node<'_>, root: bool) {
        if !root && syntax_scope(node.kind()) {
            return;
        }
        if node.is_error() || node.is_missing() {
            let reason = if node.is_missing() {
                format!("Tree-sitter MISSING {}", node.kind())
            } else {
                "Tree-sitter ERROR in JS/TS source".to_owned()
            };
            // These are static recovery facts. They also cover missing anonymous tokens.
            let spec = Spec::new("js.syntax.unknown", vec![])
                .effects(EffectMask::OPAQUE)
                .opaque(OriginKind::PartialParse, reason);
            let value = self.emit(span(node), spec).value();
            self.recovery.insert(node.id(), value);
        }
        if node.has_error() {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                self.diagnostics(child, false);
            }
        }
    }

    fn state_mut(&mut self) -> &mut State {
        self.state.as_mut().expect("instruction in reachable block")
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

    fn guard(&mut self, op: &str, value: ValueId) -> ConstraintId {
        let value = self.symbolic("value", vec![], Some(value), None, None);
        let truth = self.symbolic("bool", vec![], None, Some("true".into()), None);
        let predicate = self.symbolic(op, vec![value, truth], None, None, None);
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
            "js/opaque",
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

    fn emit(&mut self, span: Span, mut spec: Spec<'_>) -> Emitted {
        let id = self.next_inst;
        self.next_inst += 1;
        let block = self.state_mut().block;
        let effect_bits = spec.effects.may;
        let reads_memory = effect_bits & (EffectMask::READ | EffectMask::WRITE) != 0;
        let writes_memory = effect_bits & EffectMask::WRITE != 0;
        let memory = reads_memory.then(|| self.state_mut().env[MEM]);
        spec.args.extend(memory);
        let output_count = spec.results + usize::from(writes_memory);
        let results = (0..output_count)
            .map(|offset| self.ir.values.len() as ValueId + offset as ValueId)
            .collect::<Vec<_>>();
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
            if let Some(last) = self.ir.unknowns.last_mut() {
                *last = item.clone();
            }
            // The IR transport stores reasons in a symbolic literal associated with the origin.
            let symbol = self.symbolic("symbol", vec![], None, None, Some(item.id.clone()));
            let reason = self.symbolic("literal", vec![], None, Some(item.reason.clone()), None);
            self.symbolic("js.origin_reason", vec![symbol, reason], None, None, None);
            origin = Some(item);
        }
        for (index, expected) in results.iter().enumerate() {
            let kind = if index == 0 { spec.allocation } else { None };
            let value_origin = origin.clone().unwrap_or_else(|| {
                self.origin(
                    OriginKind::Widening,
                    "value range has no established bound".to_owned(),
                    span.clone(),
                    Some(id),
                    spec.args.clone(),
                    spec.effects.clone(),
                )
            });
            let value = self.value(&value_origin, kind);
            debug_assert_eq!(value, *expected);
        }
        let allocation = spec.allocation.map(|_| {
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
        let raises = if effect_bits & EffectMask::RAISE == 0 {
            Knowledge::Exact(TypeSet::closed(Vec::<String>::new()))
        } else if let Some(item) = &origin {
            Knowledge::Unknown(item.clone())
        } else {
            Knowledge::Approx(TypeSet::any())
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
        if effect_bits & EffectMask::RAISE != 0
            && spec.opcode != "js.raise"
            && !matches!(spec.opcode, "js.await" | "js.yield" | "js.yield_from")
        {
            self.split_exception();
        }
        Emitted {
            inst: id,
            values: results,
            origin,
        }
    }

    fn effect(&mut self, span: Span, opcode: &str, args: Vec<ValueId>, effects: EffectMask) {
        let mut spec = Spec::new(opcode, args).effects(effects);
        spec.results = 0;
        self.emit(span, spec);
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

    fn split_exception(&mut self) {
        // Most operations have an uncaught exceptional exit. No environment
        // snapshot is needed when no handler can observe the exit.
        if self.catches.is_empty() {
            let from = self.state_mut().block;
            let to = self.block();
            for (kind, to) in [(FlowKind::Exception, None), (FlowKind::Normal, Some(to))] {
                self.ir.cfg.push(CfgEdge {
                    id: self.ir.cfg.len() as Id,
                    from,
                    to,
                    kind,
                    guard: None,
                });
            }
            self.state_mut().block = to;
            return;
        }
        let state = self.state.take().expect("reachable operation");
        let exceptional = self.arc(&state, FlowKind::Exception, None);
        self.capture_exception(exceptional);
        let normal = self.arc(&state, FlowKind::Normal, None);
        self.state = self.merge(vec![normal], &self.ir.span.clone());
    }

    fn capture_exception(&mut self, edge: Incoming) {
        if let Some(scope) = self.catches.last_mut() {
            scope.push(edge);
        }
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

    fn merge(&mut self, edges: Vec<Incoming>, span: &Span) -> Option<State> {
        if edges.is_empty() {
            return None;
        }
        let block = self.block();
        self.connect(&edges, block);
        let mut env = Env::new();
        let keys: BTreeSet<_> = edges.iter().flat_map(|edge| edge.env.keys()).collect();
        for name in keys {
            let inputs: Vec<_> = edges
                .iter()
                .map(|edge| PhiInput {
                    cfg_edge: edge.edge,
                    value: edge.env.get(name).copied().unwrap_or(self.unbound),
                })
                .collect();
            let first = inputs[0].value;
            let value = if inputs.iter().all(|input| input.value == first) {
                first
            } else {
                self.phi(block, span, inputs).1
            };
            env.insert(name.clone(), value);
        }
        Some(State { block, env })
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
        if inputs
            .iter()
            .any(|input| self.maybe_unbound.contains(&input.value))
        {
            self.maybe_unbound.insert(value);
        }
        if inputs.len() > 1 {
            self.join_phi_facts(value, &inputs, origin);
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
            // Use the union of original parents, independent of the order of folding.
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
            *self.ir.unknowns.last_mut().expect("fresh phi origin") = site.clone();
        }
        let facts = &mut self.ir.values[value as usize];
        facts.types = if joined_type {
            Knowledge::Unknown(site.clone())
        } else {
            type_result
        };
        facts.range = if joined_range {
            Knowledge::Unknown(site)
        } else {
            range_result
        };
        let first = self.bindings.get(&inputs[0].value).cloned();
        if let Some(binding) = first.filter(|binding| {
            inputs
                .iter()
                .all(|input| self.bindings.get(&input.value) == Some(binding))
        }) {
            self.bindings.insert(value, binding);
        }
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
        // Every observable operation consumes the state of preceding conflicting effects.
        // Control edges also connect the branch/suspension/exception site to its successors.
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
