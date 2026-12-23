//! `OPAQUE + VER` symbolic evaluation of one whole function into an
//! [`OutcomeTree`].
//!
//! An unknown call, attribute access, mutation, dispatching operator or
//! raise does not make a function unmodelable. Every instruction for which
//! the world analysis records a `Memory::Opaque` event becomes one ordered,
//! path-guarded [`OpaqueStep`]. A step reads the current version of every
//! root it may read, renews the version of every root it may write (one new
//! `VER` node per root and step, so the versions before and after a mutation
//! always differ) and appends itself to the ordered event trace. Its results
//! are fresh symbolic outputs: an opaque instruction is never assumed pure.
//!
//! Values are gated SSA terms. Pure instructions (literals, local bindings,
//! scalar operators that the world analysis proves cannot dispatch) become
//! typed expressions, memory reads become reads at an explicit version and
//! joins become gated phis whose arms carry the incoming path condition.
//! Divergent memory versions or traces at a join receive a fresh `VER` phi
//! node keyed by the join block, never the larger predecessor counter.
//!
//! Each explicit exit is one leaf, `Ret` or `Raise`, guarded by its path
//! condition. The leaves form an `Ite` decision list in reverse postorder.
//! The path conditions of explicit exits are mutually exclusive. Implicit
//! exception propagation stays attached to the step (or read) that may
//! raise: the tree describes the outcome when no such propagation happens,
//! and every propagating site is listed in the model.
//!
//! Without loop summaries (`+world`) any cycle is an abstention. With loop
//! summaries (`combined`) each outermost natural loop is folded into one
//! opaque summary step: its live-ins are read, every root written or
//! allocated inside it is widened to a fresh version on exit, its values
//! become `LoopOut` terms keyed by the loop entry state, and each exit edge
//! is guarded by an opaque `LoopExit` condition. A replayed É13 lift
//! replaces the loop result (or the fresh list content) by its canonical
//! sequence term.
use super::*;
use sci_ir::{BlockId, EffectMask, InstId, Knowledge};
use serde::Serialize;

pub type NodeId = u32;

/// Explicit exits (tree leaves) allowed per function.
pub const MAX_PATHS: usize = 64;
pub const MAX_BLOCKS: usize = 256;
pub const MAX_VALUES: usize = 1024;

const DIGEST_KEY: &str = "sci-verify outcome-tree v1";

/// Builtins whose call can read or rewrite the frame or evaluate source.
const REFLECTIVE: [&str; 6] = ["exec", "eval", "locals", "vars", "globals", "compile"];

const SUSPENDING: [&str; 10] = [
    "py.yield",
    "py.yield_from",
    "py.await",
    "py.aiter",
    "py.async_iter.available",
    "py.async_iter.next",
    "py.with.aenter",
    "py.with.aexit",
    "py.with.aexit_method",
    "py.generator.body",
];

const LOADS: [&str; 6] = [
    "py.load_global",
    "py.load_global_or_builtin",
    "py.load_builtin",
    "py.load_cell",
    "py.load_unbound_cell",
    "py.load_namespace_fallback",
];

