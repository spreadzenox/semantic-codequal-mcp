//! É13 loop lifting for the independent, versioned `loop-v3` profile.
//!
//! A natural loop (header dominating its back edges, one pre-header, one
//! native iterator acquired before the loop and consumed only by the header)
//! is lifted to a typed sequence expression when its body is one of five
//! semantic idioms and every operation it performs is authorized by an
//! explicit law. The equivalent comprehensions and builtin forms
//! (`list(map(f, xs))`, `list(filter(p, xs))`, `sum(gen, z)`, `any(gen)`,
//! `all(gen)`) lift to the same terms:
//!
//! | idiom | term |
//! |---|---|
//! | fresh `[]` + one `append(f(x))` | `Map(f, X)` |
//! | guarded `append` | `Filter(p, X)` or `Map(f, Filter(p, X))` |
//! | `a = z; a += f(x)` | `FoldAdd(z, Map(f, X))` (left fold from `z`) |
//! | `if p(x): return True` / `return False` | `Any(Map(p, X))` |
//! | `if not p(x): return False` / `return True` | `All(Map(p, X))` |
//!
//! The `TermId` of `Map` and `Filter` is a term under one binder (De Bruijn
//! index 0 is the element); the `TermId` of `FoldAdd` is its closed start
//! value `z`. Everything else is refused, including mutation of the iterable,
//! aliases of the accumulator, unknown callbacks, unexpected exits, `yield`,
//! `await`, `finally`, handled exceptions, shadowed builtins, comparisons
//! (the IR does not record their operator) and loop variables read after the
//! loop.

use crate::laws::loop_v3 as law;
use crate::world::{self, data_args, data_results, Cfg, Memory, WorldState};
use crate::{LawSet, ProofBlocker};
use sci_ir::{
    Block, BlockId, CfgEdge, FlowKind, FnId, FunctionIr, InstId, Instruction, Knowledge, Language,
    ModuleIr, OriginKind, TypeSet, ValueId,
};
use std::collections::{BTreeMap, BTreeSet};

pub const LOOP_V3_PROFILE: &str = "loop-v3";
pub type TermId = u32;
pub type ConstraintId = u32;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TermNode {
    Input {
        value: ValueId,
        ty: TypeSet,
    },
    /// De Bruijn index zero refers to the innermost binder.
    Bound {
        index: u32,
        ty: TypeSet,
    },
    Literal {
        value: String,
        ty: TypeSet,
    },
    PureOp {
        language: Language,
        opcode: String,
        semantics: String,
        args: Vec<TermId>,
        ty: TypeSet,
    },
}

/// Term IDs are zero-based indices local to this arena.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TermArena {
    pub nodes: Vec<TermNode>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Seq {
    Input(ValueId),
    Map(TermId, Box<Seq>),
    Filter(TermId, Box<Seq>),
    FoldAdd(TermId, Box<Seq>),
    Any(Box<Seq>),
    All(Box<Seq>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Lift {
    pub term: Seq,
    pub blocks: Vec<BlockId>,
    pub guards: Vec<ConstraintId>,
    pub evidence: Vec<InstId>,
    pub live_out: ValueId,
    pub arena: TermArena,
}

type R<T> = Result<T, ProofBlocker>;

fn unsupported<T>() -> R<T> {
    Err(ProofBlocker::UnsupportedOperation)
}

fn require(condition: bool, blocker: ProofBlocker) -> R<()> {
    if condition {
        Ok(())
    } else {
        Err(blocker)
    }
}

const INT: &str = "builtins.int";
const BOOL: &str = "builtins.bool";

fn int_like(ty: &TypeSet) -> bool {
    !ty.open && !ty.atoms.is_empty() && ty.atoms.iter().all(|a| a == INT || a == BOOL)
}

/// Indexed, read-only view of one function.
struct Ir<'f> {
    f: &'f FunctionIr,
    cfg: Cfg,
    def: BTreeMap<ValueId, (&'f Instruction, BlockId)>,
    insts: BTreeMap<InstId, (&'f Instruction, BlockId)>,
    uses: BTreeMap<ValueId, Vec<InstId>>,
    out: BTreeMap<BlockId, Vec<&'f CfgEdge>>,
    blocks: BTreeMap<BlockId, &'f Block>,
}

impl<'f> Ir<'f> {
    fn new(f: &'f FunctionIr) -> Self {
        let mut def = BTreeMap::new();
        let mut insts = BTreeMap::new();
        let mut uses = BTreeMap::<ValueId, Vec<InstId>>::new();
        let mut blocks = BTreeMap::new();
        for block in &f.blocks {
            blocks.insert(block.id, block);
            for inst in &block.insts {
                insts.insert(inst.id, (inst, block.id));
                for &result in &inst.results {
                    def.insert(result, (inst, block.id));
                }
                let phis = inst.phi_inputs.iter().map(|input| input.value);
                for value in inst.args.iter().copied().chain(phis) {
                    let list = uses.entry(value).or_default();
                    if !list.contains(&inst.id) {
                        list.push(inst.id);
                    }
                }
            }
        }
        let mut out = BTreeMap::<BlockId, Vec<&CfgEdge>>::new();
        for edge in &f.cfg {
            out.entry(edge.from).or_default().push(edge);
        }
        Self {
            f,
            cfg: Cfg::new(f),
            def,
            insts,
            uses,
            out,
            blocks,
        }
    }

    fn admissible(&self) -> R<()> {
        for origin in &self.f.unknowns {
            match origin.kind {
                OriginKind::PartialParse => return Err(ProofBlocker::PartialParse),
                OriginKind::Eval => return Err(ProofBlocker::Reflection),
                _ => {}
            }
        }
        Ok(())
    }

    fn inst(&self, id: InstId) -> Option<&'f Instruction> {
        self.insts.get(&id).map(|entry| entry.0)
    }

    fn block_of(&self, id: InstId) -> Option<BlockId> {
        self.insts.get(&id).map(|entry| entry.1)
    }

    fn def_inst(&self, value: ValueId) -> Option<&'f Instruction> {
        self.def.get(&value).map(|entry| entry.0)
    }

    fn def_block(&self, value: ValueId) -> Option<BlockId> {
        self.def.get(&value).map(|entry| entry.1)
    }

    fn opcode(&self, value: ValueId) -> Option<&'f str> {
        self.def_inst(value).map(|inst| inst.opcode.as_str())
    }

    fn uses(&self, value: ValueId) -> &[InstId] {
        self.uses.get(&value).map_or(&[], Vec::as_slice)
    }

    fn edges(&self, block: BlockId) -> &[&'f CfgEdge] {
        self.out.get(&block).map_or(&[], Vec::as_slice)
    }

    fn literal(&self, value: ValueId) -> Option<&'f str> {
        let expr = self.f.values.get(value as usize)?.expr.value()?;
        self.f.expressions.get(*expr as usize)?.literal.as_deref()
    }

    fn exact_type(&self, value: ValueId) -> TypeSet {
        match self.f.values.get(value as usize).map(|facts| &facts.types) {
            Some(Knowledge::Exact(types)) if !types.open => types.clone(),
            _ => TypeSet::any(),
        }
    }

    /// The literal value of a `py.literal` or `py.none` definition.
    fn literal_node(&self, value: ValueId) -> Option<TermNode> {
        let inst = self.def_inst(value)?;
        match inst.opcode.as_str() {
            "py.none" => Some(TermNode::Literal {
                value: "None".into(),
                ty: TypeSet::closed(["builtins.NoneType"]),
            }),
            "py.literal" => {
                let ty = self.exact_type(value);
                let mut text = self.literal(value)?.to_owned();
                if ty.atoms == [INT] {
                    if let Some(Knowledge::Exact(range)) =
                        self.f.values.get(value as usize).map(|v| &v.range)
                    {
                        if let (Some(lower), true) = (&range.lower, range.lower == range.upper) {
                            text.clone_from(lower);
                        }
                    }
                }
                Some(TermNode::Literal { value: text, ty })
            }
            _ => None,
        }
    }

    fn literal_bool(&self, value: ValueId) -> Option<bool> {
        match self.literal_node(value)? {
            TermNode::Literal { value, ty } if ty.atoms == [BOOL] => match value.as_str() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }

    /// Name `X` of a `py.call` whose only target is `builtins.X`, loaded by an
    /// unshadowed `py.load_builtin X`.
    fn builtin_callee(&self, inst: &Instruction) -> Option<&'f str> {
        if inst.opcode != "py.call" {
            return None;
        }
        let site = self.f.calls.iter().find(|site| site.inst == inst.id)?;
        let Knowledge::Exact(targets) = &site.targets else {
            return None;
        };
        let [target] = targets.as_slice() else {
            return None;
        };
        let name = target.symbol.strip_prefix("builtins.")?;
        let callee = *inst.args.first()?;
        let literal = self.literal(callee)?;
        (target.function.is_none()
            && target.external_dep.is_none()
            && self.opcode(callee) == Some("py.load_builtin")
            && literal == name)
            .then_some(literal)
    }

    /// Follow plain local copies.
    fn copies_to(&self, mut value: ValueId) -> ValueId {
        while let Some(inst) = self.def_inst(value) {
            if matches!(
                inst.opcode.as_str(),
                "py.bind_local" | "py.load_local_checked"
            ) && !inst.args.is_empty()
            {
                value = inst.args[0];
            } else {
                break;
            }
        }
        value
    }

    /// No exceptional or cleanup edge leaves the block into local handling.
    fn exceptions_propagate(&self, block: BlockId) -> bool {
        !self
            .edges(block)
            .iter()
            .any(|edge| world::handled_exception(edge))
    }
}

fn op_type(opcode: &str, args: &[TypeSet]) -> TypeSet {
    let ints = args.iter().all(int_like);
    match opcode {
        op if law::COMPARISONS.contains(&op) && ints => TypeSet::closed([BOOL]),
        "py.not_operator" | "py.truth" | "py.call/builtins.bool" => TypeSet::closed([BOOL]),
        "py.call/builtins.len" | "py.call/builtins.ord" | "py.call/builtins.int" => {
            TypeSet::closed([INT])
        }
        "py.call/builtins.str" | "py.call/builtins.chr" => TypeSet::closed(["builtins.str"]),
        "py.operator.&" | "py.operator.|" | "py.operator.^" if ints => TypeSet::closed([BOOL, INT]),
        "py.call/builtins.abs"
        | "py.operator.+"
        | "py.operator.-"
        | "py.operator.*"
        | "py.operator.%"
        | "py.operator.//"
        | "py.operator.~"
        | "py.operator.<<"
        | "py.operator.>>"
            if ints =>
        {
            TypeSet::closed([INT])
        }
        _ => TypeSet::any(),
    }
}

