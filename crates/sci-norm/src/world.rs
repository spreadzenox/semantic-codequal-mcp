//! Symbolic memory versions (`VER`) and opaque effects (`OPAQUE`).
//!
//! The analysis isolates every instruction that may have an effect beyond a
//! frame-local read, records what it may read and write, and renews the version
//! of every root it may touch. Versions are drawn from one monotone epoch
//! counter, so two different events never share a version, even when they sit
//! at the same depth of two divergent branches. Joins with divergent versions
//! receive a fresh identifier per `(block, root)`; loop headers receive a
//! symbolic per-iteration entry version and every version minted inside a loop
//! is widened to a fresh unknown version on the edges that leave it.
//!
//! Immutable scalars (exact `int`, `bool`, `float`, `complex`, `str`, `bytes`,
//! `None`) are never roots, so no event can invalidate them.

use sci_ir::{
    BlockId, CfgEdge, EffectMask, FlowKind, FunctionIr, InstId, Instruction, Knowledge, ValueId,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Memory {
    Ver {
        root: ValueId,
        epoch: u64,
    },
    Opaque {
        site: InstId,
        nonce: u64,
        reads: Vec<ValueId>,
        writes: Vec<ValueId>,
        effects: EffectMask,
    },
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WorldState {
    /// Mutable parameters, the environment root, published, returned, stored
    /// or captured objects, and everything transitively reachable from them.
    pub escaped_roots: BTreeSet<ValueId>,
    /// Version of every tracked root at the normal function exit.
    pub epochs: BTreeMap<ValueId, u64>,
    /// Fresh epoch for each (join block, root) with divergent predecessors.
    pub phi_versions: BTreeMap<(BlockId, ValueId), u64>,
    /// One `Memory::Opaque` per potential-effect instruction, in reverse
    /// postorder of the CFG.
    pub opaque_events: Vec<Memory>,
    /// Values that leave the function: returned, raised, yielded or stored
    /// into a namespace or an object.
    pub observables: BTreeSet<ValueId>,
    /// The root that stands for globals, closure cells, builtins and any heap
    /// reachable only through them (the value of the initial `mem.state`).
    pub env_root: Option<ValueId>,
    /// Every tracked root: the environment, mutable parameters and allocations.
    pub roots: BTreeSet<ValueId>,
    /// Roots each object-valued SSA value may refer to.
    pub points_to: BTreeMap<ValueId, BTreeSet<ValueId>>,
    /// `Memory::Ver` read by each memory-reading instruction, before it runs.
    pub reads: BTreeMap<InstId, Vec<Memory>>,
    /// Unknown versions minted where a per-iteration version leaves its loop.
    pub widened: BTreeSet<u64>,
    /// Last epoch drawn from the monotone counter.
    pub epoch: u64,
}

const IMMUTABLE: [&str; 8] = [
    "builtins.int",
    "builtins.bool",
    "builtins.float",
    "builtins.complex",
    "builtins.str",
    "builtins.bytes",
    "builtins.NoneType",
    "builtins.ellipsis",
];

const NAMESPACE_LOADS: [&str; 6] = [
    "py.load_global",
    "py.load_global_or_builtin",
    "py.load_builtin",
    "py.load_cell",
    "py.load_unbound_cell",
    "py.load_namespace_fallback",
];

const NAMESPACE_STORES: [&str; 5] = [
    "py.store_global",
    "py.store_cell",
    "py.store_class",
    "py.exception.clear_binding",
    "py.delete_name",
];

const CLOSURES: [&str; 4] = [
    "py.function.define",
    "py.async_function.define",
    "py.class.define",
    "py.generator_expression",
];

/// Reachable control flow, dominators and natural loops of one function.
pub(crate) struct Cfg {
    pub entry: BlockId,
    /// Reachable blocks in reverse postorder.
    pub rpo: Vec<BlockId>,
    pub index: BTreeMap<BlockId, usize>,
    pub succs: BTreeMap<BlockId, Vec<(u32, BlockId)>>,
    pub preds: BTreeMap<BlockId, Vec<(u32, BlockId)>>,
    pub idom: BTreeMap<BlockId, BlockId>,
    /// Natural loop of each header: the header and every block that reaches a
    /// back edge without passing through it.
    pub loops: BTreeMap<BlockId, BTreeSet<BlockId>>,
}

impl Cfg {
    pub fn new(f: &FunctionIr) -> Self {
        let mut succs = BTreeMap::<BlockId, Vec<(u32, BlockId)>>::new();
        for edge in &f.cfg {
            if let Some(to) = edge.to {
                succs.entry(edge.from).or_default().push((edge.id, to));
            }
        }
        let mut postorder = Vec::new();
        let mut visited = BTreeSet::new();
        let mut work = vec![(f.entry, false)];
        while let Some((block, closing)) = work.pop() {
            if closing {
                postorder.push(block);
                continue;
            }
            if !visited.insert(block) {
                continue;
            }
            work.push((block, true));
            for &(_, next) in succs.get(&block).into_iter().flatten().rev() {
                if !visited.contains(&next) {
                    work.push((next, false));
                }
            }
        }
        let rpo: Vec<_> = postorder.into_iter().rev().collect();
        let index: BTreeMap<_, _> = rpo.iter().enumerate().map(|(i, &b)| (b, i)).collect();
        succs.retain(|block, _| index.contains_key(block));
        let mut preds = BTreeMap::<BlockId, Vec<(u32, BlockId)>>::new();
        for (&from, targets) in &succs {
            for &(edge, to) in targets {
                preds.entry(to).or_default().push((edge, from));
            }
        }
        let mut idom = BTreeMap::new();
        idom.insert(f.entry, f.entry);
        let mut changed = true;
        while changed {
            changed = false;
            for &block in rpo.iter().skip(1) {
                let mut new: Option<BlockId> = None;
                for &(_, pred) in preds.get(&block).into_iter().flatten() {
                    if !idom.contains_key(&pred) {
                        continue;
                    }
                    new = Some(match new {
                        None => pred,
                        Some(current) => {
                            let (mut a, mut b) = (pred, current);
                            while a != b {
                                while index[&a] > index[&b] {
                                    a = idom[&a];
                                }
                                while index[&b] > index[&a] {
                                    b = idom[&b];
                                }
                            }
                            a
                        }
                    });
                }
                if let Some(new) = new {
                    if idom.insert(block, new) != Some(new) {
                        changed = true;
                    }
                }
            }
        }
        let mut cfg = Self {
            entry: f.entry,
            rpo,
            index,
            succs,
            preds,
            idom,
            loops: BTreeMap::new(),
        };
        let mut loops = BTreeMap::<BlockId, BTreeSet<BlockId>>::new();
        for &block in &cfg.rpo {
            for &(_, header) in cfg.succs.get(&block).into_iter().flatten() {
                if cfg.dominates(header, block) {
                    let body = loops
                        .entry(header)
                        .or_insert_with(|| BTreeSet::from([header]));
                    let mut work = vec![block];
                    while let Some(next) = work.pop() {
                        if body.insert(next) {
                            work.extend(cfg.preds.get(&next).into_iter().flatten().map(|p| p.1));
                        }
                    }
                }
            }
        }
        cfg.loops = loops;
        cfg
    }

    pub fn reachable(&self, block: BlockId) -> bool {
        self.index.contains_key(&block)
    }

    pub fn dominates(&self, a: BlockId, b: BlockId) -> bool {
        if !self.reachable(a) || !self.reachable(b) {
            return false;
        }
        let mut current = b;
        loop {
            if current == a {
                return true;
            }
            let parent = self.idom[&current];
            if parent == current {
                return false;
            }
            current = parent;
        }
    }

    /// Dominator-tree path from the entry to `block`, inclusive.
    pub fn dominator_path(&self, block: BlockId) -> Vec<BlockId> {
        let mut path = vec![block];
        let mut current = block;
        while let Some(&parent) = self.idom.get(&current) {
            if parent == current {
                break;
            }
            path.push(parent);
            current = parent;
        }
        path.reverse();
        path
    }
}

/// True when the value is an exact immutable builtin scalar.
pub(crate) fn immutable_scalar(f: &FunctionIr, value: ValueId) -> bool {
    f.values.get(value as usize).is_some_and(|facts| {
        matches!(&facts.types, Knowledge::Exact(types)
            if !types.open && !types.atoms.is_empty()
                && types.atoms.iter().all(|atom| IMMUTABLE.contains(&atom.as_str())))
    })
}

/// Arguments of an instruction without its trailing memory token.
pub(crate) fn data_args(inst: &Instruction) -> &[ValueId] {
    if inst.effects.may & (EffectMask::READ | EffectMask::WRITE) != 0 && !inst.args.is_empty() {
        &inst.args[..inst.args.len() - 1]
    } else {
        &inst.args
    }
}

/// Results of an instruction without its trailing memory token.
pub(crate) fn data_results(inst: &Instruction) -> &[ValueId] {
    if inst.effects.may & EffectMask::WRITE != 0 && !inst.results.is_empty() {
        &inst.results[..inst.results.len() - 1]
    } else {
        &inst.results
    }
}

fn reads_memory(inst: &Instruction) -> bool {
    inst.effects.may & (EffectMask::READ | EffectMask::WRITE) != 0
}

fn pure_scalar_op(f: &FunctionIr, inst: &Instruction) -> bool {
    (inst.opcode.starts_with("py.operator.")
        || matches!(
            inst.opcode.as_str(),
            "py.not_operator" | "py.comparison_operator" | "py.truth"
        ))
        && !data_args(inst).is_empty()
        && data_args(inst).iter().all(|&arg| immutable_scalar(f, arg))
}

/// An instruction with a possible effect beyond a read, raise or allocation.
fn is_event(f: &FunctionIr, inst: &Instruction) -> bool {
    inst.effects.may & !(EffectMask::READ | EffectMask::RAISE | EffectMask::ALLOC) != 0
        && !pure_scalar_op(f, inst)
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Site {
    Event(InstId),
    Alloc(InstId),
    Phi(BlockId, ValueId),
    Widen(BlockId, BlockId, ValueId),
    Exit(ValueId),
}

#[derive(Default)]
struct Minter {
    next: u64,
    ids: BTreeMap<Site, u64>,
    /// Block in which each version was minted.
    origin: BTreeMap<u64, BlockId>,
}

impl Minter {
    fn mint(&mut self, site: Site, block: Option<BlockId>) -> u64 {
        if let Some(&id) = self.ids.get(&site) {
            return id;
        }
        self.next += 1;
        let id = self.next;
        self.ids.insert(site, id);
        if let Some(block) = block {
            self.origin.insert(id, block);
        }
        id
    }
}

type Versions = BTreeMap<ValueId, u64>;

struct Analysis<'f> {
    f: &'f FunctionIr,
    cfg: Cfg,
    env: Option<ValueId>,
    mem_tokens: BTreeSet<ValueId>,
    points_to: BTreeMap<ValueId, BTreeSet<ValueId>>,
    roots: BTreeSet<ValueId>,
    escaped: BTreeSet<ValueId>,
    minter: Minter,
}

impl<'f> Analysis<'f> {
    fn new(f: &'f FunctionIr) -> Self {
        let cfg = Cfg::new(f);
        let insts = || f.blocks.iter().flat_map(|block| &block.insts);
        let env = insts()
            .find(|inst| inst.opcode == "mem.state")
            .and_then(|inst| inst.results.first().copied());
        let mut mem_tokens: BTreeSet<ValueId> = env.into_iter().collect();
        for inst in insts() {
            for mutation in &inst.mutations {
                mem_tokens.insert(mutation.after);
            }
        }
        loop {
            let before = mem_tokens.len();
            for inst in insts().filter(|inst| inst.opcode == "phi") {
                if inst
                    .phi_inputs
                    .iter()
                    .any(|input| mem_tokens.contains(&input.value))
                {
                    mem_tokens.extend(inst.results.iter().copied());
                }
            }
            if mem_tokens.len() == before {
                break;
            }
        }
        let mut analysis = Self {
            f,
            cfg,
            env,
            mem_tokens,
            points_to: BTreeMap::new(),
            roots: env.into_iter().collect(),
            escaped: env.into_iter().collect(),
            minter: Minter::default(),
        };
        analysis.points_to_and_escape();
        analysis
    }

    fn pts(&self, value: ValueId) -> BTreeSet<ValueId> {
        self.points_to.get(&value).cloned().unwrap_or_default()
    }

    fn pts_of(&self, values: &[ValueId]) -> BTreeSet<ValueId> {
        values.iter().flat_map(|&value| self.pts(value)).collect()
    }

    fn object(&self, value: ValueId) -> bool {
        !self.mem_tokens.contains(&value) && !immutable_scalar(self.f, value)
    }

    fn uncertain(&self, inst: &Instruction) -> bool {
        if !is_event(self.f, inst) {
            return false;
        }
        let known_bits =
            EffectMask::READ | EffectMask::WRITE | EffectMask::RAISE | EffectMask::ALLOC;
        if inst.effects.may & !known_bits != 0 {
            return true;
        }
        if NAMESPACE_STORES.contains(&inst.opcode.as_str()) {
            return false;
        }
        inst.mutations.is_empty()
            || inst.mutations.iter().any(|mutation| {
                let targets = self.pts(mutation.target);
                targets.is_empty() || self.env.is_some_and(|env| targets.contains(&env))
            })
    }

    fn points_to_and_escape(&mut self) {
        let f = self.f;
        let insts: Vec<&Instruction> = f.blocks.iter().flat_map(|block| &block.insts).collect();
        for &param in &f.params {
            if self.object(param) {
                self.points_to.entry(param).or_default().insert(param);
                self.roots.insert(param);
                self.escaped.insert(param);
            }
        }
        for inst in &insts {
            if let Some(allocation) = &inst.allocation {
                self.points_to
                    .entry(allocation.object)
                    .or_default()
                    .insert(allocation.object);
                self.roots.insert(allocation.object);
            }
        }
        let closures = insts
            .iter()
            .any(|inst| CLOSURES.contains(&inst.opcode.as_str()));
        let mut contents = BTreeMap::<ValueId, BTreeSet<ValueId>>::new();
        loop {
            let snapshot = (self.points_to.clone(), contents.clone());
            for inst in &insts {
                let add = |this: &mut Self, value: ValueId, roots: BTreeSet<ValueId>| {
                    if this.object(value) && !roots.is_empty() {
                        this.points_to.entry(value).or_default().extend(roots);
                    }
                };
                match inst.opcode.as_str() {
                    "phi" => {
                        let roots: BTreeSet<_> = inst
                            .phi_inputs
                            .iter()
                            .flat_map(|input| self.pts(input.value))
                            .collect();
                        for &result in &inst.results {
                            add(self, result, roots.clone());
                        }
                    }
                    "py.bind_local"
                    | "py.load_local_checked"
                    | "py.store_global"
                    | "py.store_cell"
                    | "py.store_class" => {
                        let roots = inst.args.first().map(|&v| self.pts(v)).unwrap_or_default();
                        if let Some(&result) = data_results(inst).first() {
                            add(self, result, roots);
                        }
                    }
                    opcode if NAMESPACE_LOADS.contains(&opcode) => {
                        for &result in data_results(inst) {
                            add(self, result, self.env.into_iter().collect());
                        }
                    }
                    _ if self.uncertain(inst) => {
                        let mut roots = self.pts_of(data_args(inst));
                        roots.extend(self.env);
                        for &result in data_results(inst) {
                            if inst.allocation.as_ref().map(|a| a.object) != Some(result) {
                                add(self, result, roots.clone());
                            }
                        }
                    }
                    _ => {}
                }
                let stored: Option<(ValueId, &[ValueId])> = match inst.opcode.as_str() {
                    "py.comprehension.insert" => {
                        data_args(inst).split_first().map(|(c, v)| (*c, v))
                    }
                    opcode if opcode.starts_with("py.literal.") => inst
                        .allocation
                        .as_ref()
                        .map(|allocation| (allocation.object, data_args(inst))),
                    _ => None,
                };
                if let Some((container, values)) = stored {
                    let inner = self.pts_of(values);
                    for root in self.pts(container) {
                        contents
                            .entry(root)
                            .or_default()
                            .extend(inner.iter().copied());
                    }
                }
            }
            for alias in &f.aliases {
                if matches!(alias.fact, Knowledge::Exact(sci_ir::AliasKind::Disjoint)) {
                    continue;
                }
                let joined: BTreeSet<_> = self
                    .pts(alias.left)
                    .union(&self.pts(alias.right))
                    .copied()
                    .collect();
                for value in [alias.left, alias.right] {
                    if self.object(value) && !joined.is_empty() {
                        self.points_to
                            .entry(value)
                            .or_default()
                            .extend(joined.iter().copied());
                    }
                }
            }
            if (self.points_to.clone(), contents.clone()) == snapshot {
                break;
            }
        }
        let mut published = BTreeSet::new();
        for inst in &insts {
            let args = data_args(inst);
            match inst.opcode.as_str() {
                "py.return"
                | "py.raise"
                | "py.yield"
                | "py.yield_from"
                | "py.function.define"
                | "py.async_function.define"
                | "py.class.define" => published.extend(args.iter().copied()),
                opcode if NAMESPACE_STORES.contains(&opcode) => {
                    published.extend(args.iter().copied())
                }
                _ if self.uncertain(inst) => published.extend(args.iter().copied()),
                "py.bind_local" if closures => published.extend(inst.results.iter().copied()),
                _ => {}
            }
        }
        for value in published {
            let roots = self.pts(value);
            self.escaped.extend(roots);
        }
        loop {
            let before = self.escaped.len();
            let reachable: Vec<_> = self
                .escaped
                .iter()
                .flat_map(|root| contents.get(root).into_iter().flatten().copied())
                .collect();
            self.escaped.extend(reachable);
            if self.escaped.len() == before {
                break;
            }
        }
    }

    fn read_set(&self, inst: &Instruction, state: &Versions) -> BTreeSet<ValueId> {
        let mut roots = self.pts_of(data_args(inst));
        if self.uncertain(inst) {
            roots.extend(self.escaped.iter().copied());
        }
        if NAMESPACE_LOADS.contains(&inst.opcode.as_str()) {
            roots.extend(self.env);
        }
        if inst.opcode == "py.load_local_checked" {
            roots.clear();
        }
        roots.retain(|root| state.contains_key(root));
        roots
    }

    fn write_set(&self, inst: &Instruction, state: &Versions) -> BTreeSet<ValueId> {
        let mut roots = if self.uncertain(inst) {
            let mut roots: BTreeSet<_> = self.escaped.iter().copied().collect();
            roots.extend(self.pts_of(data_args(inst)));
            roots
        } else if NAMESPACE_STORES.contains(&inst.opcode.as_str()) {
            self.env.into_iter().collect()
        } else {
            inst.mutations
                .iter()
                .flat_map(|mutation| self.pts(mutation.target))
                .collect()
        };
        roots.retain(|root| state.contains_key(root));
        roots
    }

    fn nonce(&self, block: BlockId, position: usize, site: InstId) -> u64 {
        let mut hasher = blake3::Hasher::new_derive_key("sci-norm world opaque nonce v1");
        hasher.update(&self.f.id.to_le_bytes());
        hasher.update(&site.to_le_bytes());
        for step in self.cfg.dominator_path(block) {
            hasher.update(&step.to_le_bytes());
        }
        hasher.update(&(position as u64).to_le_bytes());
        let bytes = hasher.finalize();
        u64::from_le_bytes(bytes.as_bytes()[..8].try_into().expect("eight bytes"))
    }

    fn transfer(
        &mut self,
        block: BlockId,
        state: &mut Versions,
        mut record: Option<&mut WorldState>,
    ) {
        let f = self.f;
        let Some(code) = f.blocks.iter().find(|b| b.id == block) else {
            return;
        };
        for (position, inst) in code.insts.iter().enumerate() {
            let event = is_event(f, inst);
            if reads_memory(inst) || event {
                let reads = self.read_set(inst, state);
                if let Some(world) = record.as_deref_mut() {
                    world.reads.insert(
                        inst.id,
                        reads
                            .iter()
                            .map(|&root| Memory::Ver {
                                root,
                                epoch: state[&root],
                            })
                            .collect(),
                    );
                }
                if event {
                    let writes = self.write_set(inst, state);
                    let epoch = self.minter.mint(Site::Event(inst.id), Some(block));
                    for &root in &writes {
                        state.insert(root, epoch);
                    }
                    if let Some(world) = record.as_deref_mut() {
                        world.opaque_events.push(Memory::Opaque {
                            site: inst.id,
                            nonce: self.nonce(block, position, inst.id),
                            reads: reads.into_iter().collect(),
                            writes: writes.into_iter().collect(),
                            effects: inst.effects.clone(),
                        });
                    }
                }
            }
            if let Some(allocation) = &inst.allocation {
                let epoch = self.minter.mint(Site::Alloc(inst.id), Some(block));
                state.insert(allocation.object, epoch);
            }
        }
    }

    /// Replace per-iteration versions of loops left by the edge with fresh unknowns.
    fn leave_loops(&mut self, from: BlockId, to: BlockId, state: &mut Versions) {
        let left: Vec<_> = self
            .cfg
            .loops
            .iter()
            .filter(|(_, body)| body.contains(&from) && !body.contains(&to))
            .map(|(&header, body)| (header, body.clone()))
            .collect();
        for (header, body) in left {
            for (&root, version) in state.iter_mut() {
                let minted_inside = self
                    .minter
                    .origin
                    .get(version)
                    .is_some_and(|block| body.contains(block));
                if minted_inside {
                    *version = self.minter.mint(Site::Widen(header, to, root), Some(to));
                }
            }
        }
    }

    fn incoming(&mut self, block: BlockId, outs: &BTreeMap<BlockId, Versions>) -> Vec<Versions> {
        let preds = self.cfg.preds.get(&block).cloned().unwrap_or_default();
        let mut states = Vec::new();
        for (_, pred) in preds {
            if let Some(out) = outs.get(&pred) {
                let mut state = out.clone();
                self.leave_loops(pred, block, &mut state);
                states.push(state);
            }
        }
        states
    }

    fn join(&mut self, block: BlockId, states: &[Versions]) -> Versions {
        let keys: BTreeSet<ValueId> = states.iter().flat_map(|s| s.keys().copied()).collect();
        let mut joined = Versions::new();
        for root in keys {
            let versions: BTreeSet<_> = states.iter().map(|s| s.get(&root).copied()).collect();
            let version = match versions.iter().next() {
                Some(Some(version)) if versions.len() == 1 => *version,
                _ => self.minter.mint(Site::Phi(block, root), Some(block)),
            };
            joined.insert(root, version);
        }
        joined
    }

    fn run(mut self) -> WorldState {
        let f = self.f;
        // Assign event and allocation epochs in program order first.
        for &block in &self.cfg.rpo.clone() {
            if let Some(code) = f.blocks.iter().find(|b| b.id == block) {
                for inst in &code.insts {
                    if is_event(f, inst) {
                        self.minter.mint(Site::Event(inst.id), Some(block));
                    }
                    if inst.allocation.is_some() {
                        self.minter.mint(Site::Alloc(inst.id), Some(block));
                    }
                }
            }
        }
        let initial: Versions = self.escaped.iter().map(|&root| (root, 0)).collect();
        let mut ins = BTreeMap::<BlockId, Versions>::new();
        let mut outs = BTreeMap::<BlockId, Versions>::new();
        let rpo = self.cfg.rpo.clone();
        let limit = 8 * rpo.len() + 16;
        for _ in 0..limit {
            let mut changed = false;
            for &block in &rpo {
                let mut states = self.incoming(block, &outs);
                if block == self.cfg.entry {
                    states.push(initial.clone());
                }
                if states.is_empty() {
                    continue;
                }
                let state_in = self.join(block, &states);
                let mut state = state_in.clone();
                self.transfer(block, &mut state, None);
                if ins.get(&block) != Some(&state_in) {
                    ins.insert(block, state_in);
                    changed = true;
                }
                if outs.get(&block) != Some(&state) {
                    outs.insert(block, state);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let mut world = WorldState {
            env_root: self.env,
            roots: self.roots.clone(),
            escaped_roots: self.escaped.clone(),
            points_to: self.points_to.clone(),
            ..WorldState::default()
        };
        for &block in &rpo {
            let Some(state_in) = ins.get(&block).cloned() else {
                continue;
            };
            for (&root, &version) in &state_in {
                if self.minter.ids.get(&Site::Phi(block, root)) == Some(&version) {
                    world.phi_versions.insert((block, root), version);
                }
            }
            let mut state = state_in;
            self.transfer(block, &mut state, Some(&mut world));
        }
        let exits: Vec<Versions> = f
            .cfg
            .iter()
            .filter(|edge| edge.kind == FlowKind::Return && edge.to.is_none())
            .filter_map(|edge| outs.get(&edge.from).cloned())
            .collect();
        let roots: BTreeSet<ValueId> = exits.iter().flat_map(|s| s.keys().copied()).collect();
        for root in roots {
            let versions: BTreeSet<_> = exits.iter().map(|s| s.get(&root).copied()).collect();
            let version = match versions.iter().next() {
                Some(Some(version)) if versions.len() == 1 => *version,
                _ => self.minter.mint(Site::Exit(root), None),
            };
            world.epochs.insert(root, version);
        }
        world.widened = self
            .minter
            .ids
            .iter()
            .filter(|(site, _)| matches!(site, Site::Widen(..)))
            .map(|(_, &id)| id)
            .collect();
        for inst in f.blocks.iter().flat_map(|block| &block.insts) {
            let args = data_args(inst);
            match inst.opcode.as_str() {
                "py.return" | "py.raise" | "py.yield" | "py.yield_from" => {
                    world.observables.extend(args.iter().copied())
                }
                opcode if NAMESPACE_STORES.contains(&opcode) => {
                    world.observables.extend(args.first().copied())
                }
                "py.setattr" | "py.setitem" => world.observables.extend(args.last().copied()),
                _ => {}
            }
        }
        world.epoch = self.minter.next;
        world
    }
}

/// Build the symbolic memory model of one function.
pub fn analyze_world(f: &FunctionIr) -> WorldState {
    Analysis::new(f).run()
}

fn event(world: &WorldState, site: InstId) -> Option<&Memory> {
    world
        .opaque_events
        .iter()
        .find(|event| matches!(event, Memory::Opaque { site: s, .. } if *s == site))
}

/// Two memory reads observe the same version of every root they read.
/// Opaque events are never equated, so two opaque calls never fuse.
pub fn reads_same_version(world: &WorldState, a: InstId, b: InstId) -> bool {
    if event(world, a).is_some() || event(world, b).is_some() {
        return false;
    }
    match (world.reads.get(&a), world.reads.get(&b)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

fn read_roots(world: &WorldState, inst: InstId) -> BTreeSet<ValueId> {
    world
        .reads
        .get(&inst)
        .into_iter()
        .flatten()
        .filter_map(|memory| match memory {
            Memory::Ver { root, .. } => Some(*root),
            Memory::Opaque { .. } => None,
        })
        .collect()
}

/// Two instructions may swap places without changing any observable trace.
pub fn may_reorder_across(world: &WorldState, a: InstId, b: InstId) -> bool {
    if a == b {
        return true;
    }
    let ordered = EffectMask::IO
        | EffectMask::EXTERNAL_CALL
        | EffectMask::DYNAMIC
        | EffectMask::NONDETERMINISTIC
        | EffectMask::SUSPEND
        | EffectMask::DIVERGE;
    let footprint = |site| match event(world, site) {
        Some(Memory::Opaque {
            reads,
            writes,
            effects,
            ..
        }) => Some((
            reads.iter().copied().collect::<BTreeSet<_>>(),
            writes.iter().copied().collect::<BTreeSet<_>>(),
            effects.clone(),
        )),
        _ => None,
    };
    let (ea, eb) = (footprint(a), footprint(b));
    for (_, _, effects) in [&ea, &eb].into_iter().flatten() {
        if effects.may & ordered != 0 {
            return false;
        }
    }
    if let (Some((_, _, x)), Some((_, _, y))) = (&ea, &eb) {
        if x.may & y.may & EffectMask::RAISE != 0 {
            return false;
        }
    }
    let reads_a = ea
        .as_ref()
        .map_or_else(|| read_roots(world, a), |e| e.0.clone());
    let reads_b = eb
        .as_ref()
        .map_or_else(|| read_roots(world, b), |e| e.0.clone());
    let writes_a = ea.map(|e| e.1).unwrap_or_default();
    let writes_b = eb.map(|e| e.1).unwrap_or_default();
    writes_a.is_disjoint(&reads_b)
        && writes_a.is_disjoint(&writes_b)
        && writes_b.is_disjoint(&reads_a)
}

/// Opaque event sites the value may depend on, through data operands, phi
/// inputs, memory tokens and writes to the roots it may point to. Sites in
/// `excused` (law-authorized evidence) are skipped together with their memory
/// operands; the walk stops at values in `stop` (region live-ins).
pub fn opaque_sites_reaching(
    f: &FunctionIr,
    world: &WorldState,
    value: ValueId,
    excused: &BTreeSet<InstId>,
    stop: &BTreeSet<ValueId>,
) -> BTreeSet<InstId> {
    let mut def = BTreeMap::new();
    for inst in f.blocks.iter().flat_map(|block| &block.insts) {
        for &result in &inst.results {
            def.insert(result, inst);
        }
    }
    let sites: BTreeMap<InstId, BTreeSet<ValueId>> = world
        .opaque_events
        .iter()
        .filter_map(|event| match event {
            Memory::Opaque { site, writes, .. } => Some((*site, writes.iter().copied().collect())),
            Memory::Ver { .. } => None,
        })
        .collect();
    let mut found = BTreeSet::new();
    let mut seen_values = BTreeSet::new();
    let mut seen_insts = BTreeSet::new();
    let mut work = vec![value];
    while let Some(current) = work.pop() {
        if stop.contains(&current) || !seen_values.insert(current) {
            continue;
        }
        if let Some(roots) = world.points_to.get(&current) {
            for (&site, writes) in &sites {
                if !writes.is_disjoint(roots) && seen_insts.insert(site) {
                    if let Some(inst) = f
                        .blocks
                        .iter()
                        .flat_map(|block| &block.insts)
                        .find(|inst| inst.id == site)
                    {
                        if !excused.contains(&site) {
                            found.insert(site);
                            work.extend(inst.args.iter().copied());
                        } else {
                            work.extend(data_args(inst).iter().copied());
                        }
                    }
                }
            }
        }
        let Some(inst) = def.get(&current) else {
            continue;
        };
        seen_insts.insert(inst.id);
        if excused.contains(&inst.id) {
            work.extend(data_args(inst).iter().copied());
        } else {
            if sites.contains_key(&inst.id) {
                found.insert(inst.id);
            }
            work.extend(inst.args.iter().copied());
        }
        work.extend(inst.phi_inputs.iter().map(|input| input.value));
    }
    found
}

/// The value depends on the state produced by some opaque event.
pub fn value_depends_on_opaque(f: &FunctionIr, world: &WorldState, value: ValueId) -> bool {
    !opaque_sites_reaching(f, world, value, &BTreeSet::new(), &BTreeSet::new()).is_empty()
}

/// Any observable output (returned, raised, yielded or stored value, or the
/// final state of an escaped root) depends on opaque state. When this holds,
/// no global equivalence proof of the function may be emitted.
pub fn has_observable_opaque_dependency(f: &FunctionIr, world: &WorldState) -> bool {
    let escaped_write = world.opaque_events.iter().any(|event| {
        matches!(event, Memory::Opaque { writes, .. }
            if writes.iter().any(|root| world.escaped_roots.contains(root)))
    });
    escaped_write
        || world
            .observables
            .iter()
            .any(|&value| value_depends_on_opaque(f, world, value))
}

/// No opaque event occurs in any of the blocks.
pub fn is_pure_region(f: &FunctionIr, world: &WorldState, blocks: &[BlockId]) -> bool {
    let sites: BTreeSet<InstId> = world
        .opaque_events
        .iter()
        .filter_map(|event| match event {
            Memory::Opaque { site, .. } => Some(*site),
            Memory::Ver { .. } => None,
        })
        .collect();
    f.blocks
        .iter()
        .filter(|block| blocks.contains(&block.id))
        .flat_map(|block| &block.insts)
        .all(|inst| !sites.contains(&inst.id))
}

/// Exceptional or cleanup edges that a region may not leave through.
pub(crate) fn handled_exception(edge: &CfgEdge) -> bool {
    match edge.kind {
        FlowKind::Exception | FlowKind::Raise => edge.to.is_some(),
        FlowKind::Finally => true,
        _ => false,
    }
}