/// One hash-consed symbolic term. Children always precede their parent in
/// the arena, so the arena is a topological order.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum SymExpr {
    True,
    False,
    Param {
        index: u32,
    },
    /// Literal with its exact builtin type when known.
    Lit {
        ty: String,
        text: String,
    },
    Name {
        text: String,
    },
    Unbound,
    /// Deterministic instruction that cannot write memory.
    Op {
        opcode: String,
        args: Vec<NodeId>,
    },
    /// Memory read at explicit root versions.
    Read {
        opcode: String,
        name: Option<String>,
        args: Vec<NodeId>,
        versions: Vec<NodeId>,
    },
    /// Fresh object.
    Alloc {
        site: InstId,
        kind: String,
        args: Vec<NodeId>,
    },
    /// The `index`-th data result of an opaque step.
    StepOut {
        step: u32,
        index: u32,
    },
    /// Exception currently being handled at an instruction.
    Exception {
        site: InstId,
    },
    /// Gated join: `(incoming path condition, value)` per edge.
    Phi {
        block: BlockId,
        arms: Vec<(NodeId, NodeId)>,
    },
    /// Replayed É13 sequence term with its canonical digest.
    Seq {
        digest: String,
        input: NodeId,
        entry: NodeId,
    },
    /// Value of an SSA definition inside a summarized loop, after the loop.
    LoopOut {
        header: BlockId,
        value: ValueId,
        entry: NodeId,
    },
    /// Loop entry state: live-ins, root versions and event trace.
    LoopEntry {
        header: BlockId,
        inputs: Vec<NodeId>,
        versions: Vec<NodeId>,
        trace: NodeId,
    },
    // Conditions.
    Test(NodeId),
    Not(NodeId),
    And(NodeId, NodeId),
    Or(Vec<NodeId>),
    /// The instruction (or block, when it has none) raised.
    Raised {
        block: BlockId,
        site: Option<InstId>,
    },
    LoopExit {
        header: BlockId,
        edge: u32,
        entry: NodeId,
    },
    // VER: versions of roots.
    VerInit {
        root: ValueId,
    },
    VerAlloc {
        site: InstId,
        root: ValueId,
    },
    VerStep {
        step: u32,
        root: ValueId,
        prev: Option<NodeId>,
    },
    VerPhi {
        block: BlockId,
        root: ValueId,
        arms: Vec<(NodeId, Option<NodeId>)>,
    },
    VerSeq {
        root: ValueId,
        digest: String,
        prev: Option<NodeId>,
    },
    // Ordered event trace.
    TraceInit,
    TraceStep {
        step: u32,
        prev: NodeId,
    },
    TracePhi {
        block: BlockId,
        arms: Vec<(NodeId, NodeId)>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Propagation {
    /// No exceptional edge leaves the step.
    None,
    /// The exception leaves the function with the effects so far.
    Propagates,
    /// The exception is handled; `Raised` guards the handler edge.
    Handled,
}

/// One opaque instruction (or a folded loop) with its reads, writes,
/// effects and exceptional edge. Never merged with another step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OpaqueStep {
    pub index: u32,
    pub site: InstId,
    pub nonce: u64,
    pub opcode: String,
    /// Path condition under which the step executes.
    pub guard: NodeId,
    pub args: Vec<NodeId>,
    pub reads: Vec<(ValueId, NodeId)>,
    /// Renewed version per written root.
    pub writes: Vec<(ValueId, NodeId)>,
    pub effects: EffectMask,
    pub trace: NodeId,
    pub exception: Propagation,
    /// Loop summary: header and folded world events.
    pub summary: Option<(BlockId, Vec<InstId>)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum OutcomeTree {
    Ret {
        value: NodeId,
        effects: NodeId,
        escaped_versions: Vec<(ValueId, NodeId)>,
    },
    Raise {
        exc: NodeId,
        effects: NodeId,
        escaped_versions: Vec<(ValueId, NodeId)>,
    },
    Ite {
        cond: NodeId,
        then_branch: Box<OutcomeTree>,
        else_branch: Box<OutcomeTree>,
    },
}

impl OutcomeTree {
    pub fn paths(&self) -> usize {
        match self {
            Self::Ite {
                then_branch,
                else_branch,
                ..
            } => then_branch.paths() + else_branch.paths(),
            _ => 1,
        }
    }

    fn leaves<'a>(&'a self, out: &mut Vec<&'a OutcomeTree>) {
        match self {
            Self::Ite {
                then_branch,
                else_branch,
                ..
            } => {
                then_branch.leaves(out);
                else_branch.leaves(out);
            }
            leaf => out.push(leaf),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OutcomeModel {
    pub arena: Vec<SymExpr>,
    pub steps: Vec<OpaqueStep>,
    pub tree: OutcomeTree,
    /// Exit instruction of each leaf, in leaf order.
    pub exits: Vec<InstId>,
    /// Non-step sites (reads, loads) whose exception may propagate.
    pub implicit_raises: Vec<InstId>,
    pub loops: Vec<BlockId>,
    pub lifted: usize,
    #[serde(skip)]
    pub digest: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Abstention {
    Parse,
    Reflection,
    Generator,
    Loop,
    Control,
    PathBudget,
    BlockBudget,
    ValueBudget,
    Ssa,
}

impl Abstention {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Parse => "partial-parse",
            Self::Reflection => "exec-eval-locals",
            Self::Generator => "async-await-yield",
            Self::Loop => "unlifted-loop",
            Self::Control => "unsupported-control",
            Self::PathBudget => "budget-paths",
            Self::BlockBudget => "budget-blocks",
            Self::ValueBudget => "budget-values",
            Self::Ssa => "ssa-order",
        }
    }
}

fn data_args(inst: &Instruction) -> &[ValueId] {
    if inst.effects.may & (EffectMask::READ | EffectMask::WRITE) != 0 && !inst.args.is_empty() {
        &inst.args[..inst.args.len() - 1]
    } else {
        &inst.args
    }
}

fn data_results(inst: &Instruction) -> &[ValueId] {
    if inst.effects.may & EffectMask::WRITE != 0 && !inst.results.is_empty() {
        &inst.results[..inst.results.len() - 1]
    } else {
        &inst.results
    }
}

fn name_of(f: &FunctionIr, v: ValueId) -> Option<String> {
    let Knowledge::Exact(id) = f.values.get(v as usize)?.expr else {
        return None;
    };
    f.expressions.get(id as usize)?.literal.clone()
}

fn exact_type(f: &FunctionIr, v: ValueId) -> String {
    match f.values.get(v as usize).map(|value| &value.types) {
        Some(Knowledge::Exact(t)) if !t.open => t.atoms.join("|"),
        _ => String::new(),
    }
}

/// Reachable control flow: reverse postorder, dominators, natural loops.
pub(crate) struct Graph {
    pub rpo: Vec<BlockId>,
    pub index: BTreeMap<BlockId, usize>,
    pub preds: BTreeMap<BlockId, Vec<(u32, BlockId)>>,
    pub idom: BTreeMap<BlockId, BlockId>,
    pub loops: BTreeMap<BlockId, BTreeSet<BlockId>>,
}

impl Graph {
    pub fn new(f: &FunctionIr) -> Self {
        let mut succs = BTreeMap::<BlockId, Vec<(u32, BlockId)>>::new();
        for e in &f.cfg {
            if let Some(to) = e.to {
                succs.entry(e.from).or_default().push((e.id, to));
            }
        }
        let mut post = vec![];
        let mut seen = BTreeSet::new();
        let mut work = vec![(f.entry, false)];
        while let Some((b, done)) = work.pop() {
            if done {
                post.push(b);
                continue;
            }
            if !seen.insert(b) {
                continue;
            }
            work.push((b, true));
            for &(_, n) in succs.get(&b).into_iter().flatten().rev() {
                if !seen.contains(&n) {
                    work.push((n, false));
                }
            }
        }
        let rpo: Vec<_> = post.into_iter().rev().collect();
        let index: BTreeMap<_, _> = rpo.iter().enumerate().map(|(i, &b)| (b, i)).collect();
        let mut preds = BTreeMap::<BlockId, Vec<(u32, BlockId)>>::new();
        for (&from, targets) in &succs {
            if !index.contains_key(&from) {
                continue;
            }
            for &(e, to) in targets {
                preds.entry(to).or_default().push((e, from));
            }
        }
        let mut idom = BTreeMap::from([(f.entry, f.entry)]);
        let mut changed = true;
        while changed {
            changed = false;
            for &b in rpo.iter().skip(1) {
                let mut new: Option<BlockId> = None;
                for &(_, p) in preds.get(&b).into_iter().flatten() {
                    if !idom.contains_key(&p) {
                        continue;
                    }
                    new = Some(match new {
                        None => p,
                        Some(cur) => {
                            let (mut x, mut y) = (p, cur);
                            while x != y {
                                while index[&x] > index[&y] {
                                    x = idom[&x];
                                }
                                while index[&y] > index[&x] {
                                    y = idom[&y];
                                }
                            }
                            x
                        }
                    });
                }
                if let Some(n) = new {
                    if idom.insert(b, n) != Some(n) {
                        changed = true;
                    }
                }
            }
        }
        let mut g = Self {
            rpo,
            index,
            preds,
            idom,
            loops: BTreeMap::new(),
        };
        let mut loops = BTreeMap::<BlockId, BTreeSet<BlockId>>::new();
        for &b in &g.rpo {
            for &(_, h) in succs.get(&b).into_iter().flatten() {
                if g.dominates(h, b) {
                    let body = loops.entry(h).or_insert_with(|| BTreeSet::from([h]));
                    let mut work = vec![b];
                    while let Some(n) = work.pop() {
                        if body.insert(n) {
                            work.extend(g.preds.get(&n).into_iter().flatten().map(|p| p.1));
                        }
                    }
                }
            }
        }
        g.loops = loops;
        g
    }

    pub fn dominates(&self, a: BlockId, b: BlockId) -> bool {
        if !self.index.contains_key(&a) || !self.index.contains_key(&b) {
            return false;
        }
        let mut cur = b;
        loop {
            if cur == a {
                return true;
            }
            let parent = self.idom[&cur];
            if parent == cur {
                return false;
            }
            cur = parent;
        }
    }

    /// Outermost loop of every block inside a loop.
    fn outermost(&self) -> BTreeMap<BlockId, BlockId> {
        let mut owner = BTreeMap::new();
        for (&h, body) in &self.loops {
            let nested = self
                .loops
                .iter()
                .any(|(&o, other)| o != h && other.contains(&h) && other.len() >= body.len());
            if !nested {
                for &b in body {
                    owner.insert(b, h);
                }
            }
        }
        owner
    }
}

#[derive(Clone)]
struct Flow {
    pc: NodeId,
    roots: BTreeMap<ValueId, NodeId>,
    trace: NodeId,
}

struct Leaf {
    order: (usize, u32),
    cond: NodeId,
    site: InstId,
    tree: OutcomeTree,
}

struct Eval<'a> {
    f: &'a FunctionIr,
    w: &'a WorldState,
    arena: Vec<SymExpr>,
    interned: BTreeMap<SymExpr, NodeId>,
    vals: BTreeMap<ValueId, NodeId>,
    mem: BTreeSet<ValueId>,
    steps: Vec<OpaqueStep>,
    step_of_site: BTreeMap<InstId, usize>,
    events: BTreeMap<InstId, &'a Memory>,
    edges: BTreeMap<u32, (NodeId, Flow)>,
    leaves: Vec<Leaf>,
    implicit: BTreeSet<InstId>,
    loops: Vec<BlockId>,
    lifted: usize,
}

impl<'a> Eval<'a> {
    fn node(&mut self, e: SymExpr) -> NodeId {
        if let Some(&id) = self.interned.get(&e) {
            return id;
        }
        let id = self.arena.len() as NodeId;
        self.arena.push(e.clone());
        self.interned.insert(e, id);
        id
    }

    fn truth(&mut self) -> NodeId {
        self.node(SymExpr::True)
    }

    fn not(&mut self, a: NodeId) -> NodeId {
        match self.arena[a as usize] {
            SymExpr::Not(x) => x,
            SymExpr::True => self.node(SymExpr::False),
            SymExpr::False => self.truth(),
            _ => self.node(SymExpr::Not(a)),
        }
    }

    fn and(&mut self, a: NodeId, b: NodeId) -> NodeId {
        match (&self.arena[a as usize], &self.arena[b as usize]) {
            (SymExpr::True, _) => b,
            (_, SymExpr::True) => a,
            (SymExpr::False, _) | (_, SymExpr::False) => self.node(SymExpr::False),
            _ => self.node(SymExpr::And(a, b)),
        }
    }

    fn or(&mut self, conds: Vec<NodeId>) -> NodeId {
        let mut set: BTreeSet<NodeId> = conds
            .into_iter()
            .filter(|&c| self.arena[c as usize] != SymExpr::False)
            .collect();
        // Fold complementary pairs `p && c`, `p && !c` back to `p`.
        loop {
            let mut merged = None;
            'outer: for &x in &set {
                if let SymExpr::And(p, c) = self.arena[x as usize] {
                    for &y in &set {
                        if let SymExpr::And(q, d) = self.arena[y as usize] {
                            if p == q
                                && (self.arena[d as usize] == SymExpr::Not(c)
                                    || self.arena[c as usize] == SymExpr::Not(d))
                            {
                                merged = Some((x, y, p));
                                break 'outer;
                            }
                        }
                    }
                }
            }
            let Some((x, y, p)) = merged else { break };
            set.remove(&x);
            set.remove(&y);
            set.insert(p);
        }
        let truth = self.truth();
        if set.contains(&truth) {
            return truth;
        }
        match set.len() {
            0 => self.node(SymExpr::False),
            1 => *set.iter().next().expect("one condition"),
            _ => self.node(SymExpr::Or(set.into_iter().collect())),
        }
    }

    fn val(&self, v: ValueId) -> Result<NodeId, Abstention> {
        self.vals.get(&v).copied().ok_or(Abstention::Ssa)
    }

    fn args(&self, inst: &Instruction) -> Result<Vec<NodeId>, Abstention> {
        data_args(inst).iter().map(|&v| self.val(v)).collect()
    }

    fn join(&mut self, block: BlockId, incoming: Vec<(NodeId, Flow)>) -> Flow {
        if incoming.len() == 1 {
            let (cond, mut flow) = incoming.into_iter().next().expect("one edge");
            flow.pc = cond;
            return flow;
        }
        let pc = self.or(incoming.iter().map(|(c, _)| *c).collect());
        let keys: BTreeSet<ValueId> = incoming
            .iter()
            .flat_map(|(_, s)| s.roots.keys().copied())
            .collect();
        let mut roots = BTreeMap::new();
        for root in keys {
            let versions: BTreeSet<_> = incoming.iter().map(|(_, s)| s.roots.get(&root)).collect();
            let version = match versions.iter().next() {
                Some(Some(v)) if versions.len() == 1 => **v,
                _ => {
                    let arms = incoming
                        .iter()
                        .map(|(c, s)| (*c, s.roots.get(&root).copied()))
                        .collect();
                    self.node(SymExpr::VerPhi { block, root, arms })
                }
            };
            roots.insert(root, version);
        }
        let traces: BTreeSet<_> = incoming.iter().map(|(_, s)| s.trace).collect();
        let trace = if traces.len() == 1 {
            incoming[0].1.trace
        } else {
            let arms = incoming.iter().map(|(c, s)| (*c, s.trace)).collect();
            self.node(SymExpr::TracePhi { block, arms })
        };
        Flow { pc, roots, trace }
    }

    fn incoming(&self, g: &Graph, block: BlockId) -> Result<Vec<(NodeId, Flow)>, Abstention> {
        let mut out = vec![];
        for &(edge, from) in g.preds.get(&block).into_iter().flatten() {
            match self.edges.get(&edge) {
                Some((cond, flow)) => out.push((*cond, flow.clone())),
                // A reachable predecessor not yet evaluated: irreducible flow.
                None if g.index[&from] >= g.index[&block] => return Err(Abstention::Control),
                None => return Err(Abstention::Ssa),
            }
        }
        Ok(out)
    }

    fn versions(&self, flow: &Flow, roots: &[ValueId]) -> Vec<(ValueId, NodeId)> {
        roots
            .iter()
            .filter_map(|r| flow.roots.get(r).map(|&v| (*r, v)))
            .collect()
    }

    fn escaped(&self, flow: &Flow) -> Vec<(ValueId, NodeId)> {
        flow.roots
            .iter()
            .filter(|(r, _)| self.w.escaped_roots.contains(r))
            .map(|(&r, &v)| (r, v))
            .collect()
    }

    fn step(
        &mut self,
        inst: &Instruction,
        flow: &mut Flow,
        event: &Memory,
    ) -> Result<(), Abstention> {
        let Memory::Opaque {
            nonce,
            reads,
            writes,
            effects,
            ..
        } = event
        else {
            return Err(Abstention::Ssa);
        };
        let index = self.steps.len() as u32;
        let args = self.args(inst)?;
        let reads = self.versions(flow, reads);
        let mut renewed = vec![];
        for &root in writes {
            let prev = flow.roots.get(&root).copied();
            let v = self.node(SymExpr::VerStep {
                step: index,
                root,
                prev,
            });
            flow.roots.insert(root, v);
            renewed.push((root, v));
        }
        let trace = self.node(SymExpr::TraceStep {
            step: index,
            prev: flow.trace,
        });
        flow.trace = trace;
        for (k, &r) in data_results(inst).iter().enumerate() {
            let out = self.node(SymExpr::StepOut {
                step: index,
                index: k as u32,
            });
            self.vals.insert(r, out);
        }
        self.step_of_site.insert(inst.id, self.steps.len());
        self.steps.push(OpaqueStep {
            index,
            site: inst.id,
            nonce: *nonce,
            opcode: inst.opcode.clone(),
            guard: flow.pc,
            args,
            reads,
            writes: renewed,
            effects: effects.clone(),
            trace,
            exception: Propagation::None,
            summary: None,
        });
        Ok(())
    }

    fn instruction(
        &mut self,
        block: BlockId,
        inst: &Instruction,
        flow: &mut Flow,
        edges: &BTreeMap<u32, NodeId>,
    ) -> Result<(), Abstention> {
        if inst.opcode == "phi" {
            let Some(&result) = inst.results.first() else {
                return Ok(());
            };
            if self.mem.contains(&result) {
                return Ok(());
            }
            let mut arms = vec![];
            for p in &inst.phi_inputs {
                if let Some(&cond) = edges.get(&p.cfg_edge) {
                    arms.push((cond, self.val(p.value)?));
                }
            }
            let values: BTreeSet<_> = arms.iter().map(|a| a.1).collect();
            let node = match (values.len(), arms.first()) {
                (_, None) => return Err(Abstention::Ssa),
                (1, Some(&(_, v))) => v,
                _ => self.node(SymExpr::Phi { block, arms }),
            };
            self.vals.insert(result, node);
            return Ok(());
        }
        if let Some(event) = self.events.get(&inst.id).copied() {
            self.step(inst, flow, event)?;
        } else {
            let args = self.args(inst)?;
            let results = data_results(inst);
            let result = results.first().copied();
            let node = match inst.opcode.as_str() {
                "mem.state" => None,
                "py.unbound" => Some(self.node(SymExpr::Unbound)),
                "py.literal" | "py.none" => {
                    let r = result.ok_or(Abstention::Ssa)?;
                    let ty = if inst.opcode == "py.none" {
                        "builtins.NoneType".into()
                    } else {
                        exact_type(self.f, r)
                    };
                    let text = name_of(self.f, r).unwrap_or_else(|| "None".into());
                    Some(self.node(SymExpr::Lit { ty, text }))
                }
                "py.name" => {
                    let r = result.ok_or(Abstention::Ssa)?;
                    let text = name_of(self.f, r).unwrap_or_default();
                    Some(self.node(SymExpr::Name { text }))
                }
                "py.bind_local" | "py.load_local_checked" => args.first().copied(),
                "py.exception.current" => Some(self.node(SymExpr::Exception { site: inst.id })),
                _ if inst.allocation.is_some() => Some(self.node(SymExpr::Alloc {
                    site: inst.id,
                    kind: inst.opcode.clone(),
                    args,
                })),
                op if inst.effects.may & EffectMask::READ != 0 || LOADS.contains(&op) => {
                    let roots: Vec<ValueId> = self
                        .w
                        .reads
                        .get(&inst.id)
                        .into_iter()
                        .flatten()
                        .filter_map(|m| match m {
                            Memory::Ver { root, .. } => Some(*root),
                            _ => None,
                        })
                        .collect();
                    let versions = self
                        .versions(flow, &roots)
                        .into_iter()
                        .map(|x| x.1)
                        .collect();
                    let name = result.and_then(|r| name_of(self.f, r));
                    Some(self.node(SymExpr::Read {
                        opcode: op.into(),
                        name,
                        args,
                        versions,
                    }))
                }
                // Control markers and statements without a result.
                _ if results.is_empty() => None,
                op => Some(self.node(SymExpr::Op {
                    opcode: op.into(),
                    args,
                })),
            };
            if let Some(node) = node {
                for (k, &r) in results.iter().enumerate() {
                    let n = if k == 0 {
                        node
                    } else {
                        self.node(SymExpr::Op {
                            opcode: format!("{}#{k}", inst.opcode),
                            args: vec![node],
                        })
                    };
                    self.vals.insert(r, n);
                }
            }
        }
        if let Some(a) = &inst.allocation {
            let v = self.node(SymExpr::VerAlloc {
                site: inst.id,
                root: a.object,
            });
            flow.roots.insert(a.object, v);
        }
        Ok(())
    }

    fn raising_site(code: &sci_ir::Block) -> Option<InstId> {
        code.insts
            .iter()
            .rev()
            .find(|i| i.effects.may & EffectMask::RAISE != 0)
            .map(|i| i.id)
    }

    fn mark_raise(&mut self, site: Option<InstId>, handled: bool) {
        let Some(site) = site else { return };
        match self.step_of_site.get(&site) {
            Some(&s) => {
                let step = &mut self.steps[s];
                step.exception = match (step.exception, handled) {
                    (Propagation::Propagates, _) | (_, false) => Propagation::Propagates,
                    _ => Propagation::Handled,
                };
            }
            None if !handled => {
                self.implicit.insert(site);
            }
            None => {}
        }
    }

    /// The `Ret` or `Raise` leaf of an explicit exit edge.
    fn leaf(
        &mut self,
        code: &sci_ir::Block,
        kind: FlowKind,
        flow: &Flow,
    ) -> Result<(InstId, OutcomeTree), Abstention> {
        let opcode = if kind == FlowKind::Return {
            "py.return"
        } else {
            "py.raise"
        };
        let inst = code
            .insts
            .iter()
            .find(|i| i.opcode == opcode)
            .ok_or(Abstention::Control)?;
        let value = match inst.args.first() {
            Some(&v) => self.val(v)?,
            None if kind == FlowKind::Raise => self.node(SymExpr::Exception { site: inst.id }),
            None => self.node(SymExpr::Lit {
                ty: "builtins.NoneType".into(),
                text: "None".into(),
            }),
        };
        let escaped_versions = self.escaped(flow);
        let effects = flow.trace;
        Ok((
            inst.id,
            if kind == FlowKind::Return {
                OutcomeTree::Ret {
                    value,
                    effects,
                    escaped_versions,
                }
            } else {
                OutcomeTree::Raise {
                    exc: value,
                    effects,
                    escaped_versions,
                }
            },
        ))
    }

    fn exits(&mut self, g: &Graph, code: &sci_ir::Block, flow: &Flow) -> Result<(), Abstention> {
        let block = code.id;
        let out: Vec<_> = self.f.cfg.iter().filter(|e| e.from == block).collect();
        let site = Self::raising_site(code);
        let handled = out
            .iter()
            .any(|e| e.kind == FlowKind::Exception && e.to.is_some());
        let raised = self.node(SymExpr::Raised { block, site });
        let branch = code
            .insts
            .iter()
            .find(|i| i.opcode == "py.branch")
            .and_then(|i| i.args.first().copied());
        let pc = flow.pc;
        for e in out {
            let cond = match (e.kind, e.to) {
                (FlowKind::Return | FlowKind::Raise, None) => {
                    let (site, tree) = self.leaf(code, e.kind, flow)?;
                    self.leaves.push(Leaf {
                        order: (g.index[&block], e.id),
                        cond: pc,
                        site,
                        tree,
                    });
                    continue;
                }
                (FlowKind::Exception, None) => {
                    self.mark_raise(site, false);
                    continue;
                }
                (FlowKind::Exception, Some(_)) => {
                    self.mark_raise(site, true);
                    self.and(pc, raised)
                }
                (FlowKind::True | FlowKind::False, Some(_)) => {
                    let v = self.val(branch.ok_or(Abstention::Control)?)?;
                    let test = self.node(SymExpr::Test(v));
                    let c = if e.kind == FlowKind::True {
                        test
                    } else {
                        self.not(test)
                    };
                    self.and(pc, c)
                }
                (FlowKind::Normal | FlowKind::Finally, Some(_)) if handled => {
                    let n = self.not(raised);
                    self.and(pc, n)
                }
                // Explicit transfers through a cleanup or handler block.
                (
                    FlowKind::Normal | FlowKind::Finally | FlowKind::Return | FlowKind::Raise,
                    Some(_),
                ) => pc,
                _ => return Err(Abstention::Control),
            };
            self.edges.insert(e.id, (cond, flow.clone()));
        }
        Ok(())
    }

    fn block_of(&self, id: BlockId) -> Result<&'a sci_ir::Block, Abstention> {
        self.f
            .blocks
            .iter()
            .find(|b| b.id == id)
            .ok_or(Abstention::Control)
    }

    fn summarize(
        &mut self,
        g: &Graph,
        header: BlockId,
        body: &BTreeSet<BlockId>,
        lifts: &[Lift],
    ) -> Result<(), Abstention> {
        let mut incoming = vec![];
        for &(edge, from) in g.preds.get(&header).into_iter().flatten() {
            if body.contains(&from) {
                continue;
            }
            let (c, s) = self.edges.get(&edge).cloned().ok_or(Abstention::Ssa)?;
            incoming.push((c, s));
        }
        if incoming.is_empty() {
            return Err(Abstention::Ssa);
        }
        let mut flow = self.join(header, incoming);
        let codes: Vec<&sci_ir::Block> = body
            .iter()
            .map(|&b| self.block_of(b))
            .collect::<Result<_, _>>()?;
        let defined: BTreeSet<ValueId> = codes
            .iter()
            .flat_map(|c| &c.insts)
            .flat_map(|i| i.results.iter().copied())
            .collect();
        let mut live: BTreeSet<ValueId> = BTreeSet::new();
        for i in codes.iter().flat_map(|c| &c.insts) {
            let uses: Vec<ValueId> = if i.opcode == "phi" {
                i.phi_inputs.iter().map(|p| p.value).collect()
            } else {
                data_args(i).to_vec()
            };
            live.extend(
                uses.into_iter()
                    .filter(|v| !defined.contains(v) && !self.mem.contains(v)),
            );
        }
        let inputs = live
            .iter()
            .map(|&v| self.val(v))
            .collect::<Result<Vec<_>, _>>()?;
        let entry_versions = flow.roots.values().copied().collect();
        let entry = self.node(SymExpr::LoopEntry {
            header,
            inputs: inputs.clone(),
            versions: entry_versions,
            trace: flow.trace,
        });
        let insts: BTreeSet<InstId> = codes.iter().flat_map(|c| &c.insts).map(|i| i.id).collect();
        let mut reads = BTreeSet::new();
        let mut writes = BTreeSet::new();
        let mut sites = vec![];
        let mut effects = EffectMask::NONE;
        for e in &self.w.opaque_events {
            if let Memory::Opaque {
                site,
                reads: r,
                writes: wr,
                effects: eff,
                ..
            } = e
            {
                if insts.contains(site) {
                    sites.push(*site);
                    reads.extend(r.iter().copied());
                    writes.extend(wr.iter().copied());
                    effects = EffectMask {
                        must: effects.must,
                        may: effects.may | eff.may,
                    };
                }
            }
        }
        for i in codes.iter().flat_map(|c| &c.insts) {
            if let Some(a) = &i.allocation {
                writes.insert(a.object);
            }
        }
        let index = self.steps.len() as u32;
        let reads: Vec<ValueId> = reads.into_iter().collect();
        let reads = self.versions(&flow, &reads);
        // Lifts whose whole region lies in this loop and replayed.
        // A replayed lift of this very loop whose source is a live-in.
        let lift = lifts.iter().find(|l| {
            l.blocks.contains(&header)
                && l.blocks.iter().all(|b| body.contains(b))
                && live.contains(&sequence_input(&l.term))
                && (defined.contains(&l.live_out) || writes.contains(&l.live_out))
        });
        let seq = match lift {
            Some(l) => {
                let input = self.val(sequence_input(&l.term))?;
                let digest = blake3::Hash::from(sci_norm::canonical_seq_digest(l))
                    .to_hex()
                    .to_string();
                self.lifted += 1;
                Some((l.live_out, digest, input))
            }
            None => None,
        };
        let mut renewed = vec![];
        for root in writes {
            let prev = flow.roots.get(&root).copied();
            let v = match &seq {
                Some((out, digest, _)) if *out == root && !defined.contains(out) => {
                    self.node(SymExpr::VerSeq {
                        root,
                        digest: digest.clone(),
                        prev,
                    })
                }
                _ => self.node(SymExpr::VerStep {
                    step: index,
                    root,
                    prev,
                }),
            };
            flow.roots.insert(root, v);
            renewed.push((root, v));
        }
        let trace = self.node(SymExpr::TraceStep {
            step: index,
            prev: flow.trace,
        });
        flow.trace = trace;
        for &v in &defined {
            if self.mem.contains(&v) {
                continue;
            }
            let node = match &seq {
                Some((out, digest, input)) if *out == v => self.node(SymExpr::Seq {
                    digest: digest.clone(),
                    input: *input,
                    entry,
                }),
                _ => self.node(SymExpr::LoopOut {
                    header,
                    value: v,
                    entry,
                }),
            };
            self.vals.insert(v, node);
        }
        let mut hasher = blake3::Hasher::new_derive_key("sci-verify loop summary nonce v1");
        hasher.update(&self.f.id.to_le_bytes());
        hasher.update(&header.to_le_bytes());
        for s in &sites {
            hasher.update(&s.to_le_bytes());
        }
        let nonce = u64::from_le_bytes(
            hasher.finalize().as_bytes()[..8]
                .try_into()
                .expect("eight bytes"),
        );
        let site = codes
            .iter()
            .find(|c| c.id == header)
            .and_then(|c| c.insts.first())
            .map_or(u32::MAX, |i| i.id);
        self.step_of_site.insert(site, self.steps.len());
        self.steps.push(OpaqueStep {
            index,
            site,
            nonce,
            opcode: "loop.summary".into(),
            guard: flow.pc,
            args: inputs,
            reads,
            writes: renewed,
            effects,
            trace,
            exception: Propagation::None,
            summary: Some((header, sites)),
        });
        // Exits from the folded region, each guarded by an opaque condition.
        let pc = flow.pc;
        let leaving: Vec<sci_ir::CfgEdge> = self
            .f
            .cfg
            .iter()
            .filter(|e| body.contains(&e.from) && e.to.is_none_or(|t| !body.contains(&t)))
            .cloned()
            .collect();
        for e in leaving {
            let exit = self.node(SymExpr::LoopExit {
                header,
                edge: e.id,
                entry,
            });
            let cond = self.and(pc, exit);
            let code = *codes
                .iter()
                .find(|c| c.id == e.from)
                .ok_or(Abstention::Control)?;
            let step = &mut self.steps[index as usize];
            match (e.kind, e.to) {
                (FlowKind::Exception, None) => step.exception = Propagation::Propagates,
                (FlowKind::Return | FlowKind::Raise, None) => {
                    let (site, tree) = self.leaf(code, e.kind, &flow)?;
                    self.leaves.push(Leaf {
                        order: (g.index[&code.id], e.id),
                        cond,
                        site,
                        tree,
                    });
                }
                (kind, Some(_)) => {
                    if kind == FlowKind::Exception && step.exception == Propagation::None {
                        step.exception = Propagation::Handled;
                    }
                    self.edges.insert(e.id, (cond, flow.clone()));
                }
                _ => return Err(Abstention::Control),
            }
        }
        self.loops.push(header);
        Ok(())
    }
}

