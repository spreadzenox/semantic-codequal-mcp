use crate::BLAST_VERSION;
use sci_ir::*;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;

pub const BLOCK_START: u8 = 1;
pub const BLOCK_END: u8 = 2;
pub const NEIGHBOR_LIMIT: usize = 256;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum OpcodeFamily {
    Literal,
    Bind,
    Load,
    Store,
    Arithmetic,
    Compare,
    Logic,
    Call,
    Control,
    Transfer,
    Suspend,
    Allocate,
    Access,
    Iterate,
    Phi,
    Memory,
    Other,
}

pub(crate) fn family(op: &str) -> OpcodeFamily {
    use OpcodeFamily::*;
    let op = op.strip_prefix("py.").unwrap_or(op);
    match op {
        "literal" | "none" | "unbound" | "name" | "const" => Literal,
        "bind_local" | "copy" => Bind,
        "phi" => Phi,
        "branch" | "jump" => Control,
        "return" | "raise" | "break" | "continue" => Transfer,
        "yield" | "yield_from" | "await" => Suspend,
        "truth" | "not_operator" | "operator.and" | "operator.or" => Logic,
        "operator.==" | "operator.!=" | "operator.<" | "operator.<=" | "operator.>"
        | "operator.>=" | "operator.is" | "operator.in" | "compare" => Compare,
        "attribute" | "subscript" => Access,
        _ if op.starts_with("load") => Load,
        _ if op.starts_with("store") || op.starts_with("delete") => Store,
        _ if op.starts_with("operator.") || op.starts_with("inplace.") => Arithmetic,
        _ if op.starts_with("call") || op.starts_with("decorator.") => Call,
        _ if op.starts_with("iter") || op.starts_with("aiter") => Iterate,
        _ if op.starts_with("literal.") || op.starts_with("comprehension") => Allocate,
        _ if op.starts_with("mem.") => Memory,
        _ if op.ends_with(".pending") => Transfer,
        _ => Other,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum OperandClass {
    Parameter,
    Literal,
    Local,
    Memory,
    Phi,
}

impl Serialize for OperandClass {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(*self as u8)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Operation {
    pub inst: InstId,
    pub span: Span,
    pub block: BlockId,
    pub opcode: String,
    pub family: OpcodeFamily,
    pub operands: Vec<OperandClass>,
    pub depth: u16,
    pub boundaries: u8,
    pub wl1: Option<[u8; 32]>,
    pub wl2: Option<[u8; 32]>,
}

impl Operation {
    pub(crate) fn real_span(&self) -> Option<&Span> {
        (self.span.start < self.span.end && self.family != OpcodeFamily::Phi).then_some(&self.span)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FunctionStream {
    pub version: u32,
    pub function: FnId,
    pub operations: Vec<Operation>,
    pub wl_neighbor_overflow: Vec<InstId>,
    motifs: Vec<[Option<Arc<Motif>>; 2]>,
}

#[derive(Debug, Eq, PartialEq)]
enum Witness {
    Label(Vec<u8>),
    Neighbors(Arc<Motif>, Vec<(ArcLabel, Arc<Motif>)>),
}

#[derive(Debug, Eq, PartialEq)]
struct Motif {
    hash: [u8; 32],
    witness: Witness,
}

type ArcLabel = (bool, Dependence, Option<u32>);

fn bytes(item: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(item).expect("serializable BLAST record")
}

pub(crate) fn key(item: &impl Serialize) -> [u8; 32] {
    *blake3::hash(&bytes(&(BLAST_VERSION, item))).as_bytes()
}

pub(crate) struct View<'a> {
    pub ir: &'a FunctionIr,
    pub stream: FunctionStream,
    pub insts: Vec<&'a Instruction>,
    pub ordinals: BTreeMap<InstId, usize>,
    pub definitions: BTreeMap<ValueId, usize>,
    pub values: BTreeMap<ValueId, &'a Value>,
    pub expressions: BTreeMap<ExprId, &'a SymbolicExpr>,
}

impl<'a> View<'a> {
    pub fn new(ir: &'a FunctionIr) -> Self {
        let values: BTreeMap<_, _> = ir.values.iter().map(|value| (value.id, value)).collect();
        let expressions = ir.expressions.iter().map(|expr| (expr.id, expr)).collect();
        let mut classes: BTreeMap<_, _> = ir
            .params
            .iter()
            .map(|id| (*id, OperandClass::Parameter))
            .collect();
        for inst in ir.blocks.iter().flat_map(|block| &block.insts) {
            for id in &inst.results {
                let class = if inst.mutations.iter().any(|mutation| mutation.after == *id) {
                    OperandClass::Memory
                } else {
                    match family(&inst.opcode) {
                        OpcodeFamily::Literal => OperandClass::Literal,
                        OpcodeFamily::Memory => OperandClass::Memory,
                        OpcodeFamily::Phi => OperandClass::Phi,
                        _ => OperandClass::Local,
                    }
                };
                classes.insert(*id, class);
            }
        }
        let (blocks, depth) = block_order(ir);
        let mut insts = Vec::new();
        let mut operations = Vec::new();
        for block in blocks {
            for (index, inst) in block.insts.iter().enumerate() {
                let operands = inst
                    .args
                    .iter()
                    .chain(inst.phi_inputs.iter().map(|phi| &phi.value))
                    .map(|value| classes.get(value).copied().unwrap_or(OperandClass::Local))
                    .collect();
                let boundaries = (u8::from(index == 0) * BLOCK_START)
                    | (u8::from(index + 1 == block.insts.len()) * BLOCK_END);
                operations.push(Operation {
                    inst: inst.id,
                    span: inst.span.clone(),
                    block: block.id,
                    opcode: inst.opcode.clone(),
                    family: family(&inst.opcode),
                    operands,
                    depth: depth.get(&block.id).copied().unwrap_or(0),
                    boundaries,
                    wl1: None,
                    wl2: None,
                });
                insts.push(inst);
            }
        }
        let ordinals = insts
            .iter()
            .enumerate()
            .map(|(index, inst)| (inst.id, index))
            .collect();
        let definitions = insts
            .iter()
            .enumerate()
            .flat_map(|(index, inst)| inst.results.iter().map(move |id| (*id, index)))
            .collect();
        let mut view = Self {
            ir,
            stream: FunctionStream {
                version: BLAST_VERSION,
                function: ir.id,
                operations,
                wl_neighbor_overflow: Vec::new(),
                motifs: Vec::new(),
            },
            insts,
            ordinals,
            definitions,
            values,
            expressions,
        };
        view.build_motifs();
        view
    }

    /// Profile the operations at the given stream ordinals.
    pub fn profile(&self, range: Range<usize>) -> crate::Profile {
        crate::Profile::of_instructions(
            self.ir,
            self.insts.get(range).unwrap_or_default().iter().copied(),
        )
    }

    pub fn literal(&self, value: ValueId) -> Option<&'a SymbolicExpr> {
        let Knowledge::Exact(id) = self.values.get(&value)?.expr else {
            return None;
        };
        self.expressions
            .get(&id)
            .copied()
            .filter(|expr| expr.args.is_empty() && expr.literal.is_some())
    }

    pub fn closed_type(&self, value: ValueId) -> Option<Vec<&'a str>> {
        match &self.values.get(&value)?.types {
            Knowledge::Exact(types) if !types.open && !types.atoms.is_empty() => {
                let mut atoms: Vec<_> = types.atoms.iter().map(String::as_str).collect();
                atoms.sort_unstable();
                Some(atoms)
            }
            _ => None,
        }
    }

    pub fn verified_motif(&self, left: usize, other: &Self, right: usize, round: usize) -> bool {
        self.stream.motifs[left][round]
            .as_ref()
            .zip(other.stream.motifs[right][round].as_ref())
            .is_some_and(|(a, b)| a.hash == b.hash && a.witness == b.witness)
    }

    fn build_motifs(&mut self) {
        let mut labels: Vec<_> = self
            .insts
            .iter()
            .map(|inst| {
                let types: Vec<_> = inst
                    .args
                    .iter()
                    .chain(inst.phi_inputs.iter().map(|phi| &phi.value))
                    .chain(&inst.results)
                    .map(|id| {
                        self.values
                            .get(id)
                            .and_then(|value| value.types.value())
                            .map(|types| (types.open, types.atoms.iter().collect::<BTreeSet<_>>()))
                    })
                    .collect();
                let label = bytes(&(
                    &inst.opcode,
                    inst.args.len(),
                    inst.phi_inputs.len(),
                    types,
                    &inst.effects,
                ));
                Some(Arc::new(Motif {
                    hash: key(&label),
                    witness: Witness::Label(label),
                }))
            })
            .collect();
        let mut ports = BTreeMap::<_, Vec<_>>::new();
        for edge in &self.ir.dfg {
            if let Some(&from) = self.definitions.get(&edge.value) {
                ports
                    .entry((self.insts[from].id, edge.user))
                    .or_default()
                    .push(edge.operand);
            }
        }
        let mut neighbors = vec![Vec::new(); self.insts.len()];
        for edge in &self.ir.pdg {
            let (Some(&from), Some(&to)) =
                (self.ordinals.get(&edge.from), self.ordinals.get(&edge.to))
            else {
                continue;
            };
            let ports = if edge.kind == Dependence::Data {
                ports
                    .get(&(edge.from, edge.to))
                    .map(Vec::as_slice)
                    .unwrap_or_default()
            } else {
                &[]
            };
            for port in ports
                .iter()
                .copied()
                .map(Some)
                .chain(ports.is_empty().then_some(None))
            {
                if neighbors[from].len() <= NEIGHBOR_LIMIT {
                    neighbors[from].push(((true, edge.kind, port), to));
                }
                if neighbors[to].len() <= NEIGHBOR_LIMIT {
                    neighbors[to].push(((false, edge.kind, port), from));
                }
            }
        }
        self.stream.motifs = vec![[None, None]; labels.len()];
        for round in 0..2 {
            labels = neighbors
                .iter()
                .enumerate()
                .map(|(index, neighbors)| {
                    if neighbors.len() > NEIGHBOR_LIMIT {
                        return None;
                    }
                    let center = labels[index].as_ref()?;
                    let mut adjacent = neighbors
                        .iter()
                        .map(|(edge, other)| Some((*edge, Arc::clone(labels[*other].as_ref()?))))
                        .collect::<Option<Vec<_>>>()?;
                    adjacent.sort_unstable_by_key(|(edge, other)| (*edge, other.hash));
                    let parts: Vec<_> = adjacent
                        .iter()
                        .map(|(edge, other)| (*edge, other.hash))
                        .collect();
                    Some(Arc::new(Motif {
                        hash: key(&(round, center.hash, parts)),
                        witness: Witness::Neighbors(Arc::clone(center), adjacent),
                    }))
                })
                .collect();
            for (stored, label) in self.stream.motifs.iter_mut().zip(&labels) {
                stored[round] = label.clone();
            }
        }
        for (index, op) in self.stream.operations.iter_mut().enumerate() {
            op.wl1 = self.stream.motifs[index][0]
                .as_ref()
                .map(|motif| motif.hash);
            op.wl2 = self.stream.motifs[index][1]
                .as_ref()
                .map(|motif| motif.hash);
            if neighbors[index].len() > NEIGHBOR_LIMIT {
                self.stream.wl_neighbor_overflow.push(op.inst);
            }
        }
    }
}

/// Reverse postorder preserves lowering order across split blocks and uses
/// source anchors to order sibling branches. The per-block list breaks ties
/// between operations lowered from a common source node.
fn block_order(ir: &FunctionIr) -> (Vec<&Block>, BTreeMap<BlockId, u16>) {
    let blocks: BTreeMap<_, _> = ir.blocks.iter().map(|block| (block.id, block)).collect();
    let mut successors = BTreeMap::<_, Vec<_>>::new();
    for edge in &ir.cfg {
        successors.entry(edge.from).or_default().push(edge);
    }
    let anchor = |id| {
        blocks.get(&id).and_then(|block| {
            block
                .insts
                .iter()
                .filter(|inst| inst.opcode != "phi")
                .map(|inst| (inst.span.start, inst.span.end))
                .min()
        })
    };
    for edges in successors.values_mut() {
        edges.sort_by_key(|edge| {
            (
                edge.to.and_then(anchor).unwrap_or((u64::MAX, u64::MAX)),
                edge.kind,
                edge.to,
            )
        });
    }
    let mut order = Vec::new();
    let mut seen = BTreeSet::new();
    let mut pending = vec![(ir.entry, false)];
    while let Some((id, exit)) = pending.pop() {
        if exit {
            order.push(id);
        } else if seen.insert(id) {
            pending.push((id, true));
            pending.extend(
                successors
                    .get(&id)
                    .into_iter()
                    .flatten()
                    .filter_map(|edge| edge.to.map(|to| (to, false))),
            );
        }
    }
    order.reverse();
    let depth = control_depth(ir, &order, &successors);
    let mut unreachable: Vec<_> = blocks
        .keys()
        .copied()
        .filter(|id| !seen.contains(id))
        .collect();
    unreachable.sort_by_key(|id| (anchor(*id), *id));
    order.extend(unreachable);
    (
        order
            .into_iter()
            .filter_map(|id| blocks.get(&id).copied())
            .collect(),
        depth,
    )
}

// Immediate postdominators on the reverse CFG give the reconvergence point
// of each conditional. Exceptional splits do not introduce lexical depth.
fn control_depth(
    ir: &FunctionIr,
    order: &[BlockId],
    successors: &BTreeMap<BlockId, Vec<&CfgEdge>>,
) -> BTreeMap<BlockId, u16> {
    let mut reverse = BTreeMap::<_, Vec<_>>::new();
    for edge in &ir.cfg {
        reverse.entry(edge.to).or_default().push(Some(edge.from));
    }
    for id in order {
        if !successors.contains_key(id) {
            reverse.entry(None).or_default().push(Some(*id));
        }
    }
    let mut rpo = Vec::new();
    let mut seen = BTreeSet::new();
    let mut stack = vec![(None, false)];
    while let Some((id, done)) = stack.pop() {
        if done {
            rpo.push(id);
        } else if seen.insert(id) {
            stack.push((id, true));
            stack.extend(
                reverse
                    .get(&id)
                    .into_iter()
                    .flatten()
                    .map(|&parent| (parent, false)),
            );
        }
    }
    rpo.reverse();
    let rank: BTreeMap<_, _> = rpo
        .iter()
        .enumerate()
        .map(|(rank, &id)| (id, rank))
        .collect();
    let mut parent = BTreeMap::from([(None, None)]);
    loop {
        let mut changed = false;
        for &id in rpo.iter().skip(1) {
            let next = id.and_then(|id| successors.get(&id));
            let join = next
                .into_iter()
                .flatten()
                .map(|edge| edge.to)
                .chain(next.is_none().then_some(None))
                .filter(|to| parent.contains_key(to))
                .reduce(|mut a, mut b| {
                    while a != b {
                        if rank[&a] > rank[&b] {
                            a = parent[&a];
                        } else {
                            b = parent[&b];
                        }
                    }
                    a
                });
            if let Some(join) = join {
                changed |= parent.insert(id, join) != Some(join);
            }
        }
        if !changed {
            break;
        }
    }
    let mut depth = BTreeMap::<_, u16>::new();
    for (&from, edges) in successors {
        let stop = parent.get(&Some(from)).copied().flatten();
        let mut visited = BTreeSet::new();
        let mut pending: Vec<_> = edges
            .iter()
            .filter(|edge| matches!(edge.kind, FlowKind::True | FlowKind::False))
            .filter_map(|edge| edge.to)
            .collect();
        while let Some(id) = pending.pop() {
            if Some(id) == stop || id == from || !visited.insert(id) {
                continue;
            }
            let count = depth.entry(id).or_default();
            *count = count.saturating_add(1);
            pending.extend(
                successors
                    .get(&id)
                    .into_iter()
                    .flatten()
                    .filter_map(|edge| edge.to),
            );
        }
    }
    depth
}

pub(crate) fn project_span(ops: &[Operation], range: Range<usize>) -> Option<Span> {
    let mut spans = ops[range].iter().filter_map(Operation::real_span);
    let mut envelope = spans.next()?.clone();
    for span in spans {
        envelope.start = envelope.start.min(span.start);
        envelope.end = envelope.end.max(span.end);
    }
    Some(envelope)
}

pub(crate) fn overlaps(a: &Span, b: &Span) -> bool {
    a.file == b.file && a.start < b.end && b.start < a.end
}

/// Same ordinal space as the affine traceback, including synthetic operations.
pub fn ordered_instructions(ir: &FunctionIr) -> Vec<&Instruction> {
    block_order(ir)
        .0
        .into_iter()
        .flat_map(|b| &b.insts)
        .collect()
}