fn node_type(node: &TermNode) -> &TypeSet {
    match node {
        TermNode::Input { ty, .. }
        | TermNode::Bound { ty, .. }
        | TermNode::Literal { ty, .. }
        | TermNode::PureOp { ty, .. } => ty,
    }
}

fn push(arena: &mut TermArena, node: TermNode) -> TermId {
    if let Some(index) = arena.nodes.iter().position(|existing| *existing == node) {
        return index as TermId;
    }
    arena.nodes.push(node);
    (arena.nodes.len() - 1) as TermId
}

fn is_identity(arena: &TermArena, term: TermId) -> bool {
    matches!(
        arena.nodes.get(term as usize),
        Some(TermNode::Bound { index: 0, .. })
    )
}

/// Builds terms for values computed in a region, binding one element.
struct Terms<'a, 'f> {
    ir: &'a Ir<'f>,
    laws: &'a LawSet,
    arena: TermArena,
    used: BTreeSet<InstId>,
    region: Option<BTreeSet<BlockId>>,
    invariant: BTreeMap<ValueId, ValueId>,
    carried: BTreeSet<ValueId>,
    item: Option<ValueId>,
    allow_inputs: bool,
}

impl<'a, 'f> Terms<'a, 'f> {
    fn new(ir: &'a Ir<'f>, laws: &'a LawSet) -> Self {
        Self {
            ir,
            laws,
            arena: TermArena::default(),
            used: BTreeSet::new(),
            region: None,
            invariant: BTreeMap::new(),
            carried: BTreeSet::new(),
            item: None,
            allow_inputs: true,
        }
    }

    fn inside(&self, block: BlockId) -> bool {
        self.region
            .as_ref()
            .is_none_or(|region| region.contains(&block))
    }

    /// Strip local copies and loop-invariant header phis.
    fn resolve(&mut self, mut value: ValueId) -> R<ValueId> {
        loop {
            if Some(value) == self.item {
                return Ok(value);
            }
            if let Some(&entry) = self.invariant.get(&value) {
                value = entry;
                continue;
            }
            let Some(inst) = self.ir.def_inst(value) else {
                return Ok(value);
            };
            match inst.opcode.as_str() {
                "py.bind_local" | "py.load_local_checked" if !inst.args.is_empty() => {
                    self.used.insert(inst.id);
                    value = inst.args[0];
                }
                "py.unbound" => return Err(ProofBlocker::OpenBinding),
                _ => return Ok(value),
            }
        }
    }

    fn op(&mut self, opcode: &str, args: Vec<TermId>) -> R<TermId> {
        let key = law::op(opcode);
        require(
            self.laws.permits(&key, &BTreeSet::new()),
            ProofBlocker::OpenAssumptions,
        )?;
        let types: Vec<_> = args
            .iter()
            .map(|&arg| node_type(&self.arena.nodes[arg as usize]).clone())
            .collect();
        let ty = op_type(opcode, &types);
        Ok(push(
            &mut self.arena,
            TermNode::PureOp {
                language: Language::Python,
                opcode: opcode.to_owned(),
                semantics: key,
                args,
                ty,
            },
        ))
    }

    fn bound(&mut self) -> TermId {
        push(
            &mut self.arena,
            TermNode::Bound {
                index: 0,
                ty: if self.laws.permits(law::INTEGER_ELEMENTS, &BTreeSet::new()) {
                    TypeSet::closed([INT])
                } else {
                    TypeSet::any()
                },
            },
        )
    }

    fn term(&mut self, value: ValueId) -> R<TermId> {
        let value = self.resolve(value)?;
        if Some(value) == self.item {
            return Ok(self.bound());
        }
        require(
            !self.carried.contains(&value),
            ProofBlocker::UnsupportedOperation,
        )?;
        let ir = self.ir;
        let Some((inst, block)) = ir.def.get(&value).copied() else {
            require(self.allow_inputs, ProofBlocker::OpenBinding)?;
            let ty = ir.exact_type(value);
            return Ok(push(&mut self.arena, TermNode::Input { value, ty }));
        };
        if let Some(node) = ir.literal_node(value) {
            self.used.insert(inst.id);
            return Ok(push(&mut self.arena, node));
        }
        if !self.inside(block) {
            require(self.allow_inputs, ProofBlocker::OpenBinding)?;
            let ty = ir.exact_type(value);
            return Ok(push(&mut self.arena, TermNode::Input { value, ty }));
        }
        require(
            data_results(inst).first() == Some(&value),
            ProofBlocker::UnsupportedOperation,
        )?;
        let opcode = inst.opcode.as_str();
        if law::PURE_OPCODES.contains(&opcode) || law::COMPARISONS.contains(&opcode) {
            let operands = data_args(inst);
            require(
                (1..=2).contains(&operands.len()),
                ProofBlocker::UnsupportedOperation,
            )?;
            self.used.insert(inst.id);
            let args = operands
                .iter()
                .map(|&arg| self.term(arg))
                .collect::<R<Vec<_>>>()?;
            return self.op(opcode, args);
        }
        if opcode == "py.call" {
            let name = ir.builtin_callee(inst).ok_or(ProofBlocker::OpenBinding)?;
            require(
                law::PURE_BUILTINS.contains(&name),
                ProofBlocker::OpenBinding,
            )?;
            let [callee, argument] = data_args(inst) else {
                return unsupported();
            };
            require(
                ir.opcode(*argument) != Some("py.argument.keyword"),
                ProofBlocker::UnsupportedOperation,
            )?;
            self.used.insert(inst.id);
            if let Some(load) = ir.def_inst(*callee) {
                self.used.insert(load.id);
            }
            let argument = self.term(*argument)?;
            return self.op(&format!("py.call/builtins.{name}"), vec![argument]);
        }
        unsupported()
    }

    /// Predicate of a branch condition: the truth coercion belongs to the
    /// consuming `Filter`, `Any` or `All`.
    fn predicate(&mut self, condition: ValueId, taken: bool) -> R<TermId> {
        let mut value = condition;
        if let Some(inst) = self.ir.def_inst(value) {
            if inst.opcode == "py.truth" && self.ir.def_block(value).is_some_and(|b| self.inside(b))
            {
                self.used.insert(inst.id);
                value = data_args(inst)
                    .first()
                    .copied()
                    .ok_or(ProofBlocker::UnsupportedOperation)?;
            }
        }
        let term = self.term(value)?;
        if taken {
            Ok(term)
        } else {
            self.negate(term)
        }
    }

    /// Logical negation under a truth test.
    fn negate(&mut self, term: TermId) -> R<TermId> {
        if let TermNode::PureOp { opcode, args, .. } = &self.arena.nodes[term as usize] {
            if opcode == "py.not_operator"
                && args.len() == 1
                && self
                    .laws
                    .permits(law::REWRITE_TRUTH_DOUBLE_NEGATION, &BTreeSet::new())
            {
                return Ok(args[0]);
            }
        }
        self.op("py.not_operator", vec![term])
    }
}

/// Element-wise body shared by loops, comprehensions, generators and builtins:
/// `MAP(f, FILTER(p_n, ... FILTER(p_1, X)))`.
struct Body {
    f: TermId,
    filters: Vec<TermId>,
}

fn filtered(body: &Body, input: Seq) -> Seq {
    body.filters
        .iter()
        .fold(input, |seq, &p| Seq::Filter(p, Box::new(seq)))
}

fn materialized(arena: &TermArena, body: &Body, input: Seq) -> Seq {
    let inner = filtered(body, input);
    if is_identity(arena, body.f) && !body.filters.is_empty() {
        inner
    } else {
        Seq::Map(body.f, Box::new(inner))
    }
}

fn mapped(body: &Body, input: Seq) -> Seq {
    Seq::Map(body.f, Box::new(filtered(body, input)))
}

#[derive(Clone, Debug)]
struct Decision {
    condition: ValueId,
    taken: bool,
    guard: Option<ConstraintId>,
    successor: BlockId,
    branch: InstId,
}

#[derive(Clone, Debug)]
enum End {
    Latch(u32),
    Return { inst: InstId, value: ValueId },
}

#[derive(Clone, Debug)]
struct Path {
    blocks: Vec<BlockId>,
    edges: BTreeSet<u32>,
    decisions: Vec<Decision>,
    end: End,
}

struct Shape<'f> {
    header: BlockId,
    exit: BlockId,
    preheader_edge: u32,
    blocks: BTreeSet<BlockId>,
    next: &'f Instruction,
    item: ValueId,
    iterable: ValueId,
    iter_inst: Option<InstId>,
    test_branch: InstId,
    guard: Option<ConstraintId>,
    invariant: BTreeMap<ValueId, ValueId>,
    carried: Vec<&'f Instruction>,
    paths: Vec<Path>,
}

const MAX_PATHS: usize = 64;