/// Reject constructs the evaluator does not model, before evaluation.
fn admit(f: &FunctionIr) -> Result<(), Abstention> {
    if f.blocks.len() > MAX_BLOCKS {
        return Err(Abstention::BlockBudget);
    }
    if f.values.len() > MAX_VALUES {
        return Err(Abstention::ValueBudget);
    }
    if f.unknowns
        .iter()
        .any(|u| u.kind == OriginKind::PartialParse)
    {
        return Err(Abstention::Parse);
    }
    if f.unknowns.iter().any(|u| u.kind == OriginKind::Eval) {
        return Err(Abstention::Reflection);
    }
    for i in instructions(f) {
        let op = i.opcode.as_str();
        if op == "py.syntax.unknown" {
            return Err(Abstention::Parse);
        }
        if SUSPENDING.contains(&op) || i.effects.must & EffectMask::SUSPEND != 0 {
            return Err(Abstention::Generator);
        }
        if op == "py.invalid_loop_transfer" {
            return Err(Abstention::Control);
        }
        if LOADS.contains(&op)
            && i.results
                .first()
                .and_then(|&r| name_of(f, r))
                .is_some_and(|n| REFLECTIVE.contains(&n.as_str()))
        {
            return Err(Abstention::Reflection);
        }
    }
    for e in &f.cfg {
        match (e.kind, e.to) {
            (FlowKind::Yield | FlowKind::Resume, _) => return Err(Abstention::Generator),
            (FlowKind::Normal | FlowKind::True | FlowKind::False | FlowKind::Finally, None) => {
                return Err(Abstention::Control)
            }
            _ => {}
        }
    }
    Ok(())
}

