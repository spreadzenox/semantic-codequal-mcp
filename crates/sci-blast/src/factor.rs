use crate::align::{Alignment, Pair, Step};
use crate::stream::{overlaps, View};
use sci_ir::*;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ops::Range;

const LIVE_BUDGET: usize = 200_000;
const INTERFACE_LIMIT: usize = 32;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ExitKind {
    Normal,
    True,
    False,
    Return,
    Raise,
    Yield,
    Break,
    Continue,
    Finally,
    Resume,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exit {
    pub edge: Option<Id>,
    pub from: Option<InstId>,
    pub to: Option<InstId>,
    pub kind: ExitKind,
    pub pending_transfer: Option<ExitKind>,
    pub guard: Option<ConstraintId>,
    pub live_out: Vec<ValueId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Boundary {
    pub live_in: Vec<ValueId>,
    pub exits: Vec<Exit>,
    pub entries: Vec<Option<InstId>>,
    pub effects: EffectMask,
    pub aliases: Vec<Alias>,
    pub liveness_complete: bool,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Ineligibility {
    Overlap,
    InvalidBoundary,
    MultipleEntries,
    MultipleExits,
    NonLocalExit,
    Finally,
    ExternalMutation,
    MayAlias,
    OpaqueCall,
    UnknownCompatibility,
    ImplicitCapture,
    IncompatibleInputs,
    IncompatibleOutputs,
    IncompatibleEffects,
    IncompatibleControl,
    TooManyOutputs,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Factorizability {
    pub left: Boundary,
    pub right: Boundary,
    pub compat_in: Option<f64>,
    pub compat_out: Option<f64>,
    pub compat_effects: Option<f64>,
    pub compat_cfg: Option<f64>,
    pub factorizability_score: Option<f64>,
    pub eligible: bool,
    pub reasons: Vec<Ineligibility>,
    pub preview: Option<crate::HelperPreview>,
}

#[derive(Clone, Debug)]
struct Arc {
    from: usize,
    to: Option<usize>,
    edge: Option<Id>,
    kind: ExitKind,
    guard: Option<ConstraintId>,
    uses: BTreeSet<ValueId>,
}

#[derive(Default)]
struct Hazards {
    opaque: bool,
    unknown_effects: bool,
    external_mutation: bool,
    may_alias: bool,
    alias_unknown: bool,
    finally: bool,
    unknown_cfg: bool,
    capture: bool,
}

#[derive(PartialEq, Eq)]
struct EffectEvent<'a> {
    opcode: &'a str,
    mask: &'a EffectMask,
    mutations: Vec<(bool, bool, bool)>,
    raises: Option<BTreeSet<&'a str>>,
    targets: Vec<&'a str>,
}

struct Region<'a> {
    boundary: Boundary,
    hazards: Hazards,
    effects: Vec<EffectEvent<'a>>,
}

fn issue(kind: FlowKind, opcode: &str) -> ExitKind {
    match (kind, opcode) {
        (FlowKind::Normal, "py.break" | "break") => ExitKind::Break,
        (FlowKind::Normal, "py.continue" | "continue") => ExitKind::Continue,
        (FlowKind::Normal, _) => ExitKind::Normal,
        (FlowKind::True, _) => ExitKind::True,
        (FlowKind::False, _) => ExitKind::False,
        (FlowKind::Return, _) => ExitKind::Return,
        (FlowKind::Raise | FlowKind::Exception, _) => ExitKind::Raise,
        (FlowKind::Yield, _) => ExitKind::Yield,
        (FlowKind::Finally, _) => ExitKind::Finally,
        (FlowKind::Resume, _) => ExitKind::Resume,
    }
}

fn uses(inst: &Instruction) -> BTreeSet<ValueId> {
    inst.args
        .iter()
        .copied()
        .chain(inst.mutations.iter().flat_map(|m| [m.target, m.before]))
        .collect()
}

fn graph(view: &View<'_>) -> (Vec<Arc>, usize) {
    let mut next_empty = view.insts.len();
    let mut blocks = BTreeMap::new();
    let mut arcs = Vec::new();
    for block in &view.ir.blocks {
        let points: Vec<_> = block
            .insts
            .iter()
            .map(|inst| view.ordinals[&inst.id])
            .collect();
        for points in points.windows(2) {
            arcs.push(Arc {
                from: points[0],
                to: Some(points[1]),
                edge: None,
                kind: ExitKind::Normal,
                guard: None,
                uses: BTreeSet::new(),
            });
        }
        let endpoints = points
            .first()
            .zip(points.last())
            .map(|(&a, &b)| (a, b))
            .unwrap_or_else(|| {
                let at = next_empty;
                next_empty += 1;
                (at, at)
            });
        blocks.insert(block.id, endpoints);
    }
    let predicates: BTreeMap<_, _> = view
        .ir
        .constraints
        .iter()
        .map(|constraint| (constraint.id, constraint.predicate))
        .collect();
    let mut phi = BTreeMap::<_, BTreeSet<_>>::new();
    for inst in &view.insts {
        for input in &inst.phi_inputs {
            phi.entry(input.cfg_edge).or_default().insert(input.value);
        }
    }
    let mut has_exit = BTreeSet::new();
    for edge in &view.ir.cfg {
        let Some(&(_, from)) = blocks.get(&edge.from) else {
            continue;
        };
        has_exit.insert(edge.from);
        let to = edge
            .to
            .and_then(|to| blocks.get(&to))
            .map(|&(entry, _)| entry);
        let opcode = view.insts.get(from).map_or("", |inst| inst.opcode.as_str());
        let mut uses = phi.remove(&edge.id).unwrap_or_default();
        let mut pending = edge
            .guard
            .and_then(|guard| predicates.get(&guard).copied())
            .into_iter()
            .collect::<Vec<_>>();
        let mut seen = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if seen.insert(id) {
                if let Some(expr) = view.expressions.get(&id) {
                    uses.extend(expr.value);
                    pending.extend(&expr.args);
                }
            }
        }
        arcs.push(Arc {
            from,
            to,
            edge: Some(edge.id),
            kind: issue(edge.kind, opcode),
            guard: edge.guard,
            uses,
        });
    }
    for (block, (_, from)) in blocks {
        if !has_exit.contains(&block) {
            arcs.push(Arc {
                from,
                to: None,
                edge: None,
                kind: ExitKind::Normal,
                guard: None,
                uses: BTreeSet::new(),
            });
        }
    }
    arcs.sort_by_key(|arc| (arc.from, arc.to, arc.kind, arc.edge));
    (arcs, next_empty)
}

fn liveness(
    view: &View<'_>,
    arcs: &[Arc],
    count: usize,
    defs: &BTreeSet<ValueId>,
) -> (Vec<BTreeSet<ValueId>>, bool) {
    let mut incoming = vec![Vec::new(); count];
    let mut live = vec![BTreeSet::new(); count];
    for (index, inst) in view.insts.iter().enumerate() {
        live[index].extend(uses(inst).intersection(defs).copied());
    }
    for arc in arcs {
        if let Some(to) = arc.to {
            incoming[to].push(arc.from);
        }
        live[arc.from].extend(
            arc.uses
                .intersection(defs)
                .filter(|value| view.definitions.get(value) != Some(&arc.from))
                .copied(),
        );
    }
    let mut pending: VecDeque<_> = live
        .iter()
        .enumerate()
        .flat_map(|(index, values)| values.iter().map(move |&value| (index, value)))
        .collect();
    let mut work = 0;
    while let Some((index, value)) = pending.pop_front() {
        for &pred in &incoming[index] {
            work += 1;
            if work > LIVE_BUDGET {
                return (live, false);
            }
            if view.definitions.get(&value) != Some(&pred) && live[pred].insert(value) {
                pending.push_back((pred, value));
            }
        }
    }
    (live, true)
}

fn with_connectors(arcs: &[Arc], count: usize, n: usize, range: Range<usize>) -> BTreeSet<usize> {
    let mut successors = vec![Vec::new(); count];
    let mut predecessors = vec![Vec::new(); count];
    for arc in arcs {
        if let Some(to) = arc.to {
            successors[arc.from].push(to);
            predecessors[to].push(arc.from);
        }
    }
    let reachable_empty = |edges: &[Vec<usize>]| {
        let mut pending: Vec<_> = range.clone().collect();
        let mut seen = BTreeSet::new();
        while let Some(node) = pending.pop() {
            for &next in &edges[node] {
                if next >= n && seen.insert(next) {
                    pending.push(next);
                }
            }
        }
        seen
    };
    let forwards = reachable_empty(&successors);
    let backwards = reachable_empty(&predecessors);
    range
        .chain(forwards.intersection(&backwards).copied())
        .collect()
}

fn guaranteed_effects(
    view: &View<'_>,
    arcs: &[Arc],
    selected: &BTreeSet<usize>,
    entries: &BTreeSet<usize>,
) -> u32 {
    if entries.is_empty() {
        return 0;
    }
    let mut outgoing = BTreeMap::<_, Vec<_>>::new();
    for arc in arcs.iter().filter(|arc| selected.contains(&arc.from)) {
        outgoing.entry(arc.from).or_default().push(arc.to);
    }
    let mut remaining = selected
        .iter()
        .filter_map(|&node| view.insts.get(node))
        .fold(0, |mask, inst| mask | inst.effects.must);
    let mut must = 0;
    while remaining != 0 {
        let bit = 1 << remaining.trailing_zeros();
        remaining &= !bit;
        let mut pending: Vec<_> = entries.iter().map(|&node| (Some(node), false)).collect();
        let mut active = BTreeSet::new();
        let mut complete = BTreeSet::new();
        let mut unavoidable = true;
        while let Some((node, done)) = pending.pop() {
            let Some(node) = node.filter(|node| selected.contains(node)) else {
                unavoidable = false;
                break;
            };
            if done {
                active.remove(&node);
                complete.insert(node);
            } else if !complete.contains(&node)
                && !view
                    .insts
                    .get(node)
                    .is_some_and(|inst| inst.effects.must & bit != 0)
            {
                if !active.insert(node) {
                    // A cycle can remain inside the region indefinitely.
                    unavoidable = false;
                    break;
                }
                pending.push((Some(node), true));
                pending.extend(
                    outgoing
                        .get(&node)
                        .into_iter()
                        .flatten()
                        .map(|&to| (to, false)),
                );
            }
        }
        if unavoidable {
            must |= bit;
        }
    }
    must
}

fn externally_aliased(aliases: &[Alias], defs: &BTreeSet<ValueId>) -> BTreeSet<ValueId> {
    let mut neighbors = BTreeMap::<_, Vec<_>>::new();
    let mut pending = Vec::new();
    for alias in aliases {
        if alias.fact.value() == Some(&AliasKind::Disjoint) {
            continue;
        }
        for (a, b) in [(alias.left, alias.right), (alias.right, alias.left)] {
            if !defs.contains(&a) {
                pending.push(a);
            }
            neighbors.entry(a).or_default().push(b);
        }
    }
    let mut external = BTreeSet::new();
    while let Some(value) = pending.pop() {
        if external.insert(value) {
            pending.extend(neighbors.get(&value).into_iter().flatten().copied());
        }
    }
    external
}

fn region<'a>(view: &View<'a>, range: Range<usize>, span: &Span) -> Region<'a> {
    let (arcs, count) = graph(view);
    let selected = with_connectors(&arcs, count, view.insts.len(), range.clone());
    let insts = &view.insts[range.clone()];
    let inst_ids: BTreeSet<_> = insts.iter().map(|inst| inst.id).collect();
    let defs: BTreeSet<_> = insts
        .iter()
        .flat_map(|inst| inst.results.iter().copied())
        .collect();
    let mut live_in: BTreeSet<_> = insts
        .iter()
        .flat_map(|inst| {
            uses(inst)
                .into_iter()
                .chain(inst.phi_inputs.iter().map(|phi| phi.value))
        })
        .filter(|value| !defs.contains(value))
        .collect();
    let (live, liveness_complete) = liveness(view, &arcs, count, &defs);
    let mut entries = BTreeSet::new();
    let mut exits = Vec::new();
    let mut hazards = Hazards::default();
    let mut trace = Vec::new();
    let mut effects = EffectMask::NONE;
    let position = |index: usize| view.insts.get(index).map(|inst| inst.id);
    for arc in &arcs {
        let inside = selected.contains(&arc.from);
        let target_inside = arc.to.is_some_and(|to| selected.contains(&to));
        if !inside && target_inside {
            entries.extend(arc.to);
        }
        if !inside && !target_inside {
            continue;
        }
        hazards.finally |= arc.kind == ExitKind::Finally;
        if !inside {
            continue;
        }
        live_in.extend(arc.uses.difference(&defs).copied());
        if !target_inside {
            let mut out: BTreeSet<_> = arc.uses.intersection(&defs).copied().collect();
            if let Some(to) = arc.to {
                out.extend(&live[to]);
            }
            if arc.kind != ExitKind::Normal {
                if let Some(inst) = view.insts.get(arc.from) {
                    if matches!(
                        arc.kind,
                        ExitKind::Return | ExitKind::Raise | ExitKind::Yield
                    ) {
                        out.extend(inst.args.iter().filter(|value| defs.contains(value)));
                    }
                }
            }
            exits.push(Exit {
                edge: arc.edge,
                from: position(arc.from),
                to: arc.to.and_then(position),
                kind: arc.kind,
                pending_transfer: view.insts.get(arc.from).and_then(|inst| {
                    match inst.opcode.as_str() {
                        "py.return.pending" => Some(ExitKind::Return),
                        "py.break.pending" => Some(ExitKind::Break),
                        "py.continue.pending" => Some(ExitKind::Continue),
                        _ => None,
                    }
                }),
                guard: arc.guard,
                live_out: out.into_iter().collect(),
            });
        }
    }
    if let Some(inst) = view
        .ir
        .blocks
        .iter()
        .find(|block| block.id == view.ir.entry)
        .and_then(|block| block.insts.first())
    {
        let ordinal = view.ordinals[&inst.id];
        if selected.contains(&ordinal) {
            entries.insert(ordinal);
        }
    }
    effects.must = guaranteed_effects(view, &arcs, &selected, &entries);
    let relevant: BTreeSet<_> = defs.union(&live_in).copied().collect();
    let mut aliases: Vec<_> = view
        .ir
        .aliases
        .iter()
        .filter(|alias| relevant.contains(&alias.left) || relevant.contains(&alias.right))
        .cloned()
        .collect();
    for alias in &mut aliases {
        if alias.left > alias.right {
            std::mem::swap(&mut alias.left, &mut alias.right);
        }
        hazards.may_alias |= alias.fact.value() == Some(&AliasKind::May);
        hazards.alias_unknown |= !matches!(alias.fact, Knowledge::Exact(_));
    }
    aliases.sort_by_key(|alias| (alias.left, alias.right));
    let external = externally_aliased(&aliases, &defs);
    let calls: BTreeMap<_, _> = view
        .ir
        .calls
        .iter()
        .map(|call| (call.inst, &call.targets))
        .collect();
    for &inst in insts {
        effects.may |= inst.effects.may;
        let external_target = |target| !defs.contains(&target) || external.contains(&target);
        let raises = match &inst.raises {
            Knowledge::Exact(types) if !types.open => {
                Some(types.atoms.iter().map(String::as_str).collect())
            }
            _ => None,
        };
        let mut targets: Vec<_> = calls
            .get(&inst.id)
            .and_then(|targets| targets.value())
            .into_iter()
            .flatten()
            .map(|target| target.symbol.as_str())
            .collect();
        targets.sort_unstable();
        if inst.effects.may != 0 {
            trace.push(EffectEvent {
                opcode: &inst.opcode,
                mask: &inst.effects,
                mutations: inst
                    .mutations
                    .iter()
                    .map(|m| {
                        (
                            external_target(m.target),
                            defs.contains(&m.before),
                            m.guard.is_some(),
                        )
                    })
                    .collect(),
                raises,
                targets,
            });
        }
        hazards.external_mutation |= inst.mutations.iter().any(|m| external_target(m.target))
            || inst.effects.may & EffectMask::WRITE != 0 && inst.mutations.is_empty();
        hazards.unknown_effects |= inst.effects.must != inst.effects.may
            || inst.effects.may & EffectMask::RAISE != 0
                && !matches!(&inst.raises, Knowledge::Exact(types) if !types.open);
        hazards.opaque |= inst.effects.may & (EffectMask::DYNAMIC | EffectMask::EXTERNAL_CALL) != 0
            || matches!(inst.opcode.as_str(), "py.call" | "call") && !calls.contains_key(&inst.id);
        hazards.capture |= matches!(
            inst.opcode.as_str(),
            "py.load_cell"
                | "py.load_unbound_cell"
                | "py.load_global"
                | "py.load_global_or_builtin"
                | "py.load_namespace_fallback"
                | "py.nonlocal"
                | "py.global"
        );
    }
    hazards.opaque |= view.ir.calls.iter().any(|call| inst_ids.contains(&call.inst)
        && !matches!(&call.targets, Knowledge::Exact(targets) if targets.len() == 1 && targets[0].function.is_some()));
    hazards.unknown_cfg = view.ir.unknowns.iter().any(|origin| {
        origin.kind == OriginKind::PartialParse
            && (origin.inst.is_some_and(|id| inst_ids.contains(&id))
                || overlaps(&origin.span, span))
    });
    Region {
        boundary: Boundary {
            live_in: live_in.into_iter().collect(),
            exits,
            entries: entries.into_iter().map(position).collect(),
            effects,
            aliases,
            liveness_complete,
        },
        hazards,
        effects: trace,
    }
}