fn shape<'f>(ir: &Ir<'f>, header: BlockId, generator: bool) -> R<Shape<'f>> {
    let blocks = ir
        .cfg
        .loops
        .get(&header)
        .cloned()
        .ok_or(ProofBlocker::UnsupportedOperation)?;
    require(
        !ir.cfg
            .loops
            .keys()
            .any(|&other| other != header && blocks.contains(&other)),
        ProofBlocker::UnsupportedOperation,
    )?;
    let code = ir
        .blocks
        .get(&header)
        .ok_or(ProofBlocker::UnsupportedOperation)?;
    let split = code
        .insts
        .iter()
        .position(|inst| inst.opcode != "phi")
        .unwrap_or(code.insts.len());
    let (phis, rest) = code.insts.split_at(split);
    let [next] = rest else {
        return unsupported();
    };
    require(
        next.opcode == "py.iter.next",
        ProofBlocker::UnsupportedOperation,
    )?;
    let [iterator] = data_args(next) else {
        return unsupported();
    };
    let [present, item, _] = next.results.as_slice() else {
        return unsupported();
    };
    let memory_in = next.args.last().copied();
    let mut test = None;
    for edge in ir.edges(header) {
        match (edge.kind, edge.to) {
            (FlowKind::Exception, None) => {}
            (FlowKind::Normal, Some(to)) if test.is_none() && blocks.contains(&to) => {
                test = Some(to)
            }
            _ => return Err(ProofBlocker::UnsupportedScope),
        }
    }
    let test = test.ok_or(ProofBlocker::UnsupportedOperation)?;
    let test_code = ir
        .blocks
        .get(&test)
        .ok_or(ProofBlocker::UnsupportedOperation)?;
    let [branch] = test_code.insts.as_slice() else {
        return unsupported();
    };
    require(
        branch.opcode == "py.branch" && branch.args == [*present],
        ProofBlocker::UnsupportedOperation,
    )?;
    let (mut body, mut exit, mut guard) = (None, None, None);
    for edge in ir.edges(test) {
        match (edge.kind, edge.to) {
            (FlowKind::True, Some(to)) if blocks.contains(&to) => {
                body = Some(to);
                guard = edge.guard;
            }
            (FlowKind::False, Some(to)) if !blocks.contains(&to) => exit = Some(to),
            _ => return unsupported(),
        }
    }
    let body = body.ok_or(ProofBlocker::UnsupportedOperation)?;
    let exit = exit.ok_or(ProofBlocker::UnsupportedOperation)?;
    let preds = ir.cfg.preds.get(&header).cloned().unwrap_or_default();
    let outside: Vec<_> = preds.iter().filter(|p| !blocks.contains(&p.1)).collect();
    let [&(preheader_edge, _)] = outside.as_slice() else {
        return unsupported();
    };
    for &(edge, _) in &preds {
        let kind = ir.f.cfg.iter().find(|e| e.id == edge).map(|e| e.kind);
        require(
            kind == Some(FlowKind::Normal),
            ProofBlocker::UnsupportedOperation,
        )?;
    }
    let (iterable, iter_inst) = if generator {
        require(
            ir.f.params.first() == Some(iterator) && ir.def_inst(*iterator).is_none(),
            ProofBlocker::UnsupportedOperation,
        )?;
        (*iterator, None)
    } else {
        let (inst, block) = ir
            .def
            .get(iterator)
            .copied()
            .ok_or(ProofBlocker::UnsupportedOperation)?;
        require(
            inst.opcode == "py.iter"
                && !blocks.contains(&block)
                && ir.cfg.dominates(block, header)
                && data_results(inst).first() == Some(iterator)
                && ir.uses(*iterator) == [next.id],
            ProofBlocker::UnsupportedOperation,
        )?;
        let [iterable] = data_args(inst) else {
            return unsupported();
        };
        (*iterable, Some(inst.id))
    };
    let mut invariant = BTreeMap::new();
    let mut carried = Vec::new();
    for phi in phis {
        let [result] = phi.results.as_slice() else {
            return unsupported();
        };
        let entry = phi
            .phi_inputs
            .iter()
            .find(|input| input.cfg_edge == preheader_edge)
            .ok_or(ProofBlocker::UnsupportedOperation)?;
        if Some(*result) == memory_in {
            continue;
        }
        let back_to_self = phi
            .phi_inputs
            .iter()
            .filter(|input| input.cfg_edge != preheader_edge)
            .all(|input| ir.copies_to(input.value) == *result);
        if back_to_self {
            invariant.insert(*result, entry.value);
        } else {
            carried.push(phi);
        }
    }
    let paths = enumerate_paths(ir, header, body, generator)?;
    Ok(Shape {
        header,
        exit,
        preheader_edge,
        blocks,
        next,
        item: *item,
        iterable,
        iter_inst,
        test_branch: branch.id,
        guard,
        invariant,
        carried,
        paths,
    })
}

fn enumerate_paths(ir: &Ir<'_>, header: BlockId, start: BlockId, generator: bool) -> R<Vec<Path>> {
    let mut done = Vec::new();
    let mut work = vec![Path {
        blocks: vec![start],
        edges: BTreeSet::new(),
        decisions: vec![],
        end: End::Latch(u32::MAX),
    }];
    while let Some(path) = work.pop() {
        require(
            done.len() + work.len() < MAX_PATHS,
            ProofBlocker::UnsupportedOperation,
        )?;
        let block = *path.blocks.last().expect("non-empty path");
        let code = ir
            .blocks
            .get(&block)
            .ok_or(ProofBlocker::UnsupportedOperation)?;
        let last = code.insts.last();
        let yields = generator && last.is_some_and(|inst| inst.opcode == "py.yield");
        let mut successors = Vec::new();
        let mut ended = None;
        for edge in ir.edges(block) {
            match (edge.kind, edge.to) {
                (FlowKind::Exception, None) => {}
                (FlowKind::Yield, None) if yields => {}
                (FlowKind::Resume, Some(to)) if yields => successors.push((edge, to, None)),
                (FlowKind::Return, None) => {
                    let inst = last
                        .filter(|inst| inst.opcode == "py.return")
                        .ok_or(ProofBlocker::UnsupportedOperation)?;
                    let value = *inst
                        .args
                        .first()
                        .ok_or(ProofBlocker::UnsupportedOperation)?;
                    ended = Some(End::Return {
                        inst: inst.id,
                        value,
                    });
                }
                (FlowKind::Normal, Some(to)) => successors.push((edge, to, None)),
                (FlowKind::True | FlowKind::False, Some(to)) => {
                    let branch = last
                        .filter(|inst| inst.opcode == "py.branch" && inst.args.len() == 1)
                        .ok_or(ProofBlocker::UnsupportedOperation)?;
                    let decision = Decision {
                        condition: branch.args[0],
                        taken: edge.kind == FlowKind::True,
                        guard: edge.guard,
                        successor: to,
                        branch: branch.id,
                    };
                    successors.push((edge, to, Some(decision)));
                }
                _ => return Err(ProofBlocker::UnsupportedScope),
            }
        }
        if let Some(end) = ended {
            require(successors.is_empty(), ProofBlocker::UnsupportedOperation)?;
            done.push(Path { end, ..path });
            continue;
        }
        require(!successors.is_empty(), ProofBlocker::UnsupportedOperation)?;
        for (edge, to, decision) in successors {
            let mut next = path.clone();
            next.edges.insert(edge.id);
            next.decisions.extend(decision);
            if to == header {
                next.end = End::Latch(edge.id);
                done.push(next);
            } else {
                // Blocks outside the loop are only reached on the way to a
                // `return`; such paths are checked by the short-circuit idiom.
                require(
                    !next.blocks.contains(&to),
                    ProofBlocker::UnsupportedOperation,
                )?;
                next.blocks.push(to);
                work.push(next);
            }
        }
    }
    done.sort_by(|a, b| a.blocks.cmp(&b.blocks));
    Ok(done)
}

/// Value of `value` at the end of `path`, through body joins and copies.
fn on_path(ir: &Ir<'_>, path: &Path, mut value: ValueId) -> ValueId {
    loop {
        let Some((inst, block)) = ir.def.get(&value).copied() else {
            return value;
        };
        match inst.opcode.as_str() {
            "phi" if path.blocks.contains(&block) => {
                match inst
                    .phi_inputs
                    .iter()
                    .find(|input| path.edges.contains(&input.cfg_edge))
                {
                    Some(input) => value = input.value,
                    None => return value,
                }
            }
            "py.bind_local" | "py.load_local_checked" if !inst.args.is_empty() => {
                value = inst.args[0]
            }
            _ => return value,
        }
    }
}

/// Every use of a loop-carried phi only feeds loop phis back.
fn feeds_back_only(ir: &Ir<'_>, phi: ValueId, blocks: &BTreeSet<BlockId>) -> bool {
    let mut seen = BTreeSet::new();
    let mut work = vec![phi];
    while let Some(value) = work.pop() {
        if !seen.insert(value) {
            continue;
        }
        for &user in ir.uses(value) {
            match ir.insts.get(&user) {
                Some((inst, block)) if inst.opcode == "phi" && blocks.contains(block) => {
                    work.extend(inst.results.iter().copied())
                }
                _ => return false,
            }
        }
    }
    true
}

enum Sink {
    /// `acc.append(v)` on a list accumulator: (getattr, call, receiver, value).
    Append(InstId, InstId, ValueId, ValueId),
    /// `py.comprehension.insert(result, v)`.
    Insert(InstId, ValueId, ValueId),
    /// `yield v` in a generator body.
    Yield(InstId, ValueId),
}

impl Sink {
    fn value(&self) -> ValueId {
        match self {
            Self::Append(_, _, _, value) | Self::Insert(_, _, value) | Self::Yield(_, value) => {
                *value
            }
        }
    }
}

fn sink(ir: &Ir<'_>, inst: &Instruction, generator: bool) -> R<Option<Sink>> {
    match inst.opcode.as_str() {
        "py.comprehension.insert" => {
            let [result, value] = data_args(inst) else {
                return unsupported();
            };
            Ok(Some(Sink::Insert(inst.id, *result, *value)))
        }
        "py.yield" if generator => {
            let [value] = inst.args.as_slice() else {
                return unsupported();
            };
            require(
                inst.results.iter().all(|r| ir.uses(*r).is_empty()),
                ProofBlocker::UnsupportedOperation,
            )?;
            Ok(Some(Sink::Yield(inst.id, *value)))
        }
        "py.call_opaque" => {
            let [callee, value] = data_args(inst) else {
                return Ok(None);
            };
            let Some(attribute) = ir.def_inst(*callee) else {
                return Ok(None);
            };
            let [receiver, name] = data_args(attribute) else {
                return Ok(None);
            };
            if attribute.opcode != "py.getattr_opaque"
                || ir.opcode(*name) != Some("py.name")
                || ir.literal(*name) != Some("append")
            {
                return Ok(None);
            }
            require(
                ir.uses(*callee) == [inst.id]
                    && data_results(inst).iter().all(|r| ir.uses(*r).is_empty())
                    && ir.opcode(*value) != Some("py.argument.keyword"),
                ProofBlocker::UnsupportedOperation,
            )?;
            Ok(Some(Sink::Append(attribute.id, inst.id, *receiver, *value)))
        }
        _ => Ok(None),
    }
}