/// Memory tokens: the initial state, every mutation result and their phis.
fn memory_tokens(f: &FunctionIr) -> BTreeSet<ValueId> {
    let mut mem: BTreeSet<ValueId> = instructions(f)
        .filter(|i| i.opcode == "mem.state")
        .flat_map(|i| i.results.iter().copied())
        .collect();
    for i in instructions(f) {
        mem.extend(i.mutations.iter().map(|m| m.after));
    }
    loop {
        let n = mem.len();
        for i in instructions(f).filter(|i| i.opcode == "phi") {
            if i.phi_inputs.iter().any(|p| mem.contains(&p.value)) {
                mem.extend(i.results.iter().copied());
            }
        }
        if mem.len() == n {
            return mem;
        }
    }
}

/// Evaluate a whole function. `lifts` is `None` for the `+world` mode,
/// which abstains on every cycle, and the replayed lifts for `combined`.
pub fn evaluate_outcomes(
    f: &FunctionIr,
    w: &WorldState,
    lifts: Option<&[Lift]>,
) -> Result<OutcomeModel, Abstention> {
    admit(f)?;
    let g = Graph::new(f);
    if !g.loops.is_empty() && lifts.is_none() {
        return Err(Abstention::Loop);
    }
    let owner = g.outermost();
    let events = w
        .opaque_events
        .iter()
        .filter_map(|e| match e {
            Memory::Opaque { site, .. } => Some((*site, e)),
            _ => None,
        })
        .collect();
    let mut ev = Eval {
        f,
        w,
        arena: vec![],
        interned: BTreeMap::new(),
        vals: BTreeMap::new(),
        mem: memory_tokens(f),
        steps: vec![],
        step_of_site: BTreeMap::new(),
        events,
        edges: BTreeMap::new(),
        leaves: vec![],
        implicit: BTreeSet::new(),
        loops: vec![],
        lifted: 0,
    };
    for (k, &p) in f.params.iter().enumerate() {
        let n = ev.node(SymExpr::Param { index: k as u32 });
        ev.vals.insert(p, n);
    }
    let trace = ev.node(SymExpr::TraceInit);
    let pc = ev.truth();
    let mut roots = BTreeMap::new();
    for &root in &w.escaped_roots {
        let v = ev.node(SymExpr::VerInit { root });
        roots.insert(root, v);
    }
    let initial = Flow { pc, roots, trace };
    let mut done = BTreeSet::new();
    for &block in &g.rpo {
        if done.contains(&block) {
            continue;
        }
        if let Some(&h) = owner.get(&block) {
            if h != block {
                return Err(Abstention::Control);
            }
            let body = g.loops[&h].clone();
            ev.summarize(&g, h, &body, lifts.unwrap_or(&[]))?;
            done.extend(body);
            continue;
        }
        done.insert(block);
        let mut flow = if block == f.entry {
            if g.preds.get(&block).is_some_and(|p| !p.is_empty()) {
                return Err(Abstention::Control);
            }
            initial.clone()
        } else {
            let incoming = ev.incoming(&g, block)?;
            if incoming.is_empty() {
                return Err(Abstention::Ssa);
            }
            ev.join(block, incoming)
        };
        let conds: BTreeMap<u32, NodeId> = g
            .preds
            .get(&block)
            .into_iter()
            .flatten()
            .filter_map(|&(e, _)| ev.edges.get(&e).map(|(c, _)| (e, *c)))
            .collect();
        let code = ev.block_of(block)?;
        for inst in &code.insts {
            ev.instruction(block, inst, &mut flow, &conds)?;
        }
        ev.exits(&g, code, &flow)?;
    }
    if ev.leaves.is_empty() {
        return Err(Abstention::Control);
    }
    if ev.leaves.len() > MAX_PATHS {
        return Err(Abstention::PathBudget);
    }
    ev.leaves.sort_by_key(|l| (l.site, l.order));
    let exits: Vec<InstId> = ev.leaves.iter().map(|l| l.site).collect();
    let mut leaves = std::mem::take(&mut ev.leaves);
    let mut tree = leaves.pop().expect("one leaf").tree;
    while let Some(leaf) = leaves.pop() {
        tree = OutcomeTree::Ite {
            cond: leaf.cond,
            then_branch: Box::new(leaf.tree),
            else_branch: Box::new(tree),
        };
    }
    let mut model = OutcomeModel {
        arena: ev.arena,
        steps: ev.steps,
        tree,
        exits,
        implicit_raises: ev.implicit.into_iter().collect(),
        loops: ev.loops,
        lifted: ev.lifted,
        digest: String::new(),
    };
    model.digest = digest(&model);
    Ok(model)
}

