//! Loop nesting reconstruction from the function CFG.

use crate::symbolic::BoundExpr;
use sci_ir::*;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum LoopKind {
    ForRange,
    ForIterable,
    While,
    Irreducible,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoopRegion {
    pub id: usize,
    pub header: BlockId,
    pub blocks: Vec<BlockId>,
    pub back_edges: Vec<Id>,
    pub parent: Option<usize>,
    pub depth: u32,
    pub kind: LoopKind,
    pub reducible: bool,
    pub bound: BoundExpr,
    pub induction_var: Option<String>,
    pub span: Span,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoopNestTree {
    pub function: FnId,
    pub regions: Vec<LoopRegion>,
    pub roots: Vec<usize>,
    pub irreducible: Vec<usize>,
    pub span: Span,
}

impl LoopNestTree {
    pub fn from_function(function: &FunctionIr) -> Self {
        let blocks: BTreeSet<BlockId> = function.blocks.iter().map(|block| block.id).collect();
        let mut successors: BTreeMap<BlockId, Vec<BlockId>> = BTreeMap::new();
        let mut predecessors: BTreeMap<BlockId, Vec<BlockId>> = BTreeMap::new();
        for block in &blocks {
            successors.entry(*block).or_default();
            predecessors.entry(*block).or_default();
        }
        for edge in &function.cfg {
            if !blocks.contains(&edge.from) {
                continue;
            }
            if let Some(to) = edge.to.filter(|to| blocks.contains(to)) {
                successors.entry(edge.from).or_default().push(to);
                predecessors.entry(to).or_default().push(edge.from);
            }
        }
        for list in successors.values_mut().chain(predecessors.values_mut()) {
            list.sort_unstable();
            list.dedup();
        }

        let reachable = reachable_blocks(function.entry, &successors, &blocks);
        let dominators = compute_dominators(function.entry, &reachable, &predecessors);

        // Natural loops derived from back edges whose target dominates the source.
        let mut natural: BTreeMap<BlockId, NaturalLoop> = BTreeMap::new();
        for edge in &function.cfg {
            let (Some(to), true) = (edge.to, reachable.contains(&edge.from)) else {
                continue;
            };
            if !blocks.contains(&to) || !reachable.contains(&to) {
                continue;
            }
            let dominates = dominators
                .get(&edge.from)
                .is_some_and(|dom| dom.contains(&to));
            if !dominates {
                continue;
            }
            let entry = natural
                .entry(to)
                .or_insert_with(|| NaturalLoop::new(to, edge.id));
            entry.back_edges.push(edge.id);
            entry.tails.push(edge.from);
        }
        for (header, natural_loop) in natural.iter_mut() {
            natural_loop.tails.sort_unstable();
            natural_loop.tails.dedup();
            let mut bodies = BTreeSet::new();
            bodies.insert(*header);
            let mut queue: VecDeque<BlockId> = natural_loop.tails.iter().copied().collect();
            while let Some(node) = queue.pop_front() {
                if !bodies.insert(node) {
                    continue;
                }
                if let Some(preds) = predecessors.get(&node) {
                    for &pred in preds {
                        if reachable.contains(&pred) && !bodies.contains(&pred) {
                            queue.push_back(pred);
                        }
                    }
                }
            }
            natural_loop.blocks = bodies.into_iter().collect();
        }

        let mut regions: Vec<LoopRegion> = natural
            .into_values()
            .enumerate()
            .map(|(index, natural_loop)| LoopRegion {
                id: index,
                header: natural_loop.header,
                blocks: natural_loop.blocks,
                back_edges: natural_loop.back_edges,
                parent: None,
                depth: 0,
                kind: LoopKind::ForRange,
                reducible: true,
                bound: BoundExpr::unknown("loop bound not yet extracted"),
                induction_var: None,
                span: function.span.clone(),
            })
            .collect();

        // Identify cyclic SCCs that are not covered by a natural loop.
        let sccs = strongly_connected_components(&blocks, &successors, &reachable);
        let mut irreducible = Vec::new();
        for component in sccs {
            let cyclic = component.len() > 1
                || component
                    .iter()
                    .any(|node| successors.get(node).is_some_and(|next| next.contains(node)));
            if !cyclic {
                continue;
            }
            let component_set: BTreeSet<BlockId> = component.iter().copied().collect();
            let reducible = regions.iter().any(|region| {
                component_set.contains(&region.header)
                    && component_set.is_subset(&region.blocks.iter().copied().collect())
                    && component.iter().all(|node| {
                        dominators
                            .get(node)
                            .is_some_and(|dom| dom.contains(&region.header))
                    })
            });
            if !reducible {
                let header = *component_set.iter().next().expect("non-empty SCC");
                let index = regions.len();
                let max_end = component_set
                    .iter()
                    .flat_map(|block| block_insts(function, *block))
                    .map(|inst| inst.span.end)
                    .max()
                    .unwrap_or(function.span.end);
                let min_start = component_set
                    .iter()
                    .flat_map(|block| block_insts(function, *block))
                    .map(|inst| inst.span.start)
                    .min()
                    .unwrap_or(function.span.start);
                regions.push(LoopRegion {
                    id: index,
                    header,
                    blocks: component_set.into_iter().collect(),
                    back_edges: Vec::new(),
                    parent: None,
                    depth: 0,
                    kind: LoopKind::Irreducible,
                    reducible: false,
                    bound: BoundExpr::unknown("irreducible control-flow loop"),
                    induction_var: None,
                    span: Span {
                        file: function.span.file,
                        start: min_start,
                        end: max_end,
                    },
                });
                irreducible.push(index);
            }
        }

        // Establish nesting by strict block-set containment.
        let sizes: Vec<usize> = regions.iter().map(|region| region.blocks.len()).collect();
        let block_sets: Vec<BTreeSet<BlockId>> = regions
            .iter()
            .map(|region| region.blocks.iter().copied().collect())
            .collect();
        for index in 0..regions.len() {
            let mut best: Option<(usize, usize)> = None;
            for candidate in 0..regions.len() {
                if candidate == index {
                    continue;
                }
                let contains = block_sets[index].is_subset(&block_sets[candidate])
                    && (sizes[candidate] > sizes[index]
                        || (sizes[candidate] == sizes[index]
                            && regions[candidate].header == regions[index].header
                            && candidate < index));
                if contains {
                    match best {
                        Some((_, best_size)) if best_size <= sizes[candidate] => {}
                        _ => best = Some((candidate, sizes[candidate])),
                    }
                }
            }
            regions[index].parent = best.map(|(candidate, _)| candidate);
        }
        for index in 0..regions.len() {
            let mut depth = 0;
            let mut current = regions[index].parent;
            let mut guard = 0;
            while let Some(parent) = current {
                depth += 1;
                guard += 1;
                if guard > regions.len() {
                    break;
                }
                current = regions[parent].parent;
            }
            regions[index].depth = depth;
        }

        regions.sort_by_key(|region| {
            (
                region.depth,
                region.header,
                region.blocks.first().copied().unwrap_or(0),
                region.blocks.len(),
            )
        });
        let remap: BTreeMap<usize, usize> = regions
            .iter()
            .enumerate()
            .map(|(new, region)| (region.id, new))
            .collect();
        for (new_id, region) in regions.iter_mut().enumerate() {
            region.id = new_id;
            region.parent = region.parent.map(|parent| remap[&parent]);
        }
        irreducible = irreducible
            .into_iter()
            .map(|old| remap[&old])
            .collect::<Vec<_>>();
        irreducible.sort_unstable();

        let mut tree = Self {
            function: function.id,
            regions,
            roots: Vec::new(),
            irreducible,
            span: function.span.clone(),
        };
        tree.roots = tree
            .regions
            .iter()
            .filter(|region| region.parent.is_none())
            .map(|region| region.id)
            .collect();
        tree.extract_bounds(function);
        tree
    }

    pub fn enclosing_regions(&self, block: BlockId) -> Vec<usize> {
        let mut candidates: Vec<usize> = self
            .regions
            .iter()
            .filter(|region| region.blocks.contains(&block))
            .map(|region| region.id)
            .collect();
        candidates.sort_by_key(|id| {
            let region = &self.regions[*id];
            (
                std::cmp::Reverse(region.depth),
                std::cmp::Reverse(region.blocks.len()),
                region.header,
            )
        });
        let Some(&deepest) = candidates.first() else {
            return Vec::new();
        };
        let mut path = Vec::new();
        let mut current = Some(deepest);
        let mut guard = 0;
        while let Some(id) = current {
            path.push(id);
            guard += 1;
            if guard > self.regions.len() + 1 {
                break;
            }
            current = self.regions[id].parent;
        }
        path.reverse();
        path
    }

    pub fn innermost_region(&self, block: BlockId) -> Option<usize> {
        self.enclosing_regions(block).last().copied()
    }

    pub fn region_path(&self, id: usize) -> Vec<usize> {
        let mut path = Vec::new();
        let mut current = Some(id);
        let mut guard = 0;
        while let Some(region) = current {
            path.push(region);
            guard += 1;
            if guard > self.regions.len() + 1 {
                break;
            }
            current = self.regions[region].parent;
        }
        path.reverse();
        path
    }

    pub fn has_unknown_bounds(&self) -> bool {
        self.regions.iter().any(|region| region.bound.is_unknown())
    }

    pub fn unknown_regions(&self) -> Vec<&LoopRegion> {
        self.regions
            .iter()
            .filter(|region| region.bound.is_unknown())
            .collect()
    }

    fn extract_bounds(&mut self, function: &FunctionIr) {
        let mut defs: BTreeMap<ValueId, &Instruction> = BTreeMap::new();
        for block in &function.blocks {
            for inst in &block.insts {
                for &result in &inst.results {
                    defs.insert(result, inst);
                }
            }
        }
        let ordered: Vec<usize> = {
            let mut ids: Vec<usize> = (0..self.regions.len()).collect();
            ids.sort_by_key(|id| {
                let region = &self.regions[*id];
                (region.depth, region.header)
            });
            ids
        };
        for id in ordered {
            let region = self.regions[id].clone();
            if region.kind == LoopKind::Irreducible || !region.reducible {
                continue;
            }
            let mut outer_vars = BTreeSet::new();
            let mut parent = region.parent;
            let mut guard = 0;
            while let Some(parent_id) = parent {
                if let Some(name) = &self.regions[parent_id].induction_var {
                    outer_vars.insert(name.clone());
                }
                parent = self.regions[parent_id].parent;
                guard += 1;
                if guard > self.regions.len() {
                    break;
                }
            }
            let header_block = function
                .blocks
                .iter()
                .find(|block| block.id == region.header);
            let iter_next = header_block.and_then(|block| {
                block.insts.iter().find(|inst| {
                    matches!(inst.opcode.as_str(), "py.iter.next" | "py.async_iter.next")
                })
            });
            let mut kind = LoopKind::While;
            let mut bound = BoundExpr::unknown("while loop bound is not established");
            let mut induction_var = None;
            if let Some(next_inst) = iter_next {
                if let Some(item) = next_inst.results.get(1).copied() {
                    induction_var = find_bound_name(function, &region.blocks, item);
                }
                if let Some(iterator_value) = next_inst.args.first().copied() {
                    if let Some(iter_inst) = defs.get(&iterator_value).copied() {
                        if iter_inst.opcode == "py.iter" {
                            if let Some(iterable) = iter_inst.args.first().copied() {
                                kind = LoopKind::ForIterable;
                                bound =
                                    infer_iterable_bound(function, iterable, &outer_vars, &defs);
                                if let Some(range_bound) =
                                    range_bound_if_range(function, iterable, &outer_vars, &defs)
                                {
                                    kind = LoopKind::ForRange;
                                    bound = range_bound;
                                }
                            }
                        }
                    }
                }
            }
            let (start, end) = region_span(function, &region.blocks);
            let region = &mut self.regions[id];
            region.kind = kind;
            region.bound = bound;
            region.induction_var = induction_var;
            region.span = Span {
                file: function.span.file,
                start,
                end,
            };
        }
    }
}

struct NaturalLoop {
    header: BlockId,
    back_edges: Vec<Id>,
    tails: Vec<BlockId>,
    blocks: Vec<BlockId>,
}

impl NaturalLoop {
    fn new(header: BlockId, edge: Id) -> Self {
        Self {
            header,
            back_edges: vec![edge],
            tails: Vec::new(),
            blocks: Vec::new(),
        }
    }
}

fn reachable_blocks(
    entry: BlockId,
    successors: &BTreeMap<BlockId, Vec<BlockId>>,
    blocks: &BTreeSet<BlockId>,
) -> BTreeSet<BlockId> {
    let mut reachable = BTreeSet::new();
    if !blocks.contains(&entry) {
        return reachable;
    }
    let mut queue = VecDeque::from([entry]);
    while let Some(node) = queue.pop_front() {
        if !reachable.insert(node) {
            continue;
        }
        if let Some(next) = successors.get(&node) {
            for &target in next {
                if !reachable.contains(&target) {
                    queue.push_back(target);
                }
            }
        }
    }
    reachable
}

fn compute_dominators(
    entry: BlockId,
    reachable: &BTreeSet<BlockId>,
    predecessors: &BTreeMap<BlockId, Vec<BlockId>>,
) -> BTreeMap<BlockId, BTreeSet<BlockId>> {
    let all: BTreeSet<BlockId> = reachable.iter().copied().collect();
    let mut dominators: BTreeMap<BlockId, BTreeSet<BlockId>> = BTreeMap::new();
    for &block in reachable {
        if block == entry {
            dominators.insert(block, BTreeSet::from([entry]));
        } else {
            dominators.insert(block, all.clone());
        }
    }
    loop {
        let mut changed = false;
        for &block in reachable {
            if block == entry {
                continue;
            }
            let reachable_preds: Vec<BlockId> = predecessors
                .get(&block)
                .into_iter()
                .flatten()
                .copied()
                .filter(|pred| reachable.contains(pred))
                .collect();
            let mut new_set = if reachable_preds.is_empty() {
                BTreeSet::from([block])
            } else {
                let mut intersection: Option<BTreeSet<BlockId>> = None;
                for pred in reachable_preds {
                    let pred_dom = &dominators[&pred];
                    intersection = Some(match intersection {
                        Some(existing) => existing.intersection(pred_dom).copied().collect(),
                        None => pred_dom.clone(),
                    });
                }
                intersection.unwrap_or_default()
            };
            new_set.insert(block);
            if dominators.get(&block) != Some(&new_set) {
                dominators.insert(block, new_set);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    dominators
}

fn strongly_connected_components(
    blocks: &BTreeSet<BlockId>,
    successors: &BTreeMap<BlockId, Vec<BlockId>>,
    reachable: &BTreeSet<BlockId>,
) -> Vec<Vec<BlockId>> {
    struct Tarjan<'a> {
        successors: &'a BTreeMap<BlockId, Vec<BlockId>>,
        reachable: &'a BTreeSet<BlockId>,
        index: usize,
        indices: BTreeMap<BlockId, usize>,
        lowlink: BTreeMap<BlockId, usize>,
        stack: Vec<BlockId>,
        on_stack: BTreeSet<BlockId>,
        components: Vec<Vec<BlockId>>,
    }
    impl Tarjan<'_> {
        fn visit(&mut self, node: BlockId) {
            let index = self.index;
            self.index += 1;
            self.indices.insert(node, index);
            self.lowlink.insert(node, index);
            self.stack.push(node);
            self.on_stack.insert(node);
            if let Some(next) = self.successors.get(&node) {
                for &target in next {
                    if !self.reachable.contains(&target) {
                        continue;
                    }
                    if !self.indices.contains_key(&target) {
                        self.visit(target);
                        let low = self.lowlink[&node].min(self.lowlink[&target]);
                        self.lowlink.insert(node, low);
                    } else if self.on_stack.contains(&target) {
                        let low = self.lowlink[&node].min(self.indices[&target]);
                        self.lowlink.insert(node, low);
                    }
                }
            }
            if self.lowlink[&node] == self.indices[&node] {
                let mut component = Vec::new();
                while let Some(member) = self.stack.pop() {
                    self.on_stack.remove(&member);
                    component.push(member);
                    if member == node {
                        break;
                    }
                }
                component.sort_unstable();
                self.components.push(component);
            }
        }
    }
    let mut tarjan = Tarjan {
        successors,
        reachable,
        index: 0,
        indices: BTreeMap::new(),
        lowlink: BTreeMap::new(),
        stack: Vec::new(),
        on_stack: BTreeSet::new(),
        components: Vec::new(),
    };
    for &block in blocks {
        if reachable.contains(&block) && !tarjan.indices.contains_key(&block) {
            tarjan.visit(block);
        }
    }
    tarjan.components.sort();
    tarjan.components
}

fn block_insts(function: &FunctionIr, block: BlockId) -> impl Iterator<Item = &Instruction> {
    function
        .blocks
        .iter()
        .filter(move |candidate| candidate.id == block)
        .flat_map(|candidate| &candidate.insts)
}

fn region_span(function: &FunctionIr, blocks: &[BlockId]) -> (u64, u64) {
    let mut start = u64::MAX;
    let mut end = 0;
    let set: BTreeSet<BlockId> = blocks.iter().copied().collect();
    for block in &function.blocks {
        if !set.contains(&block.id) {
            continue;
        }
        for inst in &block.insts {
            start = start.min(inst.span.start);
            end = end.max(inst.span.end);
        }
    }
    if start == u64::MAX {
        (function.span.start, function.span.end)
    } else {
        (start, end)
    }
}

pub(crate) fn value_name(function: &FunctionIr, value: ValueId) -> Option<String> {
    let facts = function.values.get(value as usize)?;
    let expr_id = facts.expr.value()?;
    let expr = function.expressions.get(*expr_id as usize)?;
    expr.literal.clone()
}

pub(crate) fn value_int_literal(function: &FunctionIr, value: ValueId) -> Option<i64> {
    let facts = function.values.get(value as usize)?;
    if let Some(ValueRange {
        lower: Some(lower),
        upper: Some(upper),
        finite: true,
        ..
    }) = facts.range.value()
    {
        if lower == upper {
            if let Ok(parsed) = lower.parse::<i64>() {
                return Some(parsed);
            }
        }
    }
    let name = value_name(function, value)?;
    let cleaned = name.replace('_', "");
    let trimmed = cleaned.trim_start_matches('0');
    if !trimmed.is_empty() && trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        return trimmed.parse::<i64>().ok();
    }
    None
}

fn find_bound_name(function: &FunctionIr, blocks: &[BlockId], item: ValueId) -> Option<String> {
    let block_set: BTreeSet<BlockId> = blocks.iter().copied().collect();
    for block in &function.blocks {
        if !block_set.contains(&block.id) {
            continue;
        }
        for inst in &block.insts {
            if matches!(
                inst.opcode.as_str(),
                "py.bind_local" | "py.store_cell" | "py.store_global" | "py.store_class"
            ) && inst.args.first() == Some(&item)
            {
                if let Some(result) = inst.results.first() {
                    if let Some(name) = value_name(function, *result) {
                        return Some(name);
                    }
                }
            }
        }
    }
    None
}

fn call_target_symbol(function: &FunctionIr, inst: &Instruction) -> Option<String> {
    let site = function.calls.iter().find(|site| site.inst == inst.id)?;
    let targets = site.targets.value()?;
    if targets.len() == 1 {
        Some(targets[0].symbol.clone())
    } else {
        targets.first().map(|target| target.symbol.clone())
    }
}

fn call_actual_args(inst: &Instruction) -> &[ValueId] {
    if inst.args.len() <= 1 {
        return &[];
    }
    // All call instructions read the memory state, which lowering appends last.
    let end = if inst.effects.may & (EffectMask::READ | EffectMask::WRITE) != 0 {
        inst.args.len().saturating_sub(1)
    } else {
        inst.args.len()
    };
    if end <= 1 {
        &[]
    } else {
        &inst.args[1..end]
    }
}

fn range_bound_if_range(
    function: &FunctionIr,
    value: ValueId,
    outer_vars: &BTreeSet<String>,
    defs: &BTreeMap<ValueId, &Instruction>,
) -> Option<BoundExpr> {
    let inst = *defs.get(&value)?;
    if inst.opcode != "py.call" {
        return None;
    }
    if call_target_symbol(function, inst).as_deref() != Some("builtins.range") {
        return None;
    }
    let args = call_actual_args(inst);
    Some(match args {
        [] => BoundExpr::unknown("range() without arguments"),
        [stop] => infer_bound_value(function, *stop, outer_vars, defs),
        [start, stop] => {
            let start_value = value_int_literal(function, *start);
            let stop_bound = infer_bound_value(function, *stop, outer_vars, defs);
            if start_value == Some(0) {
                stop_bound
            } else if let (Some(start_constant), Some(stop_constant)) =
                (start_value, value_int_literal(function, *stop))
            {
                BoundExpr::Constant((stop_constant - start_constant).max(0) as u64)
            } else if let Some(start_constant) = start_value.filter(|value| *value > 0) {
                if let BoundExpr::Unknown { .. } = stop_bound {
                    stop_bound
                } else {
                    BoundExpr::Expression(format!("{}-{start_constant}", stop_bound))
                }
            } else {
                BoundExpr::unknown("range() start is not a constant")
            }
        }
        [start, stop, step] => {
            let step_value = value_int_literal(function, *step);
            if step_value != Some(1) {
                return Some(BoundExpr::unknown("range() step is not a unit step"));
            }
            let start_value = value_int_literal(function, *start);
            let stop_bound = infer_bound_value(function, *stop, outer_vars, defs);
            if start_value == Some(0) {
                stop_bound
            } else if let (Some(start_constant), Some(stop_constant)) =
                (start_value, value_int_literal(function, *stop))
            {
                BoundExpr::Constant((stop_constant - start_constant).max(0) as u64)
            } else if let Some(start_constant) = start_value.filter(|value| *value > 0) {
                if let BoundExpr::Unknown { .. } = stop_bound {
                    stop_bound
                } else {
                    BoundExpr::Expression(format!("{}-{start_constant}", stop_bound))
                }
            } else {
                BoundExpr::unknown("range() start is not a constant")
            }
        }
        _ => BoundExpr::unknown("range() has unexpected arguments"),
    })
}

fn infer_iterable_bound(
    function: &FunctionIr,
    iterable: ValueId,
    outer_vars: &BTreeSet<String>,
    defs: &BTreeMap<ValueId, &Instruction>,
) -> BoundExpr {
    if let Some(bound) = range_bound_if_range(function, iterable, outer_vars, defs) {
        return bound;
    }
    if let Some(inst) = defs.get(&iterable).copied() {
        match inst.opcode.as_str() {
            "py.literal.list" | "py.literal.tuple" | "py.literal.set" | "py.literal.dict" => {
                return BoundExpr::Constant(inst.args.len() as u64);
            }
            "py.call" => {
                if let Some(symbol) = call_target_symbol(function, inst) {
                    if matches!(
                        symbol.as_str(),
                        "builtins.list"
                            | "builtins.tuple"
                            | "builtins.set"
                            | "builtins.sorted"
                            | "builtins.reversed"
                    ) {
                        let args = call_actual_args(inst);
                        if let Some(first) = args.first().copied() {
                            return iterable_size_bound(function, first, defs);
                        }
                    }
                    if symbol == "builtins.range" {
                        return range_bound_if_range(function, iterable, outer_vars, defs)
                            .unwrap_or_else(|| BoundExpr::unknown("range bound unresolved"));
                    }
                }
            }
            "py.call_opaque" | "py.getattr_opaque" => {
                if let Some(name) = method_descriptor(function, inst, defs) {
                    if name == "iterrows" {
                        if let Some(receiver) =
                            callee_receiver(function, inst.args.first().copied(), defs)
                        {
                            if let Some(receiver_name) = value_name(function, receiver) {
                                return BoundExpr::LenOf(receiver_name);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(name) = value_name(function, iterable) {
        if outer_vars.contains(&name) {
            return BoundExpr::Dependent(name);
        }
        return BoundExpr::LenOf(name);
    }
    BoundExpr::unknown("iterable size is not established")
}

fn iterable_size_bound(
    function: &FunctionIr,
    value: ValueId,
    defs: &BTreeMap<ValueId, &Instruction>,
) -> BoundExpr {
    if let Some(inst) = defs.get(&value).copied() {
        if matches!(
            inst.opcode.as_str(),
            "py.literal.list" | "py.literal.tuple" | "py.literal.set" | "py.literal.dict"
        ) {
            return BoundExpr::Constant(inst.args.len() as u64);
        }
    }
    if let Some(name) = value_name(function, value) {
        return BoundExpr::LenOf(name);
    }
    BoundExpr::unknown("iterable size is not established")
}

fn infer_bound_value(
    function: &FunctionIr,
    value: ValueId,
    outer_vars: &BTreeSet<String>,
    defs: &BTreeMap<ValueId, &Instruction>,
) -> BoundExpr {
    if let Some(constant) = value_int_literal(function, value) {
        return BoundExpr::Constant(constant.max(0) as u64);
    }
    if let Some(inst) = defs.get(&value).copied() {
        if inst.opcode == "py.call" {
            if let Some(symbol) = call_target_symbol(function, inst) {
                if symbol == "builtins.len" {
                    let args = call_actual_args(inst);
                    if let Some(first) = args.first().copied() {
                        if let Some(name) = value_name(function, first) {
                            return BoundExpr::LenOf(name);
                        }
                        if let Some(inner) = defs.get(&first).copied() {
                            if let Some(name) = value_name(function, inner.results[0]) {
                                return BoundExpr::LenOf(name);
                            }
                        }
                    }
                    return BoundExpr::unknown("len() argument name is not established");
                }
            }
        }
        if matches!(
            inst.opcode.as_str(),
            "py.bind_local" | "py.store_cell" | "py.store_global" | "py.store_class"
        ) {
            if let Some(arg) = inst.args.first().copied() {
                if let Some(constant) = value_int_literal(function, arg) {
                    // A local alias of a constant keeps the same bound.
                    let _ = constant;
                }
            }
        }
    }
    if let Some(name) = value_name(function, value) {
        if outer_vars.contains(&name) {
            BoundExpr::Dependent(name)
        } else {
            BoundExpr::Param(name)
        }
    } else {
        BoundExpr::unknown("iteration bound value is not symbolic")
    }
}

/// Extract the method name of a call whose callee is loaded through
/// `py.getattr_opaque`.
pub(crate) fn method_descriptor(
    function: &FunctionIr,
    call_inst: &Instruction,
    defs: &BTreeMap<ValueId, &Instruction>,
) -> Option<String> {
    let callee = call_inst.args.first().copied()?;
    let callee_inst = defs.get(&callee).copied()?;
    match callee_inst.opcode.as_str() {
        "py.getattr_opaque" => {
            let name_value = callee_inst.args.get(1).copied()?;
            value_name(function, name_value)
        }
        "py.name" | "py.load_global" | "py.load_global_or_builtin" | "py.load_builtin" => {
            value_name(function, callee_inst.results.first().copied()?)
        }
        _ => value_name(function, callee),
    }
}

pub(crate) fn callee_receiver(
    _function: &FunctionIr,
    callee: Option<ValueId>,
    defs: &BTreeMap<ValueId, &Instruction>,
) -> Option<ValueId> {
    let callee = callee?;
    let inst = defs.get(&callee).copied()?;
    if inst.opcode == "py.getattr_opaque" {
        inst.args.first().copied()
    } else {
        None
    }
}

/// Build a value-definition map once for the analyzer and loop extractor.
pub(crate) fn definition_map(function: &FunctionIr) -> BTreeMap<ValueId, &Instruction> {
    let mut defs = BTreeMap::new();
    for block in &function.blocks {
        for inst in &block.insts {
            for &result in &inst.results {
                defs.insert(result, inst);
            }
        }
    }
    defs
}

pub(crate) fn call_arguments(inst: &Instruction) -> &[ValueId] {
    call_actual_args(inst)
}

pub(crate) fn call_symbol(function: &FunctionIr, inst: &Instruction) -> Option<String> {
    call_target_symbol(function, inst)
}