/// Check that a fresh object is used only by the sinks inside the loop, by
/// local copies, and after the loop. Returns every alias of the object.
fn accumulator_alone(
    ir: &Ir<'_>,
    object: ValueId,
    shape: &Shape<'_>,
    sinks: &BTreeSet<InstId>,
) -> R<BTreeSet<ValueId>> {
    let mut members = BTreeSet::from([object]);
    let mut work = vec![object];
    while let Some(value) = work.pop() {
        for &user in ir.uses(value) {
            let (inst, block) = ir.insts[&user];
            let copy = matches!(
                inst.opcode.as_str(),
                "py.bind_local" | "py.load_local_checked"
            ) && inst.args.first() == Some(&value);
            let header_phi = inst.opcode == "phi"
                && block == shape.header
                && inst
                    .results
                    .first()
                    .is_some_and(|r| shape.invariant.contains_key(r));
            if copy || header_phi {
                for &result in data_results(inst) {
                    if members.insert(result) {
                        work.push(result);
                    }
                }
                continue;
            }
            let after = !shape.blocks.contains(&block) && ir.cfg.dominates(shape.exit, block);
            require(
                sinks.contains(&user) || after,
                ProofBlocker::UnsupportedOperation,
            )?;
        }
    }
    Ok(members)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mode {
    Function,
    Generator,
}

/// Result of lifting one natural loop.
struct LoopLift {
    arena: TermArena,
    term: Seq,
    body: Body,
    blocks: Vec<BlockId>,
    guards: Vec<ConstraintId>,
    evidence: BTreeSet<InstId>,
    live_out: ValueId,
}

fn common_obligations(ir: &Ir<'_>, shape: &Shape<'_>) -> R<BTreeSet<String>> {
    for &block in &shape.blocks {
        require(
            ir.exceptions_propagate(block),
            ProofBlocker::UnsupportedScope,
        )?;
    }
    if let Some(block) = shape.iter_inst.and_then(|id| ir.block_of(id)) {
        require(
            ir.exceptions_propagate(block),
            ProofBlocker::UnsupportedScope,
        )?;
    }
    Ok([
        law::OB_SINGLE_PASS,
        law::OB_EXCEPTIONS_PROPAGATE,
        law::OB_NO_SUSPENSION,
        law::OB_ITERABLE_UNMUTATED,
        law::OB_TARGET_DEAD,
    ]
    .into_iter()
    .map(str::to_owned)
    .collect())
}

fn permit(laws: &LawSet, key: &str, proved: &BTreeSet<String>) -> R<()> {
    require(laws.permits(key, proved), ProofBlocker::OpenAssumptions)
}

/// Every instruction of a region is accounted for by a term, a sink or the
/// loop skeleton, so no unmodeled effect or exception remains.
fn accounted(ir: &Ir<'_>, blocks: &BTreeSet<BlockId>, used: &BTreeSet<InstId>) -> R<()> {
    for &block in blocks {
        for inst in &ir.blocks[&block].insts {
            if used.contains(&inst.id) {
                continue;
            }
            let structural = matches!(
                inst.opcode.as_str(),
                "phi"
                    | "py.branch"
                    | "py.bind_local"
                    | "py.literal"
                    | "py.name"
                    | "py.none"
                    | "py.continue"
                    | "py.pass"
                    | "py.return"
            );
            require(structural, ProofBlocker::UnsupportedOperation)?;
        }
    }
    Ok(())
}

/// Instructions used only by a later stage must run after the earlier
/// decision, so a test always runs before the transform it guards.
fn staged(ir: &Ir<'_>, stages: &[(BTreeSet<InstId>, Option<BlockId>)]) -> R<()> {
    let mut earlier = BTreeSet::new();
    for (used, after) in stages {
        for inst in used.difference(&earlier) {
            let copy = ir.inst(*inst).is_some_and(|code| {
                matches!(
                    code.opcode.as_str(),
                    "py.bind_local" | "py.load_local_checked" | "py.literal" | "py.name"
                )
            });
            if copy {
                continue;
            }
            if let (Some(block), Some(start)) = (ir.block_of(*inst), after) {
                require(
                    ir.cfg.dominates(*start, block),
                    ProofBlocker::UnsupportedOperation,
                )?;
            }
        }
        earlier.extend(used.iter().copied());
    }
    Ok(())
}

fn lift_loop(ir: &Ir<'_>, header: BlockId, laws: &LawSet, mode: Mode) -> R<LoopLift> {
    ir.admissible()?;
    let shape = shape(ir, header, mode == Mode::Generator)?;
    let mut proved = common_obligations(ir, &shape)?;
    let generator = mode == Mode::Generator;
    let mut terms = Terms::new(ir, laws);
    terms.region = Some(shape.blocks.clone());
    terms.invariant = shape.invariant.clone();
    terms.item = Some(shape.item);
    terms.allow_inputs = !generator;
    let body_blocks: BTreeSet<BlockId> = shape
        .paths
        .iter()
        .flat_map(|path| path.blocks.iter().copied())
        .collect();
    let mut sinks_by_path = Vec::new();
    for path in &shape.paths {
        let mut found = Vec::new();
        for block in &path.blocks {
            for inst in &ir.blocks[block].insts {
                if let Some(sink) = sink(ir, inst, generator)? {
                    found.push(sink);
                }
            }
        }
        sinks_by_path.push(found);
    }
    let returns: Vec<usize> = (0..shape.paths.len())
        .filter(|&i| matches!(shape.paths[i].end, End::Return { .. }))
        .collect();
    let sinking: Vec<usize> = (0..shape.paths.len())
        .filter(|&i| !sinks_by_path[i].is_empty())
        .collect();
    // Target and temporary variables never escape the iteration.
    let mut accumulator = None;
    for phi in &shape.carried {
        let result = phi.results[0];
        if feeds_back_only(ir, result, &shape.blocks) {
            terms.carried.insert(result);
            continue;
        }
        require(
            accumulator.is_none() && returns.is_empty() && sinking.is_empty(),
            ProofBlocker::UnsupportedOperation,
        )?;
        accumulator = Some(*phi);
    }
    let mut evidence: BTreeSet<InstId> = [shape.next.id, shape.test_branch]
        .into_iter()
        .chain(shape.iter_inst)
        .collect();
    let mut guards: BTreeSet<ConstraintId> = shape.guard.into_iter().collect();
    let input = Seq::Input(terms.resolve(shape.iterable)?);
    let (term, body, live_out, idiom) = if !returns.is_empty() {
        // ANY / ALL: one short-circuit return, exhaustion returns the opposite.
        let [hit] = returns.as_slice() else {
            return unsupported();
        };
        require(sinking.is_empty(), ProofBlocker::UnsupportedOperation)?;
        let path = &shape.paths[*hit];
        let End::Return { inst, value } = path.end else {
            return unsupported();
        };
        let polarity = ir
            .literal_bool(ir.copies_to(value))
            .ok_or(ProofBlocker::UnsupportedOperation)?;
        let (last, filters) = path
            .decisions
            .split_last()
            .ok_or(ProofBlocker::UnsupportedOperation)?;
        // Only the returned literal may follow the hit test.
        let tail = path
            .blocks
            .iter()
            .skip_while(|&&b| b != last.successor)
            .copied();
        for block in tail {
            for code in &ir.blocks[&block].insts {
                require(
                    matches!(
                        code.opcode.as_str(),
                        "py.literal" | "py.return" | "py.bind_local"
                    ),
                    ProofBlocker::UnsupportedOperation,
                )?;
            }
        }
        let (exhausted, exit_insts) = exhaustion(ir, shape.exit)?;
        require(
            ir.literal_bool(ir.copies_to(exhausted)) == Some(!polarity),
            ProofBlocker::UnsupportedOperation,
        )?;
        let mut stages = Vec::new();
        let mut predicates = Vec::new();
        let mut after = None;
        for decision in filters {
            let before = terms.used.clone();
            predicates.push(terms.predicate(decision.condition, decision.taken)?);
            stages.push((terms.used.difference(&before).copied().collect(), after));
            after = Some(decision.successor);
        }
        let before = terms.used.clone();
        let hit_term = terms.predicate(last.condition, last.taken)?;
        let p = if polarity {
            hit_term
        } else {
            terms.negate(hit_term)?
        };
        stages.push((terms.used.difference(&before).copied().collect(), after));
        staged(ir, &stages)?;
        for decision in &path.decisions {
            evidence.insert(decision.branch);
            guards.extend(decision.guard);
        }
        evidence.insert(inst);
        evidence.extend(exit_insts);
        evidence.extend(ir.def_inst(ir.copies_to(value)).map(|i| i.id));
        for other in &shape.paths {
            require(
                matches!(other.end, End::Latch(_)) || std::ptr::eq(other, path),
                ProofBlocker::UnsupportedOperation,
            )?;
        }
        let body = Body {
            f: p,
            filters: predicates,
        };
        let term = if polarity {
            Seq::Any(Box::new(mapped(&body, input)))
        } else {
            Seq::All(Box::new(mapped(&body, input)))
        };
        proved.extend(
            [
                law::OB_BOOL_COERCION,
                law::OB_SHORT_CIRCUIT,
                if polarity {
                    law::OB_EMPTY_FALSE
                } else {
                    law::OB_EMPTY_TRUE
                },
            ]
            .map(str::to_owned),
        );
        let idiom = if polarity { law::SEQ_ANY } else { law::SEQ_ALL };
        (term, body, exhausted, idiom)
    } else if !sinking.is_empty() {
        // MAP / FILTER (or a generator body): one insertion per iteration.
        let [index] = sinking.as_slice() else {
            return unsupported();
        };
        let [sink] = sinks_by_path[*index].as_slice() else {
            return unsupported();
        };
        let path = &shape.paths[*index];
        let mut sink_insts = BTreeSet::new();
        let live_out = match sink {
            Sink::Yield(inst, _) => {
                require(generator, ProofBlocker::UnsupportedOperation)?;
                sink_insts.insert(*inst);
                shape.iterable
            }
            Sink::Append(attribute, call, receiver, _) => {
                sink_insts.extend([*attribute, *call]);
                let object = fresh_list(ir, &mut terms, *receiver, &shape)?;
                accumulator_alone(ir, object, &shape, &BTreeSet::from([*attribute]))?;
                evidence.extend(ir.def_inst(object).map(|i| i.id));
                object
            }
            Sink::Insert(inst, result, _) => {
                sink_insts.insert(*inst);
                let object = fresh_list(ir, &mut terms, *result, &shape)?;
                accumulator_alone(ir, object, &shape, &BTreeSet::from([*inst]))?;
                evidence.extend(ir.def_inst(object).map(|i| i.id));
                object
            }
        };
        require(
            !generator || matches!(sink, Sink::Yield(..)),
            ProofBlocker::UnsupportedOperation,
        )?;
        require(
            terms.resolve(shape.iterable)? != live_out || generator,
            ProofBlocker::UnsupportedOperation,
        )?;
        let (stages, body) = element_body(&mut terms, path, sink.value())?;
        let mut stages = stages;
        if let Some(last) = path.decisions.last() {
            for inst in &sink_insts {
                stages.push((BTreeSet::from([*inst]), Some(last.successor)));
            }
        }
        staged(ir, &stages)?;
        terms.used.extend(sink_insts.iter().copied());
        for decision in &path.decisions {
            evidence.insert(decision.branch);
            guards.extend(decision.guard);
        }
        for other in &shape.paths {
            require(
                matches!(other.end, End::Latch(_)),
                ProofBlocker::UnsupportedOperation,
            )?;
        }
        proved.extend(
            [
                law::OB_FRESH_ACCUMULATOR,
                law::OB_ACCUMULATOR_UNALIASED,
                law::OB_ONE_INSERT,
                law::OB_TEST_BEFORE_TRANSFORM,
            ]
            .map(str::to_owned),
        );
        let idiom = if body.filters.is_empty() {
            law::SEQ_MAP
        } else {
            law::SEQ_FILTER
        };
        let term = materialized(&terms.arena, &body, input);
        (term, body, live_out, idiom)
    } else if let Some(phi) = accumulator {
        // FOLD_ADD: `a = z; a += f(x)` over exact integers.
        let acc = phi.results[0];
        let entry = phi
            .phi_inputs
            .iter()
            .find(|i| i.cfg_edge == shape.preheader_edge)
            .ok_or(ProofBlocker::UnsupportedOperation)?
            .value;
        let mut update = None;
        for path in &shape.paths {
            let End::Latch(edge) = path.end else {
                return unsupported();
            };
            let back = phi
                .phi_inputs
                .iter()
                .find(|i| i.cfg_edge == edge)
                .ok_or(ProofBlocker::UnsupportedOperation)?
                .value;
            let end = on_path(ir, path, back);
            if end == acc {
                continue;
            }
            let add = ir.def_inst(end).ok_or(ProofBlocker::UnsupportedOperation)?;
            require(
                matches!(add.opcode.as_str(), "py.inplace.+=" | "py.operator.+")
                    && update.is_none(),
                ProofBlocker::UnsupportedOperation,
            )?;
            let [lhs, rhs] = data_args(add) else {
                return unsupported();
            };
            require(
                on_path(ir, path, *lhs) == acc,
                ProofBlocker::UnsupportedOperation,
            )?;
            update = Some((path, add, *lhs, *rhs));
        }
        let (path, add, lhs, rhs) = update.ok_or(ProofBlocker::UnsupportedOperation)?;
        // The accumulator is only read by its own update and after the loop.
        let load = ir.def_inst(lhs).ok_or(ProofBlocker::UnsupportedOperation)?;
        require(
            load.opcode == "py.load_local_checked"
                && load.args.first() == Some(&acc)
                && ir.uses(lhs) == [add.id],
            ProofBlocker::UnsupportedOperation,
        )?;
        for &user in ir.uses(acc) {
            let (inst, block) = ir.insts[&user];
            let inside = shape.blocks.contains(&block);
            let allowed = user == load.id
                || (inside && inst.opcode == "phi")
                || (!inside && ir.cfg.dominates(shape.exit, block));
            require(allowed, ProofBlocker::UnsupportedOperation)?;
        }
        for result in data_results(add) {
            for &user in ir.uses(*result) {
                let (inst, _) = ir.insts[&user];
                require(
                    inst.opcode == "py.bind_local"
                        && data_results(inst).iter().all(|bound| {
                            ir.uses(*bound).iter().all(|u| {
                                ir.insts.get(u).is_some_and(|(i, b)| {
                                    i.opcode == "phi" && shape.blocks.contains(b)
                                })
                            })
                        }),
                    ProofBlocker::UnsupportedOperation,
                )?;
            }
        }
        terms.used.extend([add.id, load.id]);
        let mut start_terms = Terms::new(ir, laws);
        let z = start_terms.term(entry)?;
        let z_node = start_terms.arena.nodes[z as usize].clone();
        require(
            matches!(&z_node, TermNode::Literal { .. } | TermNode::Input { .. }),
            ProofBlocker::UnsupportedOperation,
        )?;
        let z_block = ir.def_block(ir.copies_to(entry));
        require(
            z_block.is_none_or(|b| !shape.blocks.contains(&b) && ir.cfg.dominates(b, header)),
            ProofBlocker::UnsupportedOperation,
        )?;
        evidence.extend(start_terms.used.iter().copied());
        let z = push(&mut terms.arena, z_node.clone());
        let (mut stages, body) = element_body(&mut terms, path, rhs)?;
        if let Some(last) = path.decisions.last() {
            stages.push((BTreeSet::from([add.id]), Some(last.successor)));
        }
        staged(ir, &stages)?;
        for decision in &path.decisions {
            evidence.insert(decision.branch);
            guards.extend(decision.guard);
        }
        let exact = int_like(node_type(&z_node))
            && node_type(&z_node).atoms.contains(&INT.to_owned())
            && int_like(node_type(&terms.arena.nodes[body.f as usize]));
        require(exact, ProofBlocker::OpenAssumptions)?;
        proved.extend(
            [
                law::OB_ACCUMULATOR_UNALIASED,
                law::OB_EXACT_INT,
                law::OB_SAME_START,
                law::OB_NO_INPLACE,
                law::OB_NO_OVERFLOW,
            ]
            .map(str::to_owned),
        );
        let term = Seq::FoldAdd(z, Box::new(mapped(&body, input)));
        (term, body, acc, law::SEQ_FOLD_ADD)
    } else {
        return unsupported();
    };
    accounted(ir, &body_blocks, &terms.used)?;
    permit(laws, law::ITER_NATIVE, &proved)?;
    if mode == Mode::Function {
        permit(laws, idiom, &proved)?;
    } else {
        require(
            idiom == law::SEQ_MAP || idiom == law::SEQ_FILTER,
            ProofBlocker::UnsupportedOperation,
        )?;
    }
    evidence.extend(terms.used.iter().copied());
    let mut blocks: Vec<BlockId> = vec![header];
    blocks.extend(shape.blocks.iter().copied().filter(|&b| b != header));
    Ok(LoopLift {
        arena: terms.arena,
        term,
        body,
        blocks,
        guards: guards.into_iter().collect(),
        evidence,
        live_out,
    })
}

/// The receiver of an `append` or `insert` resolves to a fresh, empty list
/// allocated before the loop.
fn fresh_list(
    ir: &Ir<'_>,
    terms: &mut Terms<'_, '_>,
    receiver: ValueId,
    shape: &Shape<'_>,
) -> R<ValueId> {
    let object = terms.resolve(receiver)?;
    let (inst, block) = ir
        .def
        .get(&object)
        .copied()
        .ok_or(ProofBlocker::UnsupportedOperation)?;
    let fresh = match inst.opcode.as_str() {
        "py.literal.list" => data_args(inst).is_empty(),
        "py.comprehension" => {
            inst.args.is_empty() && ir.exact_type(object).atoms == ["builtins.list"]
        }
        _ => false,
    };
    require(
        fresh
            && inst.allocation.as_ref().map(|a| a.object) == Some(object)
            && !shape.blocks.contains(&block)
            && ir.cfg.dominates(block, shape.header),
        ProofBlocker::UnsupportedOperation,
    )?;
    Ok(object)
}

/// Predicates of the decisions on `path` (outermost first) and the element
/// transform, with the instructions each stage introduces.
type Stages = Vec<(BTreeSet<InstId>, Option<BlockId>)>;

fn element_body(terms: &mut Terms<'_, '_>, path: &Path, value: ValueId) -> R<(Stages, Body)> {
    let mut stages = Vec::new();
    let mut filters = Vec::new();
    let mut after = None;
    for decision in &path.decisions {
        let before = terms.used.clone();
        filters.push(terms.predicate(decision.condition, decision.taken)?);
        stages.push((terms.used.difference(&before).copied().collect(), after));
        after = Some(decision.successor);
    }
    let before = terms.used.clone();
    let f = terms.term(value)?;
    stages.push((terms.used.difference(&before).copied().collect(), after));
    Ok((stages, Body { f, filters }))
}

/// Straight-line code after exhaustion that returns a literal.
fn exhaustion(ir: &Ir<'_>, mut block: BlockId) -> R<(ValueId, BTreeSet<InstId>)> {
    let mut seen = BTreeSet::new();
    let mut insts = BTreeSet::new();
    loop {
        require(seen.insert(block), ProofBlocker::UnsupportedOperation)?;
        let code = ir
            .blocks
            .get(&block)
            .ok_or(ProofBlocker::UnsupportedOperation)?;
        for inst in &code.insts {
            require(
                matches!(
                    inst.opcode.as_str(),
                    "py.literal" | "py.return" | "py.bind_local"
                ),
                ProofBlocker::UnsupportedOperation,
            )?;
            insts.insert(inst.id);
        }
        let edges = ir.edges(block);
        if let [edge] = edges {
            match (edge.kind, edge.to) {
                (FlowKind::Return, None) => {
                    let ret = code
                        .insts
                        .last()
                        .filter(|inst| inst.opcode == "py.return")
                        .ok_or(ProofBlocker::UnsupportedOperation)?;
                    let value = *ret.args.first().ok_or(ProofBlocker::UnsupportedOperation)?;
                    insts.extend(ir.def_inst(ir.copies_to(value)).map(|i| i.id));
                    return Ok((value, insts));
                }
                (FlowKind::Normal, Some(to)) => block = to,
                _ => return unsupported(),
            }
        } else {
            return unsupported();
        }
    }
}

fn finish(lift: LoopLift) -> Lift {
    Lift {
        term: lift.term,
        blocks: lift.blocks,
        guards: lift.guards,
        evidence: lift.evidence.into_iter().collect(),
        live_out: lift.live_out,
        arena: lift.arena,
    }
}

/// Lift the natural loop at `header` to a `loop-v3` sequence term.
pub fn lift(f: &FunctionIr, header: BlockId, laws: &LawSet) -> Result<Lift, ProofBlocker> {
    let ir = Ir::new(f);
    lift_loop(&ir, header, laws, Mode::Function).map(finish)
}

fn import(dst: &mut TermArena, src: &TermArena, term: TermId) -> R<TermId> {
    let node = match &src.nodes[term as usize] {
        TermNode::Input { .. } => return Err(ProofBlocker::OpenBinding),
        TermNode::PureOp {
            language,
            opcode,
            semantics,
            args,
            ty,
        } => TermNode::PureOp {
            language: *language,
            opcode: opcode.clone(),
            semantics: semantics.clone(),
            args: args
                .iter()
                .map(|&arg| import(dst, src, arg))
                .collect::<R<Vec<_>>>()?,
            ty: ty.clone(),
        },
        other => other.clone(),
    };
    Ok(push(dst, node))
}

fn defined_function<'m>(
    ir: &Ir<'_>,
    module: &'m ModuleIr,
    value: ValueId,
    opcode: &str,
) -> R<&'m FunctionIr> {
    require(ir.opcode(value) == Some(opcode), ProofBlocker::OpenBinding)?;
    let label = ir.literal(value).ok_or(ProofBlocker::OpenBinding)?;
    let id: FnId = label
        .rsplit_once('#')
        .and_then(|(_, id)| id.parse().ok())
        .ok_or(ProofBlocker::OpenBinding)?;
    module
        .functions
        .iter()
        .find(|f| f.id == id && f.id != ir.f.id)
        .ok_or(ProofBlocker::OpenBinding)
}