/// Canonical BLAKE3 digest of the arena, steps, tree and exits.
pub fn digest(model: &OutcomeModel) -> String {
    let mut hasher = blake3::Hasher::new_derive_key(DIGEST_KEY);
    hasher.update(&serde_json::to_vec(model).expect("serializable outcome model"));
    hasher.finalize().to_hex().to_string()
}

fn children(e: &SymExpr) -> Vec<NodeId> {
    match e {
        SymExpr::Op { args, .. } | SymExpr::Alloc { args, .. } => args.clone(),
        SymExpr::Read { args, versions, .. } => args.iter().chain(versions).copied().collect(),
        SymExpr::Phi { arms, .. } | SymExpr::TracePhi { arms, .. } => {
            arms.iter().flat_map(|&(c, v)| [c, v]).collect()
        }
        SymExpr::VerPhi { arms, .. } => arms
            .iter()
            .flat_map(|&(c, v)| std::iter::once(c).chain(v))
            .collect(),
        SymExpr::Seq { input, entry, .. } => vec![*input, *entry],
        SymExpr::LoopOut { entry, .. } | SymExpr::LoopExit { entry, .. } => vec![*entry],
        SymExpr::LoopEntry {
            inputs,
            versions,
            trace,
            ..
        } => inputs
            .iter()
            .chain(versions)
            .chain(std::iter::once(trace))
            .copied()
            .collect(),
        SymExpr::Test(a) | SymExpr::Not(a) => vec![*a],
        SymExpr::And(a, b) => vec![*a, *b],
        SymExpr::Or(xs) => xs.clone(),
        SymExpr::VerStep { prev, .. } | SymExpr::VerSeq { prev, .. } => {
            prev.iter().copied().collect()
        }
        SymExpr::TraceStep { prev, .. } => vec![*prev],
        _ => vec![],
    }
}

