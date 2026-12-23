use crate::laws::norm::permits_rule;
use crate::{Error, LawSet, Level, RewriteWitness, N2_VERSION, N3_VERSION};
use sci_ir::*;
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Constant {
    Int(i128),
    Bool(bool),
}

impl Constant {
    fn record(&self) -> Json {
        match self {
            Self::Int(value) => json!(["int", value.to_string()]),
            Self::Bool(value) => json!(["bool", value]),
        }
    }
}

/// N3 rules authorized by a verified [`LawSet`]; see `laws::norm`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Gate {
    fold: bool,
    range: bool,
    commute: bool,
    discard: bool,
    branch: bool,
    phi: bool,
    bypass: bool,
    join: bool,
}

impl Gate {
    pub fn new(laws: &LawSet) -> Self {
        let allow = |rule| permits_rule(laws, rule);
        Self {
            fold: allow("n3.fold-primitive"),
            range: allow("n3.propagate-integer-interval"),
            commute: allow("n3.commute-integer-operands"),
            discard: allow("n3.discard-dead-primitive"),
            branch: allow("n3.remove-infeasible-branch"),
            phi: allow("n3.forward-reachable-phi"),
            bypass: allow("n3.bypass-empty-block"),
            join: allow("n3.join-linear-block"),
        }
    }

    fn allows(&self, rule: &str) -> bool {
        match rule {
            "n3.fold-primitive" => self.fold,
            "n3.propagate-integer-interval" => self.range,
            "n3.commute-integer-operands" => self.commute,
            "n3.discard-dead-primitive" => self.discard,
            "n3.remove-infeasible-branch" => self.branch,
            "n3.forward-reachable-phi" => self.phi,
            "n3.bypass-empty-block" => self.bypass,
            "n3.join-linear-block" => self.join,
            _ => false,
        }
    }
}

pub(crate) struct State<'a> {
    pub function: &'a FunctionIr,
    gate: Gate,
    pub blocks: BTreeMap<BlockId, Vec<InstId>>,
    pub insts: BTreeMap<InstId, &'a Instruction>,
    pub edges: BTreeMap<Id, CfgEdge>,
    pub values: BTreeMap<ValueId, &'a Value>,
    pub folds: BTreeMap<InstId, Constant>,
    pub ranges: BTreeMap<ValueId, ValueRange>,
    pub swapped: BTreeSet<InstId>,
    pub redirects: BTreeMap<ValueId, ValueId>,
    definitions: BTreeMap<ValueId, InstId>,
    expressions: BTreeMap<ExprId, &'a SymbolicExpr>,
    predicates: BTreeMap<ConstraintId, ExprId>,
    pdg_complete: bool,
}

impl<'a> State<'a> {
    pub fn new(function: &'a FunctionIr, gate: Gate) -> Self {
        let insts: BTreeMap<_, _> = function
            .blocks
            .iter()
            .flat_map(|block| &block.insts)
            .map(|inst| (inst.id, inst))
            .collect();
        let definitions: BTreeMap<_, _> = insts
            .values()
            .flat_map(|inst| inst.results.iter().map(|value| (*value, inst.id)))
            .collect();
        let dependencies: BTreeSet<_> = function
            .pdg
            .iter()
            .map(|edge| (edge.from, edge.to, edge.kind))
            .collect();
        // Validation supplies an exact DFG. Require its induced PDG data edges
        // and restrict scheduling to pure instructions in a common basic block.
        let pdg_complete = function.dfg.iter().all(|edge| {
            definitions
                .get(&edge.value)
                .is_none_or(|from| dependencies.contains(&(*from, edge.user, Dependence::Data)))
        }) && insts.values().all(|inst| pure(inst))
            && control_complete(function, &dependencies);
        Self {
            function,
            gate,
            blocks: function
                .blocks
                .iter()
                .map(|block| (block.id, block.insts.iter().map(|inst| inst.id).collect()))
                .collect(),
            insts,
            edges: function
                .cfg
                .iter()
                .map(|edge| (edge.id, edge.clone()))
                .collect(),
            values: function
                .values
                .iter()
                .map(|value| (value.id, value))
                .collect(),
            folds: BTreeMap::new(),
            ranges: BTreeMap::new(),
            swapped: BTreeSet::new(),
            redirects: BTreeMap::new(),
            definitions,
            expressions: crate::canonical::expressions(function),
            predicates: function
                .constraints
                .iter()
                .map(|constraint| (constraint.id, constraint.predicate))
                .collect(),
            pdg_complete,
        }
    }

    fn exact_expr(&self, value: ValueId) -> Option<&SymbolicExpr> {
        let Knowledge::Exact(id) = self.values[&value].expr else {
            return None;
        };
        self.expressions.get(&id).copied()
    }