/// A closed lambda `lambda x: e` as a term over De Bruijn index zero.
fn lambda_term(lambda: &FunctionIr, laws: &LawSet, dst: &mut TermArena) -> R<TermId> {
    let ir = Ir::new(lambda);
    ir.admissible()?;
    let [param] = lambda.params.as_slice() else {
        return unsupported();
    };
    let mut ret = None;
    for block in &lambda.blocks {
        for edge in ir.edges(block.id) {
            match (edge.kind, edge.to) {
                (FlowKind::Normal, Some(_)) | (FlowKind::Exception, None) => {}
                (FlowKind::Return, None) => {
                    let inst = block
                        .insts
                        .last()
                        .filter(|inst| inst.opcode == "py.return")
                        .ok_or(ProofBlocker::UnsupportedOperation)?;
                    require(ret.is_none(), ProofBlocker::UnsupportedOperation)?;
                    ret = Some(
                        *inst
                            .args
                            .first()
                            .ok_or(ProofBlocker::UnsupportedOperation)?,
                    );
                }
                _ => return unsupported(),
            }
        }
    }
    let value = ret.ok_or(ProofBlocker::UnsupportedOperation)?;
    let mut terms = Terms::new(&ir, laws);
    terms.item = Some(*param);
    terms.allow_inputs = false;
    let term = terms.term(value)?;
    let all: BTreeSet<BlockId> = lambda.blocks.iter().map(|b| b.id).collect();
    for block in &all {
        for inst in &ir.blocks[block].insts {
            require(
                terms.used.contains(&inst.id)
                    || matches!(
                        inst.opcode.as_str(),
                        "mem.state" | "py.unbound" | "py.return"
                    ),
                ProofBlocker::UnsupportedOperation,
            )?;
        }
    }
    permit(
        laws,
        law::CALLABLE_LAMBDA,
        &[law::OB_CLOSED_CALLABLE, law::OB_PURE_BODY]
            .map(str::to_owned)
            .into_iter()
            .collect(),
    )?;
    import(dst, &terms.arena, term)
}

