#![allow(dead_code)]

use sci_frontend_py::lower_python;
use sci_ir::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum FixtureSort {
    Int,
    Bool,
}

impl FixtureSort {
    pub fn atom(self) -> &'static str {
        match self {
            Self::Int => "builtins.int",
            Self::Bool => "builtins.bool",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Fixture {
    pub name: String,
    pub category: String,
    pub expected_equivalent: bool,
    pub contract: Option<Vec<FixtureSort>>,
    pub source: String,
    pub module: ModuleIr,
    pub left_id: FnId,
    pub right_id: FnId,
}

pub fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/egraph")
}

fn parse_contract(text: &str) -> Option<Vec<FixtureSort>> {
    if text == "none" {
        return None;
    }
    let (params, _returns) = text.split_once("->")?;
    let mut sorts = Vec::new();
    for item in params.split(',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        sorts.push(match item {
            "int" => FixtureSort::Int,
            "bool" => FixtureSort::Bool,
            _ => return None,
        });
    }
    Some(sorts)
}

pub fn load_fixtures() -> Vec<Fixture> {
    let mut paths: Vec<_> = std::fs::read_dir(fixture_dir())
        .expect("fixtures/egraph exists")
        .map(|entry| entry.expect("readable dir entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "py"))
        .collect();
    paths.sort();
    let mut fixtures = Vec::new();
    for path in paths {
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .expect("utf-8 fixture name")
            .to_owned();
        let source = std::fs::read_to_string(&path).expect("utf-8 fixture");
        let mut category = String::new();
        let mut expected_equivalent = None;
        let mut contract = None;
        let mut has_contract = false;
        for line in source.lines() {
            let Some(meta) = line.strip_prefix("# egraph-") else {
                if !line.starts_with('#') {
                    break;
                }
                continue;
            };
            let Some((key, value)) = meta.split_once(':') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "category" => category = value.to_owned(),
                "expected" => {
                    expected_equivalent = match value {
                        "equivalent" => Some(true),
                        "non_equivalent" => Some(false),
                        other => panic!("fixture {name}: invalid expected {other}"),
                    }
                }
                "contract" => {
                    has_contract = true;
                    contract = parse_contract(value);
                }
                "version" => {}
                _ => {}
            }
        }
        assert!(has_contract, "fixture {name}: missing contract metadata");
        let mut module = lower_python(&format!("{name}.py"), &source);
        assert_eq!(
            module.functions.len(),
            3,
            "fixture {name}: expected module + two function definitions"
        );
        let left_id = module.functions[1].id;
        let right_id = module.functions[2].id;
        if let Some(sorts) = &contract {
            certify_function(&mut module, left_id, sorts, &source);
            certify_function(&mut module, right_id, sorts, &source);
        }
        module
            .validate()
            .unwrap_or_else(|errors| panic!("fixture {name}: invalid IR: {errors:?}"));
        let expected = expected_equivalent
            .unwrap_or_else(|| panic!("fixture {name}: missing expected metadata"));
        fixtures.push(Fixture {
            name,
            category,
            expected_equivalent: expected,
            contract,
            source,
            module,
            left_id,
            right_id,
        });
    }
    fixtures
}

fn atom(sort: FixtureSort) -> TypeSet {
    TypeSet::closed([sort.atom()])
}

fn sort_of(types: &Knowledge<TypeSet>) -> Option<FixtureSort> {
    let Knowledge::Exact(types) = types else {
        return None;
    };
    if types.open || types.atoms.len() != 1 {
        return None;
    }
    match types.atoms[0].as_str() {
        "builtins.int" => Some(FixtureSort::Int),
        "builtins.bool" => Some(FixtureSort::Bool),
        _ => None,
    }
}

fn widening_origin(origin: &UnknownOrigin) -> UnknownOrigin {
    let mut clone = origin.clone();
    clone.kind = OriginKind::Widening;
    clone.effects = EffectMask::NONE;
    clone
}

fn span_text<'a>(source: &'a str, span: &Span) -> Option<&'a str> {
    source.get(usize::try_from(span.start).ok()?..usize::try_from(span.end).ok()?)
}