/// Independent structural replay of a model against the IR and world:
/// digest, arena topology, versions, step order and world events, exits.
pub fn replay_outcome_tree(
    f: &FunctionIr,
    w: &WorldState,
    model: &OutcomeModel,
) -> Result<(), &'static str> {
    if digest(model) != model.digest {
        return Err("digest");
    }
    let n = model.arena.len() as NodeId;
    let mut seen = BTreeSet::new();
    for (id, e) in model.arena.iter().enumerate() {
        if !seen.insert(e) {
            return Err("arena-sharing");
        }
        if children(e).iter().any(|&c| c >= id as NodeId) {
            return Err("arena-order");
        }
        if let SymExpr::StepOut { step, .. }
        | SymExpr::VerStep { step, .. }
        | SymExpr::TraceStep { step, .. } = e
        {
            if *step as usize >= model.steps.len() {
                return Err("step-reference");
            }
        }
    }
    // Every world event is modeled by exactly one step, never merged.
    let mut covered = BTreeMap::new();
    let g = Graph::new(f);
    let position: BTreeMap<InstId, (usize, usize)> = f
        .blocks
        .iter()
        .filter_map(|b| g.index.get(&b.id).map(|&k| (b, k)))
        .flat_map(|(b, k)| b.insts.iter().enumerate().map(move |(p, i)| (i.id, (k, p))))
        .collect();
    let mut last = None;
    for (k, s) in model.steps.iter().enumerate() {
        if s.index as usize != k || s.guard >= n || s.trace >= n {
            return Err("step-index");
        }
        if s.writes.iter().any(|&(_, v)| v >= n) || s.args.iter().any(|&a| a >= n) {
            return Err("step-node");
        }
        match &s.summary {
            None => {
                let Some(Memory::Opaque {
                    nonce,
                    writes,
                    reads,
                    ..
                }) = w
                    .opaque_events
                    .iter()
                    .find(|e| matches!(e, Memory::Opaque { site, .. } if *site == s.site))
                else {
                    return Err("step-without-event");
                };
                if *nonce != s.nonce
                    || writes.as_slice() != s.writes.iter().map(|w| w.0).collect::<Vec<_>>()
                    || s.reads.iter().any(|r| !reads.contains(&r.0))
                {
                    return Err("step-event-mismatch");
                }
                if covered.insert(s.site, k).is_some() {
                    return Err("step-duplicate");
                }
                let here = position.get(&s.site).ok_or("step-unreachable")?;
                if last.is_some_and(|l| l > *here) {
                    return Err("step-order");
                }
                last = Some(*here);
            }
            Some((header, sites)) => {
                if !model.loops.contains(header) {
                    return Err("summary-loop");
                }
                for &site in sites {
                    if covered.insert(site, k).is_some() {
                        return Err("step-duplicate");
                    }
                }
                last = position.get(&s.site).copied().or(last);
            }
        }
        // A renewed version is always fresh and distinct from its predecessor.
        for &(root, v) in &s.writes {
            match &model.arena[v as usize] {
                SymExpr::VerStep {
                    step,
                    root: r,
                    prev,
                } if *step == s.index && *r == root => {
                    if prev.is_some_and(|p| p >= v) {
                        return Err("version-order");
                    }
                }
                SymExpr::VerSeq { root: r, .. } if *r == root && s.summary.is_some() => {}
                _ => return Err("version-shape"),
            }
        }
    }
    let modeled: BTreeSet<InstId> = covered.keys().copied().collect();
    let expected: BTreeSet<InstId> = w
        .opaque_events
        .iter()
        .filter_map(|e| match e {
            Memory::Opaque { site, .. } if position.contains_key(site) => Some(*site),
            _ => None,
        })
        .collect();
    if modeled != expected {
        return Err("world-events");
    }
    // Exactly the reachable explicit exits, once each.
    let mut leaves = vec![];
    model.tree.leaves(&mut leaves);
    if leaves.len() != model.exits.len() || leaves.len() > MAX_PATHS {
        return Err("leaves");
    }
    let mut exits: Vec<InstId> = vec![];
    for e in &f.cfg {
        if matches!(e.kind, FlowKind::Return | FlowKind::Raise)
            && e.to.is_none()
            && g.index.contains_key(&e.from)
        {
            let opcode = if e.kind == FlowKind::Return {
                "py.return"
            } else {
                "py.raise"
            };
            let block = f.blocks.iter().find(|b| b.id == e.from).ok_or("block")?;
            let inst = block
                .insts
                .iter()
                .find(|i| i.opcode == opcode)
                .ok_or("exit")?;
            exits.push(inst.id);
        }
    }
    exits.sort_unstable();
    let mut recorded = model.exits.clone();
    recorded.sort_unstable();
    if exits != recorded {
        return Err("exits");
    }
    for leaf in leaves {
        let (OutcomeTree::Ret {
            value: v,
            effects,
            escaped_versions,
        }
        | OutcomeTree::Raise {
            exc: v,
            effects,
            escaped_versions,
        }) = leaf
        else {
            return Err("leaf");
        };
        if *v >= n
            || *effects >= n
            || escaped_versions
                .iter()
                .any(|&(r, x)| x >= n || !w.escaped_roots.contains(&r))
        {
            return Err("leaf-node");
        }
    }
    Ok(())
}