/// Element body of a generator expression over its iterator parameter.
fn generator_body(generator: &FunctionIr, laws: &LawSet, dst: &mut TermArena) -> R<Body> {
    let ir = Ir::new(generator);
    let headers: Vec<BlockId> = ir.cfg.loops.keys().copied().collect();
    let [header] = headers.as_slice() else {
        return unsupported();
    };
    let lifted = lift_loop(&ir, *header, laws, Mode::Generator)?;
    let shape = shape(&ir, *header, true)?;
    let (_, exit_insts) = {
        // Generator exhaustion returns `None` and nothing else.
        let mut block = shape.exit;
        let mut insts = BTreeSet::new();
        loop {
            let code = ir.blocks[&block].insts.as_slice();
            for inst in code {
                require(
                    matches!(inst.opcode.as_str(), "py.none" | "py.return"),
                    ProofBlocker::UnsupportedOperation,
                )?;
                insts.insert(inst.id);
            }
            match ir.edges(block) {
                [edge] if edge.kind == FlowKind::Normal && edge.to.is_some() => {
                    block = edge.to.expect("normal edge target")
                }
                [edge] if edge.kind == FlowKind::Return => break,
                _ => return unsupported(),
            }
        }
        ((), insts)
    };
    let mut allowed: BTreeSet<InstId> = lifted.evidence.clone();
    allowed.extend(exit_insts);
    for block in &generator.blocks {
        for inst in &block.insts {
            let skeleton = matches!(inst.opcode.as_str(), "mem.state" | "py.unbound" | "phi")
                || shape.blocks.contains(&block.id);
            require(
                allowed.contains(&inst.id) || skeleton,
                ProofBlocker::UnsupportedOperation,
            )?;
        }
    }
    permit(
        laws,
        law::CALLABLE_GENERATOR,
        &[
            law::OB_CLOSED_CALLABLE,
            law::OB_PURE_BODY,
            law::OB_SINGLE_CONSUMPTION,
        ]
        .map(str::to_owned)
        .into_iter()
        .collect(),
    )?;
    let f = import(dst, &lifted.arena, lifted.body.f)?;
    let filters = lifted
        .body
        .filters
        .iter()
        .map(|&p| import(dst, &lifted.arena, p))
        .collect::<R<Vec<_>>>()?;
    Ok(Body { f, filters })
}

/// One-element callback of `map` or `filter`.
fn callback(
    ir: &Ir<'_>,
    module: Option<&ModuleIr>,
    laws: &LawSet,
    value: ValueId,
    terms: &mut Terms<'_, '_>,
    evidence: &mut BTreeSet<InstId>,
) -> R<TermId> {
    let def = ir.def_inst(value).ok_or(ProofBlocker::OpenBinding)?;
    evidence.insert(def.id);
    match def.opcode.as_str() {
        "py.load_builtin" => {
            let name = ir.literal(value).ok_or(ProofBlocker::OpenBinding)?;
            require(
                law::PURE_BUILTINS.contains(&name),
                ProofBlocker::OpenBinding,
            )?;
            let x = terms.bound();
            terms.op(&format!("py.call/builtins.{name}"), vec![x])
        }
        "py.function.define" => {
            let module = module.ok_or(ProofBlocker::OpenBinding)?;
            require(
                def.args.is_empty() && ir.uses(value).len() == 1,
                ProofBlocker::OpenBinding,
            )?;
            let lambda = defined_function(ir, module, value, "py.function.define")?;
            let label = ir.literal(value).unwrap_or_default();
            require(label.contains("<lambda>"), ProofBlocker::OpenBinding)?;
            lambda_term(lambda, laws, &mut terms.arena)
        }
        _ => Err(ProofBlocker::OpenBinding),
    }
}

/// `map(f, X)`, `filter(p, X)`, a generator expression, or a plain iterable.
fn producer(
    ir: &Ir<'_>,
    module: Option<&ModuleIr>,
    laws: &LawSet,
    value: ValueId,
    terms: &mut Terms<'_, '_>,
    evidence: &mut BTreeSet<InstId>,
) -> R<(Body, ValueId)> {
    let proved: BTreeSet<String> = [law::OB_BUILTINS_UNSHADOWED, law::OB_SINGLE_CONSUMPTION]
        .map(str::to_owned)
        .into_iter()
        .collect();
    let Some((inst, block)) = ir.def.get(&value).copied() else {
        let x = terms.bound();
        return Ok((
            Body {
                f: x,
                filters: vec![],
            },
            value,
        ));
    };
    let single = ir.uses(value).len() == 1;
    match inst.opcode.as_str() {
        "py.call" => match ir.builtin_callee(inst) {
            Some(name @ ("map" | "filter")) => {
                require(single, ProofBlocker::UnsupportedOperation)?;
                require(
                    ir.exceptions_propagate(block),
                    ProofBlocker::UnsupportedScope,
                )?;
                let [callee, function, source] = data_args(inst) else {
                    return unsupported();
                };
                require(
                    ir.opcode(*source) != Some("py.argument.keyword"),
                    ProofBlocker::UnsupportedOperation,
                )?;
                permit(laws, &law::builtin(name), &proved)?;
                evidence.insert(inst.id);
                evidence.extend(ir.def_inst(*callee).map(|i| i.id));
                let source = terms.resolve(*source)?;
                if name == "map" {
                    let f = callback(ir, module, laws, *function, terms, evidence)?;
                    Ok((Body { f, filters: vec![] }, source))
                } else {
                    let p = if ir.opcode(*function) == Some("py.literal")
                        && ir.exact_type(*function).atoms == ["builtins.NoneType"]
                    {
                        evidence.extend(ir.def_inst(*function).map(|i| i.id));
                        terms.bound()
                    } else {
                        callback(ir, module, laws, *function, terms, evidence)?
                    };
                    let x = terms.bound();
                    Ok((
                        Body {
                            f: x,
                            filters: vec![p],
                        },
                        source,
                    ))
                }
            }
            _ => {
                let x = terms.bound();
                Ok((
                    Body {
                        f: x,
                        filters: vec![],
                    },
                    value,
                ))
            }
        },
        "py.generator_expression" => {
            let module = module.ok_or(ProofBlocker::OpenBinding)?;
            require(single, ProofBlocker::UnsupportedOperation)?;
            let [iterator] = inst.args.as_slice() else {
                return unsupported();
            };
            let iter = ir
                .def_inst(*iterator)
                .ok_or(ProofBlocker::UnsupportedOperation)?;
            require(
                iter.opcode == "py.iter" && ir.uses(*iterator) == [inst.id],
                ProofBlocker::UnsupportedOperation,
            )?;
            let iter_block = ir.def_block(*iterator).expect("defined iterator");
            require(
                ir.exceptions_propagate(iter_block),
                ProofBlocker::UnsupportedScope,
            )?;
            let [source] = data_args(iter) else {
                return unsupported();
            };
            let generator = defined_function(ir, module, value, "py.generator_expression")?;
            let body = generator_body(generator, laws, &mut terms.arena)?;
            evidence.extend([inst.id, iter.id]);
            let source = terms.resolve(*source)?;
            Ok((body, source))
        }
        _ => {
            let x = terms.bound();
            Ok((
                Body {
                    f: x,
                    filters: vec![],
                },
                value,
            ))
        }
    }
}