type Roles = BTreeMap<ValueId, BTreeSet<(usize, usize)>>;

fn roles(
    pair: &Pair<'_, '_>,
    alignment: Option<&Alignment>,
    correspondences: &[(usize, usize)],
) -> (Roles, Roles, Roles, Roles) {
    let mut left_in = Roles::new();
    let mut left_out = Roles::new();
    let mut right_in = Roles::new();
    let mut right_out = Roles::new();
    let mut record = |index, left: usize, right: usize| {
        let a = pair.left.insts[left];
        let b = pair.right.insts[right];
        for (port, value) in a
            .args
            .iter()
            .copied()
            .chain(a.phi_inputs.iter().map(|phi| phi.value))
            .enumerate()
        {
            left_in.entry(value).or_default().insert((index, port));
        }
        for (port, value) in b
            .args
            .iter()
            .copied()
            .chain(b.phi_inputs.iter().map(|phi| phi.value))
            .enumerate()
        {
            right_in.entry(value).or_default().insert((index, port));
        }
        for (port, &value) in a.results.iter().enumerate() {
            left_out.entry(value).or_default().insert((index, port));
        }
        for (port, &value) in b.results.iter().enumerate() {
            right_out.entry(value).or_default().insert((index, port));
        }
    };
    if !correspondences.is_empty() {
        for (index, &(left, right)) in correspondences.iter().enumerate() {
            record(index, left, right);
        }
    } else if let Some(alignment) = alignment {
        let (mut i, mut j) = (alignment.left.start, alignment.right.start);
        let mut index = 0;
        for run in &alignment.path {
            if run.step == Step::Pair {
                for offset in 0..run.len {
                    record(index, i + offset, j + offset);
                    index += 1;
                }
            }
            if run.step != Step::RightOnly {
                i += run.len;
            }
            if run.step != Step::LeftOnly {
                j += run.len;
            }
        }
    }
    (left_in, right_in, left_out, right_out)
}