    pub fn name(&self, value: ValueId) -> Option<&str> {
        self.exact_expr(value)?.literal.as_deref()
    }

    fn exact_type(&self, value: ValueId, atom: &str) -> bool {
        matches!(&self.values[&value].types, Knowledge::Exact(types)
            if !types.open && types.atoms.as_slice() == [atom])
    }

    pub fn literal(&self, value: ValueId) -> Option<Json> {
        let inst = self.insts[self.definitions.get(&value)?];
        if let Some(constant) = self.folds.get(&inst.id) {
            return Some(constant.record());
        }
        (inst.opcode == "py.literal" && pure(inst)).then_some(())?;
        self.constant(value).map(|constant| constant.record())
    }

    fn int_range(&self, value: ValueId) -> Option<(i128, i128)> {
        let value = self.representative(value);
        if let Some(Constant::Int(constant)) = self
            .definitions
            .get(&value)
            .and_then(|id| self.folds.get(id))
        {
            return Some((*constant, *constant));
        }
        if !self.exact_type(value, "builtins.int") {
            return None;
        }
        let range = match &self.values[&value].range {
            Knowledge::Exact(range) => range,
            _ => self.ranges.get(&value)?,
        };
        if range.repr != "bigint"
            || !range.finite
            || range.may_nan
            || range.may_neg_inf
            || range.may_pos_inf
            || range.may_neg_zero
        {
            return None;
        }
        let low = range.lower.as_deref()?.parse().ok()?;
        let high = range.upper.as_deref()?.parse().ok()?;
        if self
            .definitions
            .get(&value)
            .is_some_and(|id| self.insts[id].opcode == "py.literal")
        {
            let expr = self.exact_expr(value)?;
            if expr.op != "literal"
                || low != high
                || parse_integer(expr.literal.as_deref()?)? != low
            {
                return None;
            }
        }
        (low <= high).then_some((low, high))
    }

    fn constant(&self, value: ValueId) -> Option<Constant> {
        let value = self.representative(value);
        if let Some(constant) = self
            .definitions
            .get(&value)
            .and_then(|id| self.folds.get(id))
        {
            return Some(constant.clone());
        }
        if let Some((low, high)) = self.int_range(value) {
            return (low == high).then_some(Constant::Int(low));
        }
        if !self.exact_type(value, "builtins.bool") {
            return None;
        }
        let expr = self.exact_expr(value)?;
        if expr.op != "literal" {
            return None;
        }
        match expr.literal.as_deref()? {
            "true" | "True" => Some(Constant::Bool(true)),
            "false" | "False" => Some(Constant::Bool(false)),
            _ => None,
        }
    }

    fn alias_clear(&self, values: impl IntoIterator<Item = ValueId>) -> bool {
        let values: BTreeSet<_> = values.into_iter().collect();
        self.function.aliases.iter().all(|alias| {
            (!values.contains(&alias.left) && !values.contains(&alias.right))
                || matches!(
                    alias.fact,
                    Knowledge::Exact(AliasKind::Must | AliasKind::Disjoint)
                )
        })
    }

    fn safe_inputs(&self, values: &[ValueId]) -> bool {
        let mut pending = values.to_vec();
        let mut seen = BTreeSet::new();
        while let Some(value) = pending.pop() {
            let value = self.representative(value);
            if !seen.insert(value) {
                continue;
            }
            if let Some(id) = self.definitions.get(&value) {
                let inst = self.insts[id];
                if !pure(inst) || !inst.phi_inputs.is_empty() || !self.alias_clear([value]) {
                    return false;
                }
                pending.extend(&inst.args);
            }
        }
        true
    }

    fn active(&self, id: InstId) -> bool {
        self.blocks.values().any(|ids| ids.contains(&id))
    }