pub fn certify_function(
    module: &mut ModuleIr,
    fn_id: FnId,
    contract: &[FixtureSort],
    source: &str,
) {
    let Some(function) = module.functions.iter_mut().find(|f| f.id == fn_id) else {
        panic!("missing function {fn_id}");
    };
    assert_eq!(
        function.params.len(),
        contract.len(),
        "contract arity mismatch for function {fn_id}"
    );
    for (param, sort) in function.params.iter().zip(contract) {
        let value = function
            .values
            .iter_mut()
            .find(|value| value.id == *param)
            .expect("param value");
        value.types = Knowledge::Exact(atom(*sort));
        // Ranges are not needed by arbitrary-precision integer identities.
        if sort == &FixtureSort::Int {
            value.range = Knowledge::Approx(ValueRange {
                repr: "bigint".into(),
                lower: None,
                upper: None,
                finite: false,
                may_nan: false,
                may_neg_inf: false,
                may_pos_inf: false,
                may_neg_zero: false,
            });
        }
    }
    let widening = function
        .unknowns
        .iter()
        .find(|origin| origin.kind == OriginKind::Widening)
        .cloned()
        .expect("widening origin");
    let mut certified: BTreeSet<InstId> = BTreeSet::new();
    let mut transformed: BTreeSet<InstId> = BTreeSet::new();
    let mut removed_values: BTreeSet<ValueId> = BTreeSet::new();
    let mut changed = true;
    while changed {
        changed = false;
        let mut value_sorts: BTreeMap<ValueId, FixtureSort> = function
            .values
            .iter()
            .filter_map(|value| sort_of(&value.types).map(|sort| (value.id, sort)))
            .collect();
        for value in &function.values {
            if function.params.contains(&value.id) {
                if let Some(sort) = contract.get(
                    function
                        .params
                        .iter()
                        .position(|param| *param == value.id)
                        .unwrap(),
                ) {
                    value_sorts.insert(value.id, *sort);
                }
            }
        }
        for block in &mut function.blocks {
            for inst in &mut block.insts {
                if certified.contains(&inst.id) {
                    continue;
                }
                let opcode = inst.opcode.clone();
                let mut new_opcode: Option<&'static str> = None;
                let mut result_sort: Option<FixtureSort> = None;
                let expected_args: usize;
                match opcode.as_str() {
                    "mem.state" | "py.unbound" | "py.pass" => {
                        certified.insert(inst.id);
                        continue;
                    }
                    "py.literal" => {
                        certified.insert(inst.id);
                        continue;
                    }
                    "py.bind_local" => {
                        let Some(arg) = inst.args.first().copied() else {
                            continue;
                        };
                        let Some(sort) = value_sorts.get(&arg).copied() else {
                            continue;
                        };
                        result_sort = Some(sort);
                        expected_args = 1;
                    }
                    "phi" => {
                        if inst.phi_inputs.is_empty() {
                            continue;
                        }
                        let mut sorts = BTreeSet::new();
                        let mut ready = true;
                        for input in &inst.phi_inputs {
                            if let Some(sort) = value_sorts.get(&input.value) {
                                sorts.insert(*sort);
                            } else {
                                ready = false;
                            }
                        }
                        if !ready || sorts.len() != 1 {
                            continue;
                        }
                        result_sort = sorts.into_iter().next();
                        expected_args = 0;
                    }
                    "py.branch" => {
                        let Some(arg) = inst.args.first().copied() else {
                            continue;
                        };
                        if value_sorts.get(&arg) != Some(&FixtureSort::Bool) {
                            continue;
                        }
                        expected_args = 1;
                    }
                    "py.return" => {
                        let Some(arg) = inst.args.first().copied() else {
                            continue;
                        };
                        if !value_sorts.contains_key(&arg) {
                            continue;
                        }
                        expected_args = 1;
                    }
                    "py.operator.+" | "py.operator.-" | "py.operator.*" => {
                        if inst.args.len() < 2 {
                            continue;
                        }
                        if value_sorts.get(&inst.args[0]) != Some(&FixtureSort::Int)
                            || value_sorts.get(&inst.args[1]) != Some(&FixtureSort::Int)
                        {
                            continue;
                        }
                        result_sort = Some(FixtureSort::Int);
                        expected_args = 2;
                    }
                    "py.comparison_operator" => {
                        if inst.args.len() < 2 {
                            continue;
                        }
                        let text = span_text(source, &inst.span).unwrap_or_default();
                        let Some(operator) = (if text.contains("!=") {
                            Some("py.operator.!=")
                        } else if text.contains("==") {
                            Some("py.operator.==")
                        } else {
                            None
                        }) else {
                            continue;
                        };
                        let left = value_sorts.get(&inst.args[0]).copied();
                        let right = value_sorts.get(&inst.args[1]).copied();
                        if left.is_none() || left != right {
                            continue;
                        }
                        new_opcode = Some(operator);
                        result_sort = Some(FixtureSort::Bool);
                        expected_args = 2;
                    }
                    "py.truth" | "py.not_operator" => {
                        if inst.args.is_empty() {
                            continue;
                        }
                        if value_sorts.get(&inst.args[0]) != Some(&FixtureSort::Bool) {
                            continue;
                        }
                        result_sort = Some(FixtureSort::Bool);
                        expected_args = 1;
                    }
                    _ => continue,
                }
                if inst.args.len() < expected_args {
                    continue;
                }
                if let Some(opcode) = new_opcode {
                    inst.opcode = opcode.to_owned();
                }
                let was_multi_result = inst.results.len() > 1;
                if let Some(sort) = result_sort {
                    inst.results.truncate(1);
                    let reset_fact = opcode.starts_with("py.operator.")
                        || opcode == "py.truth"
                        || opcode == "py.not_operator"
                        || opcode == "py.comparison_operator";
                    if let Some(result) = inst.results.first().copied() {
                        if let Some(value) = function.values.iter_mut().find(|v| v.id == result) {
                            value.types = Knowledge::Exact(atom(sort));
                            if reset_fact {
                                value.range = Knowledge::Unknown(widening_origin(&widening));
                                value.expr = Knowledge::Unknown(widening_origin(&widening));
                            } else if sort == FixtureSort::Int {
                                value.range = Knowledge::Unknown(widening_origin(&widening));
                            }
                        }
                    }
                }
                if was_multi_result {
                    transformed.insert(inst.id);
                }
                inst.args.truncate(expected_args);
                if inst.opcode != "phi" {
                    inst.phi_inputs.clear();
                }
                inst.effects = EffectMask::NONE;
                inst.mutations.clear();
                inst.allocation = None;
                inst.raises = Knowledge::Exact(TypeSet::closed(Vec::<String>::new()));
                certified.insert(inst.id);
                changed = true;
            }
        }
        // Compute values that have no defining instruction (removed second results).
        let defined: BTreeSet<ValueId> = function
            .blocks
            .iter()
            .flat_map(|block| &block.insts)
            .flat_map(|inst| inst.results.iter().copied())
            .chain(function.params.iter().copied())
            .collect();
        removed_values.extend(
            function
                .values
                .iter()
                .map(|value| value.id)
                .filter(|value| !defined.contains(value)),
        );
    }
    // Remove dead hidden-state phis (memory/unbound/cell frame entries) that
    // are not consumed by any observable instruction or branch guard.
    let expressions: BTreeMap<ExprId, &SymbolicExpr> = function
        .expressions
        .iter()
        .map(|expr| (expr.id, expr))
        .collect();
    let constraints: BTreeMap<ConstraintId, &Constraint> = function
        .constraints
        .iter()
        .map(|constraint| (constraint.id, constraint))
        .collect();
    loop {
        let mut used: BTreeSet<ValueId> = BTreeSet::new();
        for block in &function.blocks {
            for inst in &block.insts {
                used.extend(inst.args.iter().copied());
                used.extend(inst.phi_inputs.iter().map(|input| input.value));
            }
        }
        let mut pending_guard_values: Vec<ValueId> = Vec::new();
        for edge in &function.cfg {
            if let Some(guard) = edge.guard {
                if let Some(constraint) = constraints.get(&guard) {
                    let mut stack = vec![constraint.predicate];
                    while let Some(expr_id) = stack.pop() {
                        if let Some(expr) = expressions.get(&expr_id) {
                            if let Some(value) = expr.value {
                                pending_guard_values.push(value);
                            }
                            stack.extend(expr.args.iter().copied());
                        }
                    }
                }
            }
        }
        used.extend(pending_guard_values);
        let mut dead_insts = Vec::new();
        let mut dead_values = Vec::new();
        for block in &function.blocks {
            for inst in &block.insts {
                if inst.opcode == "phi" {
                    if let Some(result) = inst.results.first() {
                        if !used.contains(result) {
                            dead_insts.push(inst.id);
                            dead_values.push(*result);
                        }
                    }
                }
            }
        }
        if dead_insts.is_empty() {
            break;
        }
        for block in &mut function.blocks {
            block.insts.retain(|inst| !dead_insts.contains(&inst.id));
        }
        for value in dead_values {
            removed_values.insert(value);
        }
    }
    // Ensure every instruction is certified with supported pure opcode.
    let all_certified = function
        .blocks
        .iter()
        .flat_map(|block| &block.insts)
        .all(|inst| certified.contains(&inst.id));
    assert!(
        all_certified,
        "uncertified instructions in fixture function {fn_id}"
    );
    // Also ensure that no multi-result dynamic operator remains: all transformed op instructions have one result.
    let mut removed: BTreeSet<ValueId> = removed_values;
    for block in &function.blocks {
        for inst in &block.insts {
            if inst.opcode.starts_with("py.operator.")
                || inst.opcode == "py.truth"
                || inst.opcode == "py.not_operator"
            {
                assert!(inst.results.len() <= 1, "operator still has memory result");
            }
        }
    }
    // But the second memory results were never recorded as removed if we truncated before
    // recording; find any value not defined now.
    let defined: BTreeSet<ValueId> = function
        .blocks
        .iter()
        .flat_map(|block| &block.insts)
        .flat_map(|inst| inst.results.iter().copied())
        .chain(function.params.iter().copied())
        .collect();
    for value in &function.values {
        if !defined.contains(&value.id) {
            removed.insert(value.id);
        }
    }
    function.values.retain(|value| !removed.contains(&value.id));
    // Update aliases to keep only live endpoints.
    let live: BTreeSet<ValueId> = function.values.iter().map(|value| value.id).collect();
    function
        .aliases
        .retain(|alias| live.contains(&alias.left) && live.contains(&alias.right));
    // Filter expressions that reference removed values or expressions.
    let mut removed_exprs: BTreeSet<ExprId> = function
        .expressions
        .iter()
        .filter(|expr| expr.value.is_some_and(|value| !live.contains(&value)))
        .map(|expr| expr.id)
        .collect();
    loop {
        let before = removed_exprs.len();
        let newly: Vec<ExprId> = function
            .expressions
            .iter()
            .filter(|expr| expr.args.iter().any(|arg| removed_exprs.contains(arg)))
            .map(|expr| expr.id)
            .collect();
        removed_exprs.extend(newly);
        if removed_exprs.len() == before {
            break;
        }
    }
    function
        .expressions
        .retain(|expr| !removed_exprs.contains(&expr.id));
    // Clean origins: dynamic operator origins become widening facts, references to removed values dropped.
    let certified_insts: BTreeSet<InstId> = transformed.clone();
    for origin in &mut function.unknowns {
        origin.effects = EffectMask::NONE;
        origin.operands.retain(|value| live.contains(value));
        origin.results.retain(|value| live.contains(value));
        if origin.kind == OriginKind::DynamicCall
            && origin
                .inst
                .is_some_and(|inst| certified_insts.contains(&inst))
        {
            origin.kind = OriginKind::Widening;
            origin.reason = "pure exact contract certified for egraph fixture".into();
        }
    }
    function.unknowns.retain(|origin| {
        origin.inst.is_none_or(|inst| {
            function
                .blocks
                .iter()
                .flat_map(|block| &block.insts)
                .any(|candidate| candidate.id == inst)
        })
    });
    // Remove exception-only edges introduced by dynamic operators.
    let removed_edges: BTreeSet<Id> = function
        .cfg
        .iter()
        .filter(|edge| edge.kind == FlowKind::Exception)
        .map(|edge| edge.id)
        .collect();
    function
        .cfg
        .retain(|edge| !removed_edges.contains(&edge.id));
    for block in &mut function.blocks {
        for inst in &mut block.insts {
            inst.phi_inputs
                .retain(|input| !removed_edges.contains(&input.cfg_edge));
        }
    }
    // Rebuild DFG from args and phi inputs.
    let mut dfg = Vec::new();
    for block in &function.blocks {
        for inst in &block.insts {
            let args = inst.args.iter().map(|value| (*value, None));
            let phis = inst
                .phi_inputs
                .iter()
                .map(|input| (input.value, Some(input.cfg_edge)));
            for (operand, (value, via)) in args.chain(phis).enumerate() {
                dfg.push(DfgEdge {
                    value,
                    user: inst.id,
                    operand: operand as u32,
                    via,
                });
            }
        }
    }
    function.dfg = dfg;
    // Rebuild PDG data + control edges.
    let mut definitions: BTreeMap<ValueId, InstId> = BTreeMap::new();
    for block in &function.blocks {
        for inst in &block.insts {
            for result in &inst.results {
                definitions.insert(*result, inst.id);
            }
        }
    }
    let mut pdg = BTreeSet::new();
    for block in &function.blocks {
        for inst in &block.insts {
            for input in &inst.phi_inputs {
                if let Some(&from) = definitions.get(&input.value) {
                    pdg.insert((from, inst.id, Dependence::Data));
                }
            }
            for arg in &inst.args {
                if let Some(&from) = definitions.get(arg) {
                    pdg.insert((from, inst.id, Dependence::Data));
                }
            }
        }
    }
    let blocks: BTreeMap<BlockId, &Block> = function
        .blocks
        .iter()
        .map(|block| (block.id, block))
        .collect();
    let outgoing: BTreeMap<BlockId, Vec<&CfgEdge>> = {
        let mut map: BTreeMap<BlockId, Vec<&CfgEdge>> = BTreeMap::new();
        for edge in &function.cfg {
            map.entry(edge.from).or_default().push(edge);
        }
        map
    };
    for block in &function.blocks {
        let Some(source_inst) = block.insts.last() else {
            continue;
        };
        for edge in outgoing.get(&block.id).into_iter().flatten() {
            let dependence = match edge.kind {
                FlowKind::True | FlowKind::False => Dependence::Control,
                _ => continue,
            };
            let Some(to) = edge.to else {
                continue;
            };
            let mut pending = vec![to];
            let mut seen = BTreeSet::new();
            while let Some(next) = pending.pop() {
                if next == block.id || !seen.insert(next) {
                    continue;
                }
                let target = blocks[&next];
                for inst in &target.insts {
                    pdg.insert((source_inst.id, inst.id, dependence));
                }
                if target.insts.is_empty() {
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
    function.pdg = pdg
        .into_iter()
        .map(|(from, to, kind)| PdgEdge { from, to, kind })
        .collect();
}