fn augment(
    left: usize,
    edges: &[Vec<usize>],
    used: &mut [bool],
    matching: &mut [Option<usize>],
) -> bool {
    for &right in &edges[left] {
        if used[right] {
            continue;
        }
        used[right] = true;
        if matching[right].is_none_or(|previous| augment(previous, edges, used, matching)) {
            matching[right] = Some(left);
            return true;
        }
    }
    false
}

fn maximum_matching(edges: &[Vec<usize>], right: usize) -> Vec<Option<usize>> {
    let mut matching = vec![None; right];
    for i in 0..edges.len() {
        augment(i, edges, &mut vec![false; right], &mut matching);
    }
    matching
}

struct Coupling {
    pairs: Vec<(ValueId, ValueId)>,
    score: f64,
    ambiguous: bool,
}

fn couple(
    pair: &Pair<'_, '_>,
    left: &[ValueId],
    right: &[ValueId],
    roles: (&Roles, &Roles),
) -> Option<Coupling> {
    if left.len().max(right.len()) > INTERFACE_LIMIT {
        return None;
    }
    if left.is_empty() || right.is_empty() {
        return Some(Coupling {
            pairs: Vec::new(),
            score: f64::from(left.is_empty() && right.is_empty()),
            ambiguous: false,
        });
    }
    let a: Vec<_> = left
        .iter()
        .map(|&id| pair.left.closed_type(id))
        .collect::<Option<_>>()?;
    let b: Vec<_> = right
        .iter()
        .map(|&id| pair.right.closed_type(id))
        .collect::<Option<_>>()?;
    let edges: Vec<Vec<_>> = left
        .iter()
        .enumerate()
        .map(|(i, value)| {
            right
                .iter()
                .enumerate()
                .filter_map(|(j, other)| {
                    (a[i] == b[j]
                        && roles
                            .0
                            .get(value)
                            .zip(roles.1.get(other))
                            .is_some_and(|(a, b)| !a.is_disjoint(b)))
                    .then_some(j)
                })
                .collect()
        })
        .collect();
    let matching = maximum_matching(&edges, right.len());
    let pairs: Vec<_> = matching
        .iter()
        .enumerate()
        .filter_map(|(j, &i)| i.map(|i| (left[i], right[j])))
        .collect();
    let ambiguous = matching.iter().enumerate().any(|(j, &i)| {
        i.is_some_and(|i| {
            let competing_edge = edges[i].len() > 1
                || edges
                    .iter()
                    .enumerate()
                    .any(|(k, edge)| k != i && edge.contains(&j));
            if !competing_edge {
                return false;
            }
            let mut alternatives = edges.clone();
            alternatives[i].retain(|&candidate| candidate != j);
            maximum_matching(&alternatives, right.len())
                .iter()
                .flatten()
                .count()
                == pairs.len()
        })
    });
    let score = 2.0 * pairs.len() as f64 / (left.len() + right.len()) as f64;
    Some(Coupling {
        pairs,
        score,
        ambiguous,
    })
}