    fn expression_refs(
        &self,
        expression: ExprId,
        used: &mut BTreeSet<ValueId>,
        own: Option<ValueId>,
    ) {
        let mut pending = vec![expression];
        let mut seen = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if seen.insert(id) {
                let expr = self.expressions[&id];
                used.extend(expr.value.filter(|value| Some(*value) != own));
                pending.extend(&expr.args);
            }
        }
    }

    fn used(&self) -> BTreeSet<ValueId> {
        let mut used = BTreeSet::new();
        for edge in self.edges.values() {
            if let Some(guard) = edge.guard {
                self.expression_refs(self.predicates[&guard], &mut used, None);
            }
        }
        for &param in &self.function.params {
            if let Some(expr) = self.exact_expr(param) {
                self.expression_refs(expr.id, &mut used, Some(param));
            }
        }
        for inst in self.blocks.values().flatten().map(|id| self.insts[id]) {
            if !self.folds.contains_key(&inst.id) {
                used.extend(&inst.args);
                for &value in &inst.results {
                    if let Some(expr) = self.values[&value].expr.value() {
                        self.expression_refs(*expr, &mut used, Some(value));
                    }
                }
            }
            used.extend(
                inst.phi_inputs
                    .iter()
                    .filter(|input| self.edges.contains_key(&input.cfg_edge))
                    .map(|input| input.value),
            );
            for mutation in &inst.mutations {
                used.extend([mutation.target, mutation.before, mutation.after]);
                if let Some(guard) = mutation.guard {
                    self.expression_refs(self.predicates[&guard], &mut used, None);
                }
            }
            if let Some(allocation) = &inst.allocation {
                used.insert(allocation.object);
                if let Some(expr) = allocation.size_bytes.value() {
                    self.expression_refs(*expr, &mut used, None);
                }
            }
        }
        used.into_iter()
            .map(|value| self.representative(value))
            .collect()
    }

    pub fn representative(&self, mut value: ValueId) -> ValueId {
        while let Some(source) = self.redirects.get(&value) {
            value = *source;
        }
        value
    }
}

fn parse_integer(text: &str) -> Option<i128> {
    let text = text.replace('_', "");
    let (radix, digits) = match text.as_bytes() {
        [b'0', b'x' | b'X', ..] => (16, &text[2..]),
        [b'0', b'o' | b'O', ..] => (8, &text[2..]),
        [b'0', b'b' | b'B', ..] => (2, &text[2..]),
        _ => (10, text.as_str()),
    };
    i128::from_str_radix(digits, radix).ok()
}

fn control_complete(
    function: &FunctionIr,
    dependencies: &BTreeSet<(InstId, InstId, Dependence)>,
) -> bool {
    let blocks: BTreeMap<_, _> = function
        .blocks
        .iter()
        .map(|block| (block.id, block))
        .collect();
    let mut successors = BTreeMap::<_, Vec<_>>::new();
    for edge in &function.cfg {
        successors.entry(edge.from).or_default().extend(edge.to);
    }
    for edge in &function.cfg {
        let kind = match edge.kind {
            FlowKind::True | FlowKind::False | FlowKind::Yield | FlowKind::Resume => {
                Dependence::Control
            }
            FlowKind::Exception | FlowKind::Finally | FlowKind::Raise => Dependence::Exception,
            _ => continue,
        };
        let Some(source) = blocks[&edge.from].insts.last() else {
            continue;
        };
        let mut pending: Vec<_> = edge.to.into_iter().collect();
        let mut seen = BTreeSet::new();
        while let Some(next) = pending.pop() {
            if next != edge.from && seen.insert(next) {
                let target = blocks[&next];
                if target.insts.is_empty() {
                    pending.extend(successors.get(&next).into_iter().flatten().copied());
                } else if target
                    .insts
                    .iter()
                    .any(|inst| !dependencies.contains(&(source.id, inst.id, kind)))
                {
                    return false;
                }
            }
        }
    }
    true
}

pub(crate) fn pure(inst: &Instruction) -> bool {
    inst.effects.may == 0
        && inst.mutations.is_empty()
        && inst.allocation.is_none()
        && matches!(&inst.raises, Knowledge::Exact(types) if !types.open && types.atoms.is_empty())
}

fn movable(state: &State<'_>, id: InstId) -> bool {
    let inst = state.insts[&id];
    pure(inst)
        && state.alias_clear(inst.args.iter().chain(&inst.results).copied())
        && (inst.opcode != "py.literal"
            || inst
                .results
                .first()
                .is_some_and(|value| state.literal(*value).is_some()))
        && matches!(
            inst.opcode.as_str(),
            "py.literal"
                | "py.bind_local"
                | "py.none"
                | "py.truth"
                | "py.operator.+"
                | "py.operator.-"
                | "py.operator.*"
                | "py.not_operator"
        )
}