/// Lift a builtin consumer call: `list(...)`, `sum(..., z)`, `any(...)`, `all(...)`.
fn lift_call(ir: &Ir<'_>, call: InstId, laws: &LawSet, module: Option<&ModuleIr>) -> R<Lift> {
    ir.admissible()?;
    let (inst, block) = ir
        .insts
        .get(&call)
        .copied()
        .ok_or(ProofBlocker::UnsupportedOperation)?;
    let name = ir
        .builtin_callee(inst)
        .ok_or(ProofBlocker::UnsupportedOperation)?;
    require(
        matches!(name, "list" | "sum" | "any" | "all"),
        ProofBlocker::UnsupportedOperation,
    )?;
    require(
        ir.exceptions_propagate(block),
        ProofBlocker::UnsupportedScope,
    )?;
    let args = &data_args(inst)[1..];
    for &arg in args {
        require(
            !matches!(
                ir.opcode(arg),
                Some("py.argument.keyword" | "py.list_splat" | "py.dictionary_splat")
            ),
            ProofBlocker::UnsupportedOperation,
        )?;
    }
    let source = *args.first().ok_or(ProofBlocker::UnsupportedOperation)?;
    let mut proved: BTreeSet<String> = [
        law::OB_BUILTINS_UNSHADOWED,
        law::OB_SINGLE_CONSUMPTION,
        law::OB_SINGLE_PASS,
        law::OB_ITERABLE_UNMUTATED,
        law::OB_EXCEPTIONS_PROPAGATE,
        law::OB_NO_SUSPENSION,
        law::OB_TARGET_DEAD,
    ]
    .map(str::to_owned)
    .into_iter()
    .collect();
    permit(laws, &law::builtin(name), &proved)?;
    let mut terms = Terms::new(ir, laws);
    let mut evidence: BTreeSet<InstId> = [inst.id].into_iter().collect();
    evidence.extend(ir.def_inst(inst.args[0]).map(|i| i.id));
    let (body, source) = producer(ir, module, laws, source, &mut terms, &mut evidence)?;
    let input = Seq::Input(source);
    let (term, idiom) = match (name, args.len()) {
        ("list", 1) => {
            proved.extend(
                [
                    law::OB_FRESH_ACCUMULATOR,
                    law::OB_ACCUMULATOR_UNALIASED,
                    law::OB_ONE_INSERT,
                    law::OB_TEST_BEFORE_TRANSFORM,
                ]
                .map(str::to_owned),
            );
            let idiom = if body.filters.is_empty() {
                law::SEQ_MAP
            } else {
                law::SEQ_FILTER
            };
            (materialized(&terms.arena, &body, input), idiom)
        }
        ("sum", 1 | 2) => {
            let z = match args.get(1) {
                Some(&start) => {
                    let node = ir
                        .literal_node(ir.copies_to(start))
                        .ok_or(ProofBlocker::UnsupportedOperation)?;
                    evidence.extend(ir.def_inst(ir.copies_to(start)).map(|i| i.id));
                    push(&mut terms.arena, node)
                }
                None => push(
                    &mut terms.arena,
                    TermNode::Literal {
                        value: "0".into(),
                        ty: TypeSet::closed([INT]),
                    },
                ),
            };
            let exact = node_type(&terms.arena.nodes[z as usize]).atoms == [INT]
                && int_like(node_type(&terms.arena.nodes[body.f as usize]));
            require(exact, ProofBlocker::OpenAssumptions)?;
            proved.extend(
                [
                    law::OB_ACCUMULATOR_UNALIASED,
                    law::OB_EXACT_INT,
                    law::OB_SAME_START,
                    law::OB_NO_INPLACE,
                    law::OB_NO_OVERFLOW,
                ]
                .map(str::to_owned),
            );
            (
                Seq::FoldAdd(z, Box::new(mapped(&body, input))),
                law::SEQ_FOLD_ADD,
            )
        }
        ("any" | "all", 1) => {
            proved.extend(
                [
                    law::OB_BOOL_COERCION,
                    law::OB_SHORT_CIRCUIT,
                    if name == "any" {
                        law::OB_EMPTY_FALSE
                    } else {
                        law::OB_EMPTY_TRUE
                    },
                ]
                .map(str::to_owned),
            );
            let inner = Box::new(mapped(&body, input));
            if name == "any" {
                (Seq::Any(inner), law::SEQ_ANY)
            } else {
                (Seq::All(inner), law::SEQ_ALL)
            }
        }
        _ => return unsupported(),
    };
    permit(laws, law::ITER_NATIVE, &proved)?;
    permit(laws, idiom, &proved)?;
    evidence.extend(terms.used.iter().copied());
    let blocks: BTreeSet<BlockId> = evidence.iter().filter_map(|&i| ir.block_of(i)).collect();
    let live_out = *data_results(inst)
        .first()
        .ok_or(ProofBlocker::UnsupportedOperation)?;
    Ok(Lift {
        term,
        blocks: blocks.into_iter().collect(),
        guards: vec![],
        evidence: evidence.into_iter().collect(),
        live_out,
        arena: terms.arena,
    })
}

fn consumer_calls(ir: &Ir<'_>) -> Vec<InstId> {
    ir.insts
        .values()
        .filter(|(inst, _)| {
            ir.builtin_callee(inst)
                .is_some_and(|name| matches!(name, "list" | "sum" | "any" | "all"))
        })
        .map(|(inst, _)| inst.id)
        .collect()
}

fn lift_all(f: &FunctionIr, laws: &LawSet, module: Option<&ModuleIr>) -> Vec<Lift> {
    let ir = Ir::new(f);
    let mut lifts: Vec<Lift> = ir
        .cfg
        .loops
        .keys()
        .filter_map(|&header| lift_loop(&ir, header, laws, Mode::Function).ok())
        .map(finish)
        .collect();
    lifts.extend(
        consumer_calls(&ir)
            .into_iter()
            .filter_map(|call| lift_call(&ir, call, laws, module).ok()),
    );
    lifts
}

/// Every loop and builtin form of `f` that lifts without module context.
pub fn lift_function(f: &FunctionIr, laws: &LawSet) -> Vec<Lift> {
    lift_all(f, laws, None)
}

/// Like [`lift_function`], also inlining generator expressions and closed
/// lambdas defined in the same module.
pub fn lift_module_function(module: &ModuleIr, id: FnId, laws: &LawSet) -> Vec<Lift> {
    module
        .functions
        .iter()
        .find(|f| f.id == id)
        .map(|f| lift_all(f, laws, Some(module)))
        .unwrap_or_default()
}

fn relift(ir: &Ir<'_>, lift: &Lift, laws: &LawSet, module: Option<&ModuleIr>) -> bool {
    let Some(&first) = lift.blocks.first() else {
        return false;
    };
    if ir.cfg.loops.contains_key(&first) {
        if let Ok(again) = lift_loop(ir, first, laws, Mode::Function) {
            return finish(again) == *lift;
        }
    }
    lift.evidence
        .iter()
        .filter(|&&id| {
            ir.inst(id).is_some_and(|inst| {
                ir.builtin_callee(inst)
                    .is_some_and(|name| matches!(name, "list" | "sum" | "any" | "all"))
            })
        })
        .any(|&call| lift_call(ir, call, laws, module).is_ok_and(|again| again == *lift))
}

fn seq_inputs(seq: &Seq, arena: &TermArena, out: &mut BTreeSet<ValueId>) {
    let term_inputs = |term: TermId, out: &mut BTreeSet<ValueId>| {
        let mut work = vec![term];
        while let Some(t) = work.pop() {
            match arena.nodes.get(t as usize) {
                Some(TermNode::Input { value, .. }) => {
                    out.insert(*value);
                }
                Some(TermNode::PureOp { args, .. }) => work.extend(args.iter().copied()),
                _ => {}
            }
        }
    };
    match seq {
        Seq::Input(value) => {
            out.insert(*value);
        }
        Seq::Map(t, inner) | Seq::Filter(t, inner) | Seq::FoldAdd(t, inner) => {
            term_inputs(*t, out);
            seq_inputs(inner, arena, out);
        }
        Seq::Any(inner) | Seq::All(inner) => seq_inputs(inner, arena, out),
    }
}

fn replay(
    f: &FunctionIr,
    module: Option<&ModuleIr>,
    lift: &Lift,
    world: &WorldState,
    laws: &LawSet,
) -> bool {
    if *world != world::analyze_world(f) {
        return false;
    }
    let ir = Ir::new(f);
    if !relift(&ir, lift, laws, module) {
        return false;
    }
    let region: BTreeSet<InstId> = lift
        .blocks
        .iter()
        .filter_map(|block| ir.blocks.get(block))
        .flat_map(|block| block.insts.iter().map(|inst| inst.id))
        .collect();
    let evidence: BTreeSet<InstId> = lift.evidence.iter().copied().collect();
    // Every opaque event of the region is a law-authorized step of the lift.
    let unexplained = world.opaque_events.iter().any(|event| {
        matches!(event, Memory::Opaque { site, .. }
            if region.contains(site) && !evidence.contains(site))
    });
    if unexplained {
        return false;
    }
    // The live-out depends only on live-ins and on the evidence.
    let mut stop = BTreeSet::new();
    seq_inputs(&lift.term, &lift.arena, &mut stop);
    world::opaque_sites_reaching(f, world, lift.live_out, &evidence, &stop)
        .iter()
        .all(|site| !region.contains(site))
}