fn alias_signature(region: &Region<'_>, ids: &[ValueId]) -> BTreeMap<(usize, usize), AliasKind> {
    let index: BTreeMap<_, _> = ids.iter().enumerate().map(|(i, &id)| (id, i)).collect();
    region
        .boundary
        .aliases
        .iter()
        .filter_map(|alias| {
            let (left, right) = (*index.get(&alias.left)?, *index.get(&alias.right)?);
            Some(((left.min(right), left.max(right)), *alias.fact.value()?))
        })
        .collect()
}

type ExitSignature = (ExitKind, Option<ExitKind>, Option<[u8; 32]>);

fn exit_signature(
    view: &View<'_>,
    exit: &Exit,
    inputs: &Roles,
    outputs: &Roles,
) -> Option<ExitSignature> {
    let Some(guard) = exit.guard else {
        return Some((exit.kind, exit.pending_transfer, None));
    };
    let root = view
        .ir
        .constraints
        .iter()
        .find(|constraint| constraint.id == guard)?
        .predicate;
    let mut pending = vec![(root, false)];
    let mut labels = BTreeMap::new();
    while let Some((id, ready)) = pending.pop() {
        if labels.contains_key(&id) {
            continue;
        }
        let expr = view.expressions.get(&id)?;
        if ready {
            if expr.symbol.is_some() {
                return None;
            }
            let value = match expr.value {
                Some(id) => Some((inputs.get(&id), outputs.get(&id))),
                None => None,
            };
            if value == Some((None, None)) {
                return None;
            }
            let children = expr
                .args
                .iter()
                .map(|arg| labels.get(arg).copied())
                .collect::<Option<Vec<[u8; 32]>>>()?;
            labels.insert(
                id,
                crate::stream::key(&("cfg-guard", &expr.op, &expr.literal, value, children)),
            );
        } else {
            pending.push((id, true));
            pending.extend(expr.args.iter().map(|&id| (id, false)));
        }
    }
    Some((exit.kind, exit.pending_transfer, Some(*labels.get(&root)?)))
}