fn order(state: &State<'_>, block: BlockId) -> Vec<InstId> {
    let original = &state.blocks[&block];
    if !state.pdg_complete {
        return original.clone();
    }
    let mut sorted = Vec::new();
    let mut ranks: BTreeMap<_, _> = state
        .function
        .params
        .iter()
        .enumerate()
        .map(|(index, id)| (*id, index))
        .collect();
    for run in original.chunk_by(|left, right| movable(state, *left) && movable(state, *right)) {
        let remaining_ids: BTreeSet<_> = run.iter().copied().collect();
        let mut parents: BTreeMap<InstId, BTreeSet<InstId>> = BTreeMap::new();
        for edge in &state.function.pdg {
            if remaining_ids.contains(&edge.from) && remaining_ids.contains(&edge.to) {
                parents.entry(edge.to).or_default().insert(edge.from);
            }
        }
        let mut remaining = run.to_vec();
        let start = sorted.len();
        let checkpoint = ranks.clone();
        while !remaining.is_empty() {
            let next = remaining
                .iter()
                .enumerate()
                .filter(|(_, id)| parents.get(id).is_none_or(BTreeSet::is_empty))
                .min_by_key(|(_, id)| {
                    let inst = state.insts[id];
                    let args: Vec<_> = inst
                        .args
                        .iter()
                        .map(|arg| ranks.get(arg).copied().unwrap_or(*arg as usize))
                        .collect();
                    let literal = inst
                        .results
                        .first()
                        .and_then(|value| state.name(*value))
                        .filter(|_| inst.opcode == "py.literal");
                    (&inst.opcode, args, literal)
                })
                .map(|(index, _)| index);
            let Some(next) = next else {
                // A PDG cycle cannot be scheduled, even when the cycle is only
                // an artifact of an over-approximated dependence.
                sorted.truncate(start);
                ranks = checkpoint;
                for &id in run {
                    append_ranked(state, id, &mut ranks, &mut sorted);
                }
                break;
            };
            let id = remaining.remove(next);
            for down in parents.values_mut() {
                down.remove(&id);
            }
            append_ranked(state, id, &mut ranks, &mut sorted);
        }
    }
    sorted
}