/// Replay every obligation of `lift` on the original CFG: recompute the world,
/// lift the same region again under `laws`, demand an identical result, and
/// check that every opaque event of the region is law-authorized evidence on
/// which alone the live-out depends.
pub fn verify_lift_replay(f: &FunctionIr, lift: &Lift, world: &WorldState, laws: &LawSet) -> bool {
    replay(f, None, lift, world, laws)
}

/// [`verify_lift_replay`] for lifts produced by [`lift_module_function`].
pub fn verify_module_lift_replay(
    module: &ModuleIr,
    id: FnId,
    lift: &Lift,
    world: &WorldState,
    laws: &LawSet,
) -> bool {
    module
        .functions
        .iter()
        .find(|f| f.id == id)
        .is_some_and(|f| replay(f, Some(module), lift, world, laws))
}

fn type_text(ty: &TypeSet) -> String {
    format!("{}{}", ty.atoms.join("|"), if ty.open { "+" } else { "" })
}

struct Canon<'a> {
    arena: &'a TermArena,
    inputs: BTreeMap<ValueId, usize>,
    out: String,
}

impl Canon<'_> {
    fn input(&mut self, value: ValueId) -> usize {
        let next = self.inputs.len();
        *self.inputs.entry(value).or_insert(next)
    }

    fn text(&mut self, text: &str) {
        self.out
            .push_str(&serde_json::to_string(text).expect("string"));
    }

    fn term(&mut self, term: TermId) {
        match self.arena.nodes.get(term as usize) {
            None => self.out.push_str("(missing)"),
            Some(TermNode::Input { value, ty }) => {
                let k = self.input(*value);
                self.out.push_str(&format!("(in {k} "));
                self.text(&type_text(ty));
                self.out.push(')');
            }
            Some(TermNode::Bound { index, ty }) => {
                self.out.push_str(&format!("(bound {index} "));
                self.text(&type_text(ty));
                self.out.push(')');
            }
            Some(TermNode::Literal { value, ty }) => {
                self.out.push_str("(lit ");
                self.text(value);
                self.out.push(' ');
                self.text(&type_text(ty));
                self.out.push(')');
            }
            Some(TermNode::PureOp {
                language,
                opcode,
                semantics,
                args,
                ty,
            }) => {
                self.out.push_str("(op ");
                self.text(&format!("{language:?}"));
                self.out.push(' ');
                self.text(opcode);
                self.out.push(' ');
                self.text(semantics);
                self.out.push(' ');
                self.text(&type_text(ty));
                for &arg in args {
                    self.out.push(' ');
                    self.term(arg);
                }
                self.out.push(')');
            }
        }
    }

    fn seq(&mut self, seq: &Seq) {
        match seq {
            Seq::Input(value) => {
                let k = self.input(*value);
                self.out.push_str(&format!("(input {k})"));
            }
            Seq::Map(t, inner) | Seq::Filter(t, inner) | Seq::FoldAdd(t, inner) => {
                let tag = match seq {
                    Seq::Map(..) => "map",
                    Seq::Filter(..) => "filter",
                    _ => "fold-add",
                };
                self.out.push_str(&format!("({tag} "));
                self.term(*t);
                self.out.push(' ');
                self.seq(inner);
                self.out.push(')');
            }
            Seq::Any(inner) | Seq::All(inner) => {
                let tag = if matches!(seq, Seq::Any(_)) {
                    "any"
                } else {
                    "all"
                };
                self.out.push_str(&format!("({tag} "));
                self.seq(inner);
                self.out.push(')');
            }
        }
    }
}

fn canonical_text(seq: &Seq, arena: &TermArena) -> String {
    let mut canon = Canon {
        arena,
        inputs: BTreeMap::new(),
        out: String::new(),
    };
    canon.seq(seq);
    canon.out
}

/// Alpha-canonical digest of a lift: terms are hash-consed structurally,
/// bound variables are De Bruijn indices and live-ins are numbered by first
/// occurrence, so value numbering and names never matter.
pub fn canonical_seq_digest(lift: &Lift) -> [u8; 32] {
    let text = canonical_text(&lift.term, &lift.arena);
    let mut hasher = blake3::Hasher::new_derive_key("sci-norm loop-v3 sequence digest v1");
    hasher.update(LOOP_V3_PROFILE.as_bytes());
    hasher.update(&[0]);
    hasher.update(text.as_bytes());
    *hasher.finalize().as_bytes()
}

/// Every operation of every reachable term is still authorized.
fn terms_authorized(lift: &Lift, laws: &LawSet) -> bool {
    let mut roots = Vec::new();
    let mut work = vec![&lift.term];
    while let Some(seq) = work.pop() {
        match seq {
            Seq::Input(_) => {}
            Seq::Map(t, inner) | Seq::Filter(t, inner) | Seq::FoldAdd(t, inner) => {
                roots.push(*t);
                work.push(inner);
            }
            Seq::Any(inner) | Seq::All(inner) => work.push(inner),
        }
    }
    let none = BTreeSet::new();
    while let Some(term) = roots.pop() {
        match lift.arena.nodes.get(term as usize) {
            None => return false,
            Some(TermNode::PureOp {
                opcode,
                semantics,
                args,
                language,
                ..
            }) => {
                if *language != Language::Python
                    || *semantics != law::op(opcode)
                    || !laws.permits(semantics, &none)
                {
                    return false;
                }
                roots.extend(args.iter().copied());
            }
            Some(_) => {}
        }
    }
    true
}

/// Certified rewrites, each applied only when its law is permitted.
struct Rewriter<'a> {
    laws: &'a LawSet,
    src: &'a TermArena,
    dst: TermArena,
}

impl Rewriter<'_> {
    fn permitted(&self, key: &str) -> bool {
        self.laws.permits(key, &BTreeSet::new())
    }

    fn copy(&mut self, term: TermId) -> TermId {
        let node = match &self.src.nodes[term as usize] {
            TermNode::PureOp {
                language,
                opcode,
                semantics,
                args,
                ty,
            } => {
                let args = args.iter().map(|&a| self.copy(a)).collect();
                TermNode::PureOp {
                    language: *language,
                    opcode: opcode.clone(),
                    semantics: semantics.clone(),
                    args,
                    ty: ty.clone(),
                }
            }
            other => other.clone(),
        };
        push(&mut self.dst, node)
    }

    /// `not not p`, `truth(p)` and `bool(p)` are `p` under a truth test.
    fn truth(&mut self, term: TermId) -> TermId {
        if self.permitted(law::REWRITE_TRUTH_DOUBLE_NEGATION) {
            if let TermNode::PureOp { opcode, args, .. } = &self.src.nodes[term as usize] {
                if (opcode == "py.truth" || opcode == "py.call/builtins.bool") && args.len() == 1 {
                    return self.truth(args[0]);
                }
                if opcode == "py.not_operator" && args.len() == 1 {
                    if let TermNode::PureOp {
                        opcode: inner,
                        args: inner_args,
                        ..
                    } = &self.src.nodes[args[0] as usize]
                    {
                        if inner == "py.not_operator" && inner_args.len() == 1 {
                            return self.truth(inner_args[0]);
                        }
                    }
                }
            }
        }
        self.copy(term)
    }

    fn seq(&mut self, seq: &Seq, consumed: bool, truth: bool) -> Seq {
        match seq {
            Seq::Input(value) => Seq::Input(*value),
            Seq::Map(t, inner) => {
                if consumed
                    && is_identity(self.src, *t)
                    && self.permitted(law::REWRITE_MAP_IDENTITY)
                {
                    return self.seq(inner, true, false);
                }
                let t = if truth { self.truth(*t) } else { self.copy(*t) };
                Seq::Map(t, Box::new(self.seq(inner, true, false)))
            }
            Seq::Filter(t, inner) => {
                let t = self.truth(*t);
                Seq::Filter(t, Box::new(self.seq(inner, true, false)))
            }
            Seq::FoldAdd(t, inner) => {
                let t = self.copy(*t);
                Seq::FoldAdd(t, Box::new(self.seq(inner, true, false)))
            }
            Seq::Any(inner) => Seq::Any(Box::new(self.seq(inner, true, true))),
            Seq::All(inner) => Seq::All(Box::new(self.seq(inner, true, true))),
        }
    }
}

fn normalized(lift: &Lift, laws: &LawSet) -> (Seq, TermArena) {
    let mut rewriter = Rewriter {
        laws,
        src: &lift.arena,
        dst: TermArena::default(),
    };
    let seq = rewriter.seq(&lift.term, false, false);
    (seq, rewriter.dst)
}

/// Two lifts denote the same sequence computation: both are authorized term
/// by term under `laws`, and their alpha-canonical forms coincide after the
/// certified rewrites the same `laws` permit. `LawSet::empty()` never proves
/// an equivalence.
pub fn equivalent_lifts(a: &Lift, b: &Lift, laws: &LawSet) -> bool {
    if !terms_authorized(a, laws) || !terms_authorized(b, laws) {
        return false;
    }
    let proved = all_obligations();
    if !laws.permits(law::ITER_NATIVE, &proved)
        || !idioms_authorized(&a.term, laws, &proved)
        || !idioms_authorized(&b.term, laws, &proved)
    {
        return false;
    }
    let (sa, aa) = normalized(a, laws);
    let (sb, ab) = normalized(b, laws);
    canonical_text(&sa, &aa) == canonical_text(&sb, &ab)
}

/// Every sequence operator of the term has its idiom law. The CFG-level
/// obligations were established by `lift` and are replayed by
/// [`verify_lift_replay`].
fn idioms_authorized(seq: &Seq, laws: &LawSet, proved: &BTreeSet<String>) -> bool {
    let (key, inner) = match seq {
        Seq::Input(_) => return true,
        Seq::Map(_, inner) => (law::SEQ_MAP, inner),
        Seq::Filter(_, inner) => (law::SEQ_FILTER, inner),
        Seq::FoldAdd(_, inner) => (law::SEQ_FOLD_ADD, inner),
        Seq::Any(inner) => (law::SEQ_ANY, inner),
        Seq::All(inner) => (law::SEQ_ALL, inner),
    };
    laws.permits(key, proved) && idioms_authorized(inner, laws, proved)
}

fn all_obligations() -> BTreeSet<String> {
    law::core_requirements()
        .into_iter()
        .flat_map(|(_, obligations)| obligations)
        .map(str::to_owned)
        .collect()
}