fn ordered_exits<'a>(
    view: &View<'_>,
    exits: &'a [Exit],
    inputs: &Roles,
    outputs: &Roles,
) -> Option<Vec<(ExitSignature, &'a Exit)>> {
    let mut order = exits
        .iter()
        .map(|exit| Some((exit_signature(view, exit, inputs, outputs)?, exit)))
        .collect::<Option<Vec<_>>>()?;
    order.sort_by_key(|(signature, _)| *signature);
    Some(order)
}

pub(crate) struct Fragment<'a> {
    pub range: Range<usize>,
    pub span: &'a Span,
    pub safe_boundary: bool,
}

pub(crate) fn evaluate(
    pair: &Pair<'_, '_>,
    left: Fragment<'_>,
    right: Fragment<'_>,
    alignment: Option<&Alignment>,
    correspondences: &[(usize, usize)],
    common_source: bool,
    generalize: bool,
) -> Factorizability {
    use Ineligibility::*;
    let a = region(pair.left, left.range.clone(), left.span);
    let b = region(pair.right, right.range.clone(), right.span);
    let mut reasons = BTreeSet::new();
    if common_source && overlaps(left.span, right.span) {
        reasons.insert(Overlap);
    }
    if !left.safe_boundary || !right.safe_boundary {
        reasons.insert(InvalidBoundary);
    }
    for region in [&a, &b] {
        let boundary = &region.boundary;
        let h = &region.hazards;
        if boundary.entries.len() != 1 {
            reasons.insert(MultipleEntries);
        }
        if boundary.exits.len() != 1 {
            reasons.insert(MultipleExits);
        }
        if boundary.exits.iter().any(|exit| {
            !matches!(
                exit.kind,
                ExitKind::Normal | ExitKind::True | ExitKind::False
            )
        }) {
            reasons.insert(NonLocalExit);
        }
        if boundary.exits.iter().any(|exit| exit.live_out.len() > 1) {
            reasons.insert(TooManyOutputs);
        }
        if h.finally {
            reasons.insert(Finally);
        }
        if h.external_mutation {
            reasons.insert(ExternalMutation);
        }
        if h.may_alias {
            reasons.insert(MayAlias);
        }
        if h.opaque {
            reasons.insert(OpaqueCall);
        }
        if h.capture {
            reasons.insert(ImplicitCapture);
        }
    }
    let (ai, bi, ao, bo) = roles(pair, alignment, correspondences);
    let input = couple(pair, &a.boundary.live_in, &b.boundary.live_in, (&ai, &bi));
    let compat_in = input
        .as_ref()
        .filter(|coupling| !coupling.ambiguous)
        .map(|coupling| coupling.score);
    let ae = ordered_exits(pair.left, &a.boundary.exits, &ai, &ao);
    let be = ordered_exits(pair.right, &b.boundary.exits, &bi, &bo);
    let exits = ae.zip(be);
    let same_exits = exits.as_ref().map(|(ae, be)| {
        ae.iter()
            .map(|(key, _)| key)
            .eq(be.iter().map(|(key, _)| key))
    });
    let compat_cfg = if a.hazards.unknown_cfg || b.hazards.unknown_cfg {
        None
    } else {
        same_exits.map(|same| {
            f64::from(a.boundary.entries.len() == 1 && b.boundary.entries.len() == 1 && same)
        })
    };
    let mut output_pairs = Vec::new();
    let compat_out = if !a.boundary.liveness_complete || !b.boundary.liveness_complete {
        None
    } else if same_exits == Some(false) {
        Some(0.0)
    } else {
        exits.and_then(|(ae, be)| {
            let scores = ae
                .into_iter()
                .zip(be)
                .map(|((_, a), (_, b))| {
                    let coupled = couple(pair, &a.live_out, &b.live_out, (&ao, &bo))?;
                    if coupled.ambiguous {
                        return None;
                    }
                    output_pairs.extend(coupled.pairs);
                    Some(coupled.score)
                })
                .collect::<Option<Vec<_>>>()?;
            Some(if scores.is_empty() {
                1.0
            } else {
                scores.iter().sum::<f64>() / scores.len() as f64
            })
        })
    };
    let mut paired = input
        .as_ref()
        .map_or_else(Vec::new, |coupling| coupling.pairs.clone());
    paired.extend(output_pairs);
    paired.sort_unstable();
    paired.dedup();
    let (a_alias, b_alias): (Vec<_>, Vec<_>) = paired.into_iter().unzip();
    let definitely_different = a.effects.len() != b.effects.len()
        || a.effects.iter().zip(&b.effects).any(|(a, b)| {
            a.opcode != b.opcode
                || a.mask != b.mask
                || a.mutations != b.mutations
                || a.raises
                    .as_ref()
                    .zip(b.raises.as_ref())
                    .is_some_and(|(a, b)| a != b)
        });
    let compat_effects = if definitely_different {
        Some(0.0)
    } else if a.hazards.opaque
        || b.hazards.opaque
        || a.hazards.unknown_effects
        || b.hazards.unknown_effects
        || a.hazards.alias_unknown
        || b.hazards.alias_unknown
        || a.hazards.may_alias
        || b.hazards.may_alias
    {
        None
    } else {
        Some(f64::from(
            a.effects == b.effects
                && alias_signature(&a, &a_alias) == alias_signature(&b, &b_alias),
        ))
    };
    for (component, reason) in [
        (compat_in, IncompatibleInputs),
        (compat_out, IncompatibleOutputs),
        (compat_effects, IncompatibleEffects),
        (compat_cfg, IncompatibleControl),
    ] {
        match component {
            None => {
                reasons.insert(UnknownCompatibility);
            }
            Some(score) if score < 1.0 => {
                reasons.insert(reason);
            }
            _ => {}
        }
    }
    let factorizability_score = compat_in
        .zip(compat_out)
        .zip(compat_effects.zip(compat_cfg))
        .map(|((inputs, outputs), (effects, cfg))| {
            0.30 * inputs + 0.25 * outputs + 0.25 * effects + 0.20 * cfg
        });
    let eligible = reasons.is_empty();
    let preview = if eligible
        && a.boundary.effects == EffectMask::NONE
        && b.boundary.effects == EffectMask::NONE
    {
        if generalize {
            crate::helper::n3_preview(pair, left.range, right.range, &a.boundary, &b.boundary)
        } else {
            crate::helper::preview(pair, left.range, right.range, &a.boundary, &b.boundary)
        }
    } else {
        None
    };
    Factorizability {
        left: a.boundary,
        right: b.boundary,
        compat_in,
        compat_out,
        compat_effects,
        compat_cfg,
        factorizability_score,
        eligible,
        reasons: reasons.into_iter().collect(),
        preview,
    }
}