fn append_ranked(
    state: &State<'_>,
    id: InstId,
    ranks: &mut BTreeMap<ValueId, usize>,
    sorted: &mut Vec<InstId>,
) {
    sorted.push(id);
    for value in &state.insts[&id].results {
        let rank = ranks.len();
        ranks.insert(*value, rank);
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Step {
    Order(BlockId, Vec<InstId>),
    Fold(InstId, Constant),
    Range(InstId, ValueId, ValueRange),
    Commute(InstId),
    Discard(InstId),
    Branch(BlockId, Id, BTreeSet<BlockId>),
    ResolvePhi(InstId, ValueId, ValueId),
    Bypass(BlockId, Id, Id),
    Join(BlockId, BlockId, Id),
}

impl Step {
    fn witness(&self, state: &State<'_>) -> RewriteWitness {
        let (rule_id, version, spans, facts): (_, _, Vec<_>, Vec<(&str, Json)>) = match self {
            Self::Order(block, ids) => (
                "n2.order-independent",
                N2_VERSION,
                state.blocks[block]
                    .iter()
                    .map(|id| &state.insts[id].span)
                    .collect(),
                vec![
                    ("block", json!(block)),
                    ("instructions", json!(ids)),
                    ("complete_data_pdg", json!(true)),
                ],
            ),
            Self::Fold(id, constant) => (
                "n3.fold-primitive",
                N3_VERSION,
                vec![&state.insts[id].span],
                vec![
                    ("instruction", json!(id)),
                    ("operands", json!(state.insts[id].args)),
                    (
                        "input_ranges",
                        json!(state.insts[id]
                            .args
                            .iter()
                            .map(|value| {
                                state
                                    .int_range(*value)
                                    .map(|(a, b)| [a.to_string(), b.to_string()])
                            })
                            .collect::<Vec<_>>()),
                    ),
                    ("value", constant.record()),
                ],
            ),
            Self::Range(id, result, range) => (
                "n3.propagate-integer-interval",
                N3_VERSION,
                vec![&state.insts[id].span],
                vec![
                    ("instruction", json!(id)),
                    ("result", json!(result)),
                    ("interval", json!(range)),
                ],
            ),
            Self::Commute(id) => (
                "n3.commute-integer-operands",
                N3_VERSION,
                vec![&state.insts[id].span],
                vec![
                    ("instruction", json!(id)),
                    ("operands", json!(state.insts[id].args)),
                ],
            ),
            Self::Discard(id) => (
                "n3.discard-dead-primitive",
                N3_VERSION,
                vec![&state.insts[id].span],
                vec![("instruction", json!(id)), ("users", json!([]))],
            ),
            Self::Branch(block, edge, dead) => (
                "n3.remove-infeasible-branch",
                N3_VERSION,
                state.blocks[block]
                    .last()
                    .iter()
                    .map(|id| &state.insts[id].span)
                    .chain(
                        dead.iter()
                            .flat_map(|block| &state.blocks[block])
                            .map(|id| &state.insts[id].span),
                    )
                    .collect(),
                vec![
                    ("block", json!(block)),
                    ("taken", json!(edge)),
                    ("unreachable", json!(dead)),
                ],
            ),
            Self::ResolvePhi(id, result, input) => (
                "n3.forward-reachable-phi",
                N3_VERSION,
                vec![&state.insts[id].span],
                vec![
                    ("instruction", json!(id)),
                    ("result", json!(result)),
                    ("input", json!(input)),
                ],
            ),
            Self::Bypass(block, incoming, outgoing) => (
                "n3.bypass-empty-block",
                N3_VERSION,
                vec![&state.function.span],
                vec![
                    ("block", json!(block)),
                    ("incoming", json!(incoming)),
                    ("outgoing", json!(outgoing)),
                ],
            ),
            Self::Join(block, target, edge) => (
                "n3.join-linear-block",
                N3_VERSION,
                state.blocks[block]
                    .last()
                    .iter()
                    .chain(state.blocks[target].first().iter())
                    .map(|id| &state.insts[id].span)
                    .collect(),
                vec![
                    ("block", json!(block)),
                    ("target", json!(target)),
                    ("edge", json!(edge)),
                ],
            ),
        };
        RewriteWitness {
            rule_id: rule_id.into(),
            version,
            spans: spans.into_iter().map(Into::into).collect(),
            substituted_facts: facts
                .into_iter()
                .map(|(key, value)| (key.into(), value))
                .collect(),
            assumptions: vec![],
        }
    }

    fn apply(self, state: &mut State<'_>) {
        match self {
            Self::Order(block, ids) => {
                state.blocks.insert(block, ids);
            }
            Self::Fold(id, value) => {
                state.folds.insert(id, value);
            }
            Self::Range(_, result, range) => {
                state.ranges.insert(result, range);
            }
            Self::Commute(id) => {
                state.swapped.insert(id);
            }
            Self::Discard(id) => {
                for instructions in state.blocks.values_mut() {
                    instructions.retain(|candidate| *candidate != id);
                }
            }
            Self::Branch(block, taken, dead) => {
                state.blocks.get_mut(&block).expect("existing branch").pop();
                state.blocks.retain(|block, _| !dead.contains(block));
                state.edges.retain(|id, edge| {
                    (edge.from != block || *id == taken)
                        && !dead.contains(&edge.from)
                        && edge.to.is_none_or(|to| !dead.contains(&to))
                });
                let edge = state.edges.get_mut(&taken).expect("existing taken edge");
                edge.kind = FlowKind::Normal;
                edge.guard = None;
            }
            Self::ResolvePhi(id, result, input) => {
                for instructions in state.blocks.values_mut() {
                    instructions.retain(|candidate| *candidate != id);
                }
                state.redirects.insert(result, input);
            }
            Self::Bypass(block, incoming, outgoing) => {
                state.blocks.remove(&block);
                let out = state
                    .edges
                    .remove(&outgoing)
                    .expect("existing outgoing edge");
                state
                    .edges
                    .get_mut(&incoming)
                    .expect("existing incoming edge")
                    .to = out.to;
            }
            Self::Join(block, target, edge) => {
                let instructions = state.blocks.remove(&target).expect("existing successor");
                state
                    .blocks
                    .get_mut(&block)
                    .expect("existing predecessor")
                    .extend(instructions);
                state.edges.remove(&edge);
                for edge in state.edges.values_mut().filter(|edge| edge.from == target) {
                    edge.from = block;
                }
            }
        }
    }
}

fn fold(state: &State<'_>, id: InstId) -> Option<Step> {
    let inst = state.insts.get(&id)?;
    let [result] = inst.results.as_slice() else {
        return None;
    };
    if state.folds.contains_key(&id)
        || !pure(inst)
        || !state.safe_inputs(&inst.args)
        || !state.alias_clear(inst.args.iter().copied().chain([*result]))
        || state.function.params.iter().any(|param| {
            !state.function.aliases.iter().any(|alias| {
                ((alias.left, alias.right) == (*param, *result)
                    || (alias.right, alias.left) == (*param, *result))
                    && alias.fact == Knowledge::Exact(AliasKind::Disjoint)
            })
        })
    {
        return None;
    }
    let constant = match (inst.opcode.as_str(), inst.args.as_slice()) {
        ("py.operator.+" | "py.operator.-" | "py.operator.*", [_, _]) => {
            let (low, high) = arithmetic_interval(state, inst)?;
            if low != high {
                return None;
            }
            Constant::Int(low)
        }
        ("py.truth" | "py.not_operator", [arg]) => {
            if !state.exact_type(*result, "builtins.bool") {
                return None;
            }
            let value = match (state.constant(*arg), inst.opcode.as_str()) {
                (Some(Constant::Bool(value)), _) => value,
                (_, "py.truth") => {
                    let (low, high) = state.int_range(*arg)?;
                    if low > 0 || high < 0 {
                        true
                    } else if low == 0 && high == 0 {
                        false
                    } else {
                        return None;
                    }
                }
                _ => return None,
            };
            Constant::Bool(value ^ (inst.opcode == "py.not_operator"))
        }
        _ => return None,
    };
    Some(Step::Fold(id, constant))
}

fn arithmetic_interval(state: &State<'_>, inst: &Instruction) -> Option<(i128, i128)> {
    let ([a, b], [result]) = (inst.args.as_slice(), inst.results.as_slice()) else {
        return None;
    };
    if !state.exact_type(*result, "builtins.int") {
        return None;
    }
    let (a_min, a_max) = state.int_range(*a)?;
    let (b_min, b_max) = state.int_range(*b)?;
    Some(match inst.opcode.as_str() {
        "py.operator.+" => (a_min.checked_add(b_min)?, a_max.checked_add(b_max)?),
        "py.operator.-" => (a_min.checked_sub(b_max)?, a_max.checked_sub(b_min)?),
        "py.operator.*" => {
            let mut products = [
                a_min.checked_mul(b_min)?,
                a_min.checked_mul(b_max)?,
                a_max.checked_mul(b_min)?,
                a_max.checked_mul(b_max)?,
            ];
            products.sort_unstable();
            (products[0], products[3])
        }
        _ => return None,
    })
}

fn range(state: &State<'_>, id: InstId) -> Option<Step> {
    let inst = state.insts[&id];
    let [result] = inst.results.as_slice() else {
        return None;
    };
    if state.int_range(*result).is_some() || !pure(inst) || !state.safe_inputs(&inst.args) {
        return None;
    }
    let (low, high) = arithmetic_interval(state, inst)?;
    Some(Step::Range(
        id,
        *result,
        ValueRange {
            repr: "bigint".into(),
            lower: Some(low.to_string()),
            upper: Some(high.to_string()),
            finite: true,
            may_nan: false,
            may_neg_inf: false,
            may_pos_inf: false,
            may_neg_zero: false,
        },
    ))
}

fn commute(state: &State<'_>, id: InstId, ranks: &BTreeMap<ValueId, usize>) -> Option<Step> {
    let inst = state.insts[&id];
    let [a, b] = inst.args.as_slice() else {
        return None;
    };
    if state.folds.contains_key(&id)
        || state.swapped.contains(&id)
        || !matches!(inst.opcode.as_str(), "py.operator.+" | "py.operator.*")
        || !pure(inst)
        || !state.safe_inputs(&inst.args)
        || !state.alias_clear(inst.args.iter().chain(&inst.results).copied())
        || ranks.get(&state.representative(*a))? <= ranks.get(&state.representative(*b))?
    {
        return None;
    }
    arithmetic_interval(state, inst)?;
    Some(Step::Commute(id))
}

fn value_ranks(state: &State<'_>) -> BTreeMap<ValueId, usize> {
    state
        .function
        .params
        .iter()
        .copied()
        .chain(
            crate::canonical::order_blocks(state)
                .iter()
                .flat_map(|block| &state.blocks[block])
                .flat_map(|inst| state.insts[inst].results.iter().copied()),
        )
        .enumerate()
        .map(|(index, id)| (id, index))
        .collect()
}

fn discard(state: &State<'_>, id: InstId, used: &BTreeSet<ValueId>) -> Option<Step> {
    let inst = state.insts[&id];
    let [value] = inst.results.as_slice() else {
        return None;
    };
    (pure(inst)
        && state.literal(*value).is_some()
        && !used.contains(value)
        && state.alias_clear([*value])
        && state
            .function
            .pdg
            .iter()
            .all(|edge| edge.from != id || edge.kind == Dependence::Data))
    .then_some(Step::Discard(id))
}

fn branch(state: &State<'_>, block: BlockId) -> Option<Step> {
    let inst = state.insts[state.blocks.get(&block)?.last()?];
    let [condition] = inst.args.as_slice() else {
        return None;
    };
    if inst.opcode != "py.branch"
        || !pure(inst)
        || !state.safe_inputs(&inst.args)
        || !state.alias_clear([*condition])
    {
        return None;
    }
    let Constant::Bool(truth) = state.constant(*condition)? else {
        return None;
    };
    let outgoing: Vec<_> = state
        .edges
        .values()
        .filter(|edge| edge.from == block)
        .collect();
    let [a, b] = outgoing.as_slice() else {
        return None;
    };
    let mut taken = None;
    let mut rejected = None;
    for edge in [a, b] {
        let op = match edge.kind {
            FlowKind::True => "py.truth",
            FlowKind::False => "py.falsy",
            _ => return None,
        };
        edge.to?;
        let predicate = state.expressions[&state.predicates[&edge.guard?]];
        let [arg] = predicate.args.as_slice() else {
            return None;
        };
        let term = state.expressions[arg];
        if predicate.op != op || term.op != "value" || term.value != Some(*condition) {
            return None;
        }
        if truth == (edge.kind == FlowKind::True) {
            taken = Some(edge.id);
        } else {
            rejected = Some(edge.id);
        }
    }
    let (taken, rejected) = (taken?, rejected?);
    let mut successors = BTreeMap::<_, Vec<_>>::new();
    for edge in state.edges.values().filter(|edge| edge.id != rejected) {
        successors.entry(edge.from).or_default().extend(edge.to);
    }
    let mut reachable = BTreeSet::new();
    let mut pending = vec![state.function.entry];
    while let Some(next) = pending.pop() {
        if reachable.insert(next) {
            pending.extend(successors.get(&next).into_iter().flatten().copied());
        }
    }
    let dead: BTreeSet<_> = state
        .blocks
        .keys()
        .filter(|id| !reachable.contains(id))
        .copied()
        .collect();
    if dead
        .iter()
        .flat_map(|block| &state.blocks[block])
        .any(|id| !crate::canonical::supported(state.insts[id]))
        || state.edges.values().any(|edge| {
            dead.contains(&edge.from)
                && !matches!(
                    edge.kind,
                    FlowKind::Normal | FlowKind::True | FlowKind::False | FlowKind::Return
                )
        })
    {
        return None;
    }
    Some(Step::Branch(block, taken, dead))
}

fn bypass(state: &State<'_>, block: BlockId) -> Option<Step> {
    if block == state.function.entry || !state.blocks.get(&block)?.is_empty() {
        return None;
    }
    let mut incoming = state.edges.values().filter(|edge| edge.to == Some(block));
    let mut outgoing = state.edges.values().filter(|edge| edge.from == block);
    let (before, after) = (incoming.next()?, outgoing.next()?);
    let to = after.to?;
    if incoming.next().is_some()
        || outgoing.next().is_some()
        || to == block
        || before.kind != FlowKind::Normal
        || after.kind != FlowKind::Normal
        || before.guard.is_some()
        || after.guard.is_some()
        || state.blocks[&to]
            .iter()
            .any(|id| state.insts[id].opcode == "phi")
    {
        return None;
    }
    Some(Step::Bypass(block, before.id, after.id))
}

fn resolve_phi(state: &State<'_>, id: InstId) -> Option<Step> {
    let inst = state.insts[&id];
    let [result] = inst.results.as_slice() else {
        return None;
    };
    if inst.opcode != "phi" || !pure(inst) || !state.alias_clear([*result]) {
        return None;
    }
    let mut inputs = inst
        .phi_inputs
        .iter()
        .filter(|input| state.edges.contains_key(&input.cfg_edge));
    let input = state.representative(inputs.next()?.value);
    if input == *result
        || inputs.any(|other| state.representative(other.value) != input)
        || state.function.aliases.iter().any(|alias| {
            let pair = (
                state.representative(alias.left),
                state.representative(alias.right),
            );
            (pair == (*result, input) || pair == (input, *result))
                && alias.fact == Knowledge::Exact(AliasKind::Disjoint)
        })
    {
        return None;
    }
    Some(Step::ResolvePhi(id, *result, input))
}

fn join(state: &State<'_>, block: BlockId) -> Option<Step> {
    let mut outgoing = state.edges.values().filter(|edge| edge.from == block);
    let edge = outgoing.next()?;
    let target = edge.to?;
    if target == block
        || outgoing.next().is_some()
        || edge.kind != FlowKind::Normal
        || edge.guard.is_some()
        || state
            .edges
            .values()
            .any(|other| other.to == Some(target) && other.id != edge.id)
        || state.blocks[&target]
            .iter()
            .any(|id| state.insts[id].opcode == "phi")
    {
        return None;
    }
    Some(Step::Join(block, target, edge.id))
}

fn next_n3(state: &State<'_>) -> Option<Step> {
    let gate = state.gate;
    let ids = crate::canonical::order_blocks(state);
    let insts = || ids.iter().flat_map(|id| &state.blocks[id]).copied();
    gate.fold
        .then(|| insts().find_map(|id| fold(state, id)))
        .flatten()
        .or_else(|| {
            gate.range
                .then(|| insts().find_map(|id| range(state, id)))
                .flatten()
        })
        .or_else(|| {
            gate.commute
                .then(|| {
                    let ranks = value_ranks(state);
                    insts().find_map(|id| commute(state, id, &ranks))
                })
                .flatten()
        })
        .or_else(|| {
            gate.branch
                .then(|| ids.iter().find_map(|id| branch(state, *id)))
                .flatten()
        })
        .or_else(|| {
            gate.phi
                .then(|| insts().find_map(|id| resolve_phi(state, id)))
                .flatten()
        })
        .or_else(|| {
            gate.discard
                .then(|| {
                    let used = state.used();
                    insts().find_map(|id| discard(state, id, &used))
                })
                .flatten()
        })
        .or_else(|| {
            gate.bypass
                .then(|| ids.iter().find_map(|id| bypass(state, *id)))
                .flatten()
        })
        .or_else(|| {
            gate.join
                .then(|| ids.iter().find_map(|id| join(state, *id)))
                .flatten()
        })
}

const MAX_STEPS: usize = 1024;

pub(crate) fn generate(state: &mut State<'_>, level: Level, witnesses: &mut Vec<RewriteWitness>) {
    if level == Level::N2 {
        for block in crate::canonical::order_blocks(state) {
            let ids = order(state, block);
            if ids != state.blocks[&block] {
                let step = Step::Order(block, ids);
                witnesses.push(step.witness(state));
                step.apply(state);
            }
        }
    } else if level == Level::N3 {
        for _ in 0..MAX_STEPS {
            let Some(step) = next_n3(state) else { break };
            witnesses.push(step.witness(state));
            step.apply(state);
        }
    }
}

pub(crate) fn replay(
    state: &mut State<'_>,
    level: Level,
    witnesses: &[RewriteWitness],
) -> Result<(), Error> {
    let mut ordered = BTreeSet::new();
    let mut n3_started = false;
    let mut n3_count = 0;
    for (index, witness) in witnesses.iter().enumerate() {
        let operand = |key| {
            witness
                .substituted_facts
                .get(key)?
                .as_u64()
                .and_then(|id| u32::try_from(id).ok())
        };
        let step = match (level, witness.rule_id.as_str()) {
            (Level::N2 | Level::N3, "n2.order-independent") if !n3_started => operand("block")
                .filter(|block| state.blocks.contains_key(block) && ordered.insert(*block))
                .and_then(|block| {
                    let new = order(state, block);
                    (new != state.blocks[&block]).then_some(Step::Order(block, new))
                }),
            (Level::N3, rule) if n3_count < MAX_STEPS => {
                if !n3_started
                    && state
                        .blocks
                        .keys()
                        .any(|&id| order(state, id) != state.blocks[&id])
                {
                    return Err(Error::InvalidWitness(index));
                }
                n3_started = true;
                n3_count += 1;
                // A witness for a rule the verified laws do not authorize
                // never replays, whatever its substituted facts.
                if !state.gate.allows(rule) {
                    return Err(Error::InvalidWitness(index));
                }
                match rule {
                    "n3.fold-primitive" => operand("instruction")
                        .filter(|id| state.active(*id))
                        .and_then(|id| fold(state, id)),
                    "n3.propagate-integer-interval" => operand("instruction")
                        .filter(|id| state.active(*id))
                        .and_then(|id| range(state, id)),
                    "n3.commute-integer-operands" => operand("instruction")
                        .filter(|id| state.active(*id))
                        .and_then(|id| commute(state, id, &value_ranks(state))),
                    "n3.discard-dead-primitive" => operand("instruction")
                        .filter(|id| state.active(*id))
                        .and_then(|id| discard(state, id, &state.used())),
                    "n3.remove-infeasible-branch" => {
                        operand("block").and_then(|id| branch(state, id))
                    }
                    "n3.forward-reachable-phi" => operand("instruction")
                        .filter(|id| state.active(*id))
                        .and_then(|id| resolve_phi(state, id)),
                    "n3.bypass-empty-block" => operand("block").and_then(|id| bypass(state, id)),
                    "n3.join-linear-block" => operand("block").and_then(|id| join(state, id)),
                    _ => None,
                }
            }
            _ => None,
        };
        let step = step
            .filter(|step| step.witness(state) == *witness)
            .ok_or(Error::InvalidWitness(index))?;
        step.apply(state);
    }
    // A trace missing a canonical rewrite must not certify its result by
    // substituting different canonical bytes.
    if (level != Level::N1
        && !n3_started
        && state
            .blocks
            .keys()
            .any(|&id| order(state, id) != state.blocks[&id]))
        || (level == Level::N3 && n3_count < MAX_STEPS && next_n3(state).is_some())
    {
        return Err(Error::InvalidWitness(witnesses.len()));
    }
    Ok(())
}
