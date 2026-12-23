use crate::*;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::path::{Component, Path};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ValidationError {
    pub function: Option<FnId>,
    pub message: String,
}

impl fmt::Display for ValidationError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(function) = self.function {
            write!(out, "function {function}: ")?;
        }
        out.write_str(&self.message)
    }
}

impl std::error::Error for ValidationError {}

fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_span(span: &Span) -> bool {
    span.start <= span.end && span.end <= 9_007_199_254_740_991
}

fn unique<T: Ord>(items: impl IntoIterator<Item = T>) -> bool {
    let mut seen = BTreeSet::new();
    items.into_iter().all(|item| seen.insert(item))
}

#[derive(Default)]
struct Validator {
    errors: Vec<ValidationError>,
    function: Option<FnId>,
}

impl Validator {
    fn check(&mut self, valid: bool, message: impl FnOnce() -> String) {
        if !valid {
            self.errors.push(ValidationError {
                function: self.function,
                message: message(),
            });
        }
    }

    fn table<'a, K: Ord, T>(
        &mut self,
        items: impl IntoIterator<Item = &'a T>,
        key: impl Fn(&'a T) -> K,
        table: &str,
    ) -> BTreeMap<K, &'a T> {
        let mut map = BTreeMap::new();
        for item in items {
            self.check(map.insert(key(item), item).is_none(), || {
                format!("duplicate {table} ID")
            });
        }
        map
    }
}

pub fn validate(module: &ModuleIr) -> Result<(), Vec<ValidationError>> {
    let mut validator = Validator::default();
    validator.check(
        matches!(module.schema_version, SCHEMA_VERSION | SCHEMA_VERSION_V2),
        || "unsupported schema version".into(),
    );
    let files = validator.table(&module.files, |file| file.id, "file");
    let functions = validator.table(&module.functions, |function| function.id, "function");
    validator.check(unique(module.files.iter().map(|file| &file.path)), || {
        "duplicate file path".into()
    });
    for file in &module.files {
        let path = Path::new(&file.path);
        validator.check(
            is_digest(&file.digest)
                && !file.path.is_empty()
                && !file.path.contains(['\0', '\\'])
                && path
                    .components()
                    .all(|part| matches!(part, Component::Normal(_))),
            || format!("invalid source file {}", file.id),
        );
    }
    let mut symbols = BTreeSet::new();
    for function in &module.functions {
        validator.function = Some(function.id);
        validator.check(
            files.contains_key(&function.span.file) && is_span(&function.span),
            || "invalid function span".into(),
        );
        for origin in &function.unknowns {
            validator.check(symbols.insert(&origin.id), || {
                format!("duplicate or colliding symbol {}", origin.id)
            });
        }
        validator.function(function, &functions);
    }
    if validator.errors.is_empty() {
        Ok(())
    } else {
        Err(validator.errors)
    }
}

#[derive(Default)]
struct Definitions {
    params: BTreeSet<ValueId>,
    results: BTreeMap<ValueId, (BlockId, usize)>,
}

struct Graph<'a> {
    edges: BTreeMap<Id, &'a CfgEdge>,
    incoming: BTreeMap<BlockId, Vec<&'a CfgEdge>>,
    dominance_intervals: BTreeMap<BlockId, (usize, usize)>,
}

impl Graph<'_> {
    fn dominates(
        &self,
        definitions: &Definitions,
        value: ValueId,
        block: BlockId,
        index: usize,
    ) -> bool {
        definitions.params.contains(&value)
            || definitions
                .results
                .get(&value)
                .is_some_and(|&(producer, position)| {
                    if producer == block {
                        position < index
                    } else {
                        self.dominance_intervals
                            .get(&producer)
                            .zip(self.dominance_intervals.get(&block))
                            .is_some_and(|(&(begin, end), &(position, _))| {
                                (begin..end).contains(&position)
                            })
                    }
                })
    }
}

impl Validator {
    fn graph<'a>(
        &mut self,
        function: &'a FunctionIr,
        blocks: &BTreeMap<BlockId, &Block>,
    ) -> Graph<'a> {
        let edges = self.table(&function.cfg, |edge| edge.id, "CFG edge");
        let mut incoming = BTreeMap::<_, Vec<_>>::new();
        let mut outgoing = BTreeMap::<_, Vec<_>>::new();
        for edge in &function.cfg {
            self.check(
                blocks.contains_key(&edge.from)
                    && edge.to.is_none_or(|to| blocks.contains_key(&to)),
                || format!("invalid endpoints of CFG edge {}", edge.id),
            );
            if let Some(to) = edge.to.filter(|to| blocks.contains_key(to)) {
                outgoing.entry(edge.from).or_default().push(to);
                incoming.entry(to).or_default().push(edge);
            }
        }
        self.check(
            blocks.contains_key(&function.entry) && !incoming.contains_key(&function.entry),
            || "invalid CFG entry".into(),
        );
        let dominators = dominance_intervals(function.entry, &outgoing, &incoming);
        self.check(
            dominators.len() == blocks.len() && dominators.keys().all(|id| blocks.contains_key(id)),
            || "unreachable CFG block".into(),
        );
        Graph {
            edges,
            incoming,
            dominance_intervals: dominators,
        }
    }

    fn function(&mut self, function: &FunctionIr, functions: &BTreeMap<FnId, &FunctionIr>) {
        let blocks = self.table(&function.blocks, |block| block.id, "block");
        let values = self.table(&function.values, |value| value.id, "value");
        let instructions = self.table(
            function.blocks.iter().flat_map(|block| &block.insts),
            |inst| inst.id,
            "instruction",
        );
        let expressions = self.table(&function.expressions, |expr| expr.id, "expression");
        let constraints = self.table(&function.constraints, |item| item.id, "constraint");
        let assumptions = self.table(&function.assumptions, |item| item.id, "assumption");
        let unknowns = self.table(&function.unknowns, |item| &item.id, "unknown origin");
        let dependencies = self.table(
            &function.external_deps,
            |item| item.id,
            "external dependency",
        );
        let facts = Facts {
            assumptions,
            unknowns,
        };
        let graph = self.graph(function, &blocks);
        let mut definitions = Definitions::default();
        for &param in &function.params {
            self.check(
                values.contains_key(&param) && definitions.params.insert(param),
                || format!("invalid parameter {param}"),
            );
        }
        for block in &function.blocks {
            for (index, inst) in block.insts.iter().enumerate() {
                for &value in &inst.results {
                    self.check(
                        values.contains_key(&value)
                            && !definitions.params.contains(&value)
                            && definitions
                                .results
                                .insert(value, (block.id, index))
                                .is_none(),
                        || format!("invalid or repeated definition of value {value}"),
                    );
                }
            }
        }
        self.check(
            values.len() == definitions.params.len() + definitions.results.len(),
            || "value without definition".into(),
        );
        let mut operands = BTreeSet::new();
        for block in &function.blocks {
            let mut past_phi = false;
            for (index, inst) in block.insts.iter().enumerate() {
                let dominates = |value| graph.dominates(&definitions, value, block.id, index);
                self.check(
                    !inst.opcode.is_empty()
                        && function.span.contains(&inst.span)
                        && is_span(&inst.span),
                    || format!("invalid opcode or span for instruction {}", inst.id),
                );
                self.check(inst.effects.is_valid(), || {
                    format!("invalid effects at {}", inst.id)
                });
                self.fact(&inst.raises, &facts, valid_types, "exceptions");
                if inst.opcode == "phi" {
                    let expected: BTreeSet<_> = graph
                        .incoming
                        .get(&block.id)
                        .into_iter()
                        .flatten()
                        .map(|edge| edge.id)
                        .collect();
                    let actual: BTreeSet<_> =
                        inst.phi_inputs.iter().map(|input| input.cfg_edge).collect();
                    self.check(
                        !past_phi
                            && inst.args.is_empty()
                            && inst.results.len() == 1
                            && !actual.is_empty()
                            && expected == actual
                            && actual.len() == inst.phi_inputs.len(),
                        || format!("invalid phi {}", inst.id),
                    );
                    for (operand, input) in inst.phi_inputs.iter().enumerate() {
                        self.check(
                            graph.edges.get(&input.cfg_edge).is_some_and(|edge| {
                                graph.dominates(&definitions, input.value, edge.from, usize::MAX)
                            }),
                            || {
                                format!(
                                    "phi {} input {} is unavailable on its edge",
                                    inst.id, input.value
                                )
                            },
                        );
                        operands.insert((
                            inst.id,
                            operand as u32,
                            Some(input.cfg_edge),
                            input.value,
                        ));
                    }
                } else {
                    past_phi = true;
                    self.check(inst.phi_inputs.is_empty(), || {
                        format!("non-phi {} has phi inputs", inst.id)
                    });
                    for (operand, &arg) in inst.args.iter().enumerate() {
                        self.check(dominates(arg), || {
                            format!("instruction {} uses non-dominating value {arg}", inst.id)
                        });
                        operands.insert((inst.id, operand as u32, None, arg));
                    }
                }
                for mutation in &inst.mutations {
                    self.check(
                        dominates(mutation.target)
                            && dominates(mutation.before)
                            && inst.results.contains(&mutation.after)
                            && mutation.guard.is_none_or(|guard| {
                                constraints.get(&guard).is_some_and(|constraint| {
                                    expression_values_dominate(
                                        constraint.predicate,
                                        &expressions,
                                        dominates,
                                    )
                                })
                            })
                            && inst.effects.may & EffectMask::WRITE != 0,
                        || format!("invalid mutation at {}", inst.id),
                    );
                }
                if let Some(allocation) = &inst.allocation {
                    self.check(
                        inst.results.contains(&allocation.object)
                            && inst.effects.may & EffectMask::ALLOC != 0,
                        || format!("invalid allocation at {}", inst.id),
                    );
                    self.fact(
                        &allocation.size_bytes,
                        &facts,
                        |id| expressions.contains_key(id),
                        "allocation size",
                    );
                    self.fact(&allocation.escapes, &facts, |_| true, "allocation escapes");
                }
            }
        }
        for edge in &function.cfg {
            self.check(
                edge.guard.is_none_or(|guard| {
                    constraints.get(&guard).is_some_and(|constraint| {
                        expression_values_dominate(constraint.predicate, &expressions, |value| {
                            graph.dominates(&definitions, value, edge.from, usize::MAX)
                        })
                    })
                }),
                || format!("invalid guard on CFG edge {}", edge.id),
            );
        }
        let dfg: BTreeSet<_> = function
            .dfg
            .iter()
            .map(|edge| (edge.user, edge.operand, edge.via, edge.value))
            .collect();
        self.check(operands == dfg && dfg.len() == function.dfg.len(), || {
            "DFG does not match SSA operands".into()
        });
        self.check(
            unique(
                function
                    .pdg
                    .iter()
                    .map(|edge| (edge.from, edge.to, edge.kind)),
            ) && function.pdg.iter().all(|edge| {
                instructions.contains_key(&edge.from) && instructions.contains_key(&edge.to)
            }),
            || "invalid or repeated PDG edge".into(),
        );

        self.check(
            dag(
                expressions.keys().copied(),
                function
                    .expressions
                    .iter()
                    .flat_map(|expr| expr.args.iter().map(|arg| (expr.id, *arg))),
            ),
            || "symbolic expressions must form a DAG".into(),
        );
        for expr in &function.expressions {
            let leaves = usize::from(expr.value.is_some())
                + usize::from(expr.literal.is_some())
                + usize::from(expr.symbol.is_some());
            self.check(
                !expr.op.is_empty()
                    && leaves <= 1
                    && (leaves == 0 || expr.args.is_empty())
                    && expr.value.is_none_or(|value| values.contains_key(&value))
                    && expr
                        .symbol
                        .as_ref()
                        .is_none_or(|symbol| facts.unknowns.contains_key(symbol)),
                || format!("invalid symbolic expression {}", expr.id),
            );
        }
        for constraint in &function.constraints {
            self.check(
                expressions
                    .get(&constraint.predicate)
                    .is_some_and(|expr| is_predicate(expr, &expressions, &values)),
                || format!("constraint {} requires a boolean predicate", constraint.id),
            );
        }
        for assumption in &function.assumptions {
            self.check(
                constraints.contains_key(&assumption.predicate)
                    && is_span(&assumption.span)
                    && function.span.contains(&assumption.span),
                || format!("invalid assumption {}", assumption.id),
            );
        }
        for value in &function.values {
            self.check(
                value.declared_types.as_ref().is_none_or(valid_types),
                || format!("invalid declared types of {}", value.id),
            );
            self.fact(&value.types, &facts, valid_types, "types");
            self.fact(&value.range, &facts, valid_range, "range");
            self.fact(
                &value.expr,
                &facts,
                |id| expressions.contains_key(id),
                "value expression",
            );
        }
        self.check(
            unique(
                function
                    .aliases
                    .iter()
                    .map(|alias| (alias.left.min(alias.right), alias.left.max(alias.right))),
            ),
            || "duplicate alias pair".into(),
        );
        for alias in &function.aliases {
            self.check(
                values.contains_key(&alias.left)
                    && values.contains_key(&alias.right)
                    && !(alias.left == alias.right
                        && alias.fact.value() == Some(&AliasKind::Disjoint)),
                || "invalid alias pair".into(),
            );
            self.fact(&alias.fact, &facts, |_| true, "alias");
        }
        self.check(
            unique(function.external_deps.iter().map(|dep| &dep.key)),
            || "duplicate dependency key".into(),
        );
        for dep in &function.external_deps {
            self.check(
                !dep.key.is_empty() && dep.digest.as_deref().is_none_or(is_digest),
                || format!("invalid external dependency {}", dep.id),
            );
        }
        self.check(unique(function.calls.iter().map(|site| site.inst)), || {
            "duplicate call site".into()
        });
        for site in &function.calls {
            self.check(
                instructions.contains_key(&site.inst)
                    && site
                        .targets
                        .origin()
                        .is_none_or(|origin| origin.inst == Some(site.inst)),
                || format!("invalid call site {}", site.inst),
            );
            self.fact(
                &site.targets,
                &facts,
                |targets| {
                    !targets.is_empty()
                        && unique(
                            targets.iter().map(|target| {
                                (&target.symbol, target.function, target.external_dep)
                            }),
                        )
                        && targets.iter().all(|target| {
                            !target.symbol.is_empty()
                                && target.function.is_none_or(|id| functions.contains_key(&id))
                                && target
                                    .external_dep
                                    .is_none_or(|id| dependencies.contains_key(&id))
                        })
                },
                "call targets",
            );
        }
        for origin in &function.unknowns {
            self.check(
                is_digest(&origin.id)
                    && is_span(&origin.span)
                    && function.span.contains(&origin.span)
                    && origin.effects.is_valid()
                    && origin.inst.is_none_or(|id| {
                        instructions.get(&id).is_some_and(|inst| {
                            inst.span.contains(&origin.span)
                                && origin
                                    .results
                                    .iter()
                                    .all(|result| inst.results.contains(result))
                        })
                    })
                    && origin
                        .operands
                        .iter()
                        .chain(&origin.results)
                        .all(|value| values.contains_key(value))
                    && unique(&origin.dependencies)
                    && origin
                        .dependencies
                        .iter()
                        .all(|id| dependencies.contains_key(id))
                    && unique(&origin.causes),
                || format!("invalid unknown origin {}", origin.id),
            );
        }
        self.check(
            dag(
                function.unknowns.iter().map(|origin| &origin.id),
                function
                    .unknowns
                    .iter()
                    .flat_map(|origin| origin.causes.iter().map(|cause| (&origin.id, cause))),
            ),
            || "unknown causes must form a DAG".into(),
        );
    }

    fn fact<T>(
        &mut self,
        fact: &Knowledge<T>,
        facts: &Facts<'_>,
        valid: impl FnOnce(&T) -> bool,
        field: &str,
    ) {
        if let Some(value) = fact.value() {
            self.check(valid(value), || format!("invalid {field} fact"));
        }
        match fact {
            Knowledge::Conditional(_, conditions) => self.check(
                !conditions.is_empty()
                    && unique(conditions.iter().map(|item| item.id))
                    && conditions
                        .iter()
                        .all(|item| facts.assumptions.get(&item.id) == Some(&item)),
                || format!("invalid assumptions for {field} fact"),
            ),
            Knowledge::Unknown(origin) => self
                .check(facts.unknowns.get(&origin.id) == Some(&origin), || {
                    format!("unregistered or conflicting origin for {field} fact")
                }),
            _ => {}
        }
    }
}

/// Compute immediate dominators in reverse postorder, then number the
/// dominator tree so each dominance query is an interval containment test.
fn dominance_intervals(
    entry: BlockId,
    successors: &BTreeMap<BlockId, Vec<BlockId>>,
    predecessors: &BTreeMap<BlockId, Vec<&CfgEdge>>,
) -> BTreeMap<BlockId, (usize, usize)> {
    let mut order = vec![];
    let mut visited = BTreeSet::new();
    let mut work = vec![(entry, false)];
    while let Some((block, closing)) = work.pop() {
        if closing {
            order.push(block);
        } else if visited.insert(block) {
            work.push((block, true));
            work.extend(
                successors
                    .get(&block)
                    .into_iter()
                    .flatten()
                    .map(|&child| (child, false)),
            );
        }
    }
    order.reverse();
    let ranks: BTreeMap<_, _> = order
        .iter()
        .enumerate()
        .map(|(index, &block)| (block, index))
        .collect();
    let mut parent = BTreeMap::from([(entry, entry)]);
    loop {
        let mut changed = false;
        for &block in order.iter().skip(1) {
            let common = predecessors
                .get(&block)
                .into_iter()
                .flatten()
                .map(|edge| edge.from)
                .filter(|id| parent.contains_key(id))
                .reduce(|mut left, mut right| {
                    while left != right {
                        if ranks[&left] > ranks[&right] {
                            left = parent[&left];
                        } else {
                            right = parent[&right];
                        }
                    }
                    left
                });
            if let Some(common) = common {
                if parent.insert(block, common) != Some(common) {
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut children = BTreeMap::<_, Vec<_>>::new();
    for (block, immediate) in parent {
        if block != entry {
            children.entry(immediate).or_default().push(block);
        }
    }
    let mut intervals = BTreeMap::<_, (usize, usize)>::new();
    let mut work = vec![(entry, false)];
    while let Some((block, closing)) = work.pop() {
        let next = intervals.len();
        if closing {
            intervals.get_mut(&block).expect("entered dominator node").1 = next;
        } else {
            intervals.insert(block, (next, 0));
            work.push((block, true));
            work.extend(
                children
                    .get(&block)
                    .into_iter()
                    .flatten()
                    .map(|&child| (child, false)),
            );
        }
    }
    intervals
}

struct Facts<'a> {
    assumptions: BTreeMap<AssumptionId, &'a Assumption>,
    unknowns: BTreeMap<&'a SymbolId, &'a UnknownOrigin>,
}

fn valid_types(types: &TypeSet) -> bool {
    unique(&types.atoms) && types.atoms.iter().all(|atom| !atom.is_empty())
}

fn valid_range(range: &ValueRange) -> bool {
    use crate::knowledge::compare_decimal;
    !range.repr.is_empty()
        && (range.finite || (range.lower.is_none() && range.upper.is_none()))
        && [&range.lower, &range.upper]
            .into_iter()
            .flatten()
            .all(|bound| compare_decimal(bound, bound).is_some())
        && range
            .lower
            .as_deref()
            .zip(range.upper.as_deref())
            .is_none_or(|(a, b)| compare_decimal(a, b).is_some_and(|order| !order.is_gt()))
}

fn is_predicate(
    expr: &SymbolicExpr,
    expressions: &BTreeMap<ExprId, &SymbolicExpr>,
    values: &BTreeMap<ValueId, &Value>,
) -> bool {
    let mut pending = vec![expr.id];
    let mut checked = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !checked.insert(id) {
            continue;
        }
        let Some(expr) = expressions.get(&id) else {
            return false;
        };
        let valid = match expr.op.as_str() {
            "bool" | "literal" => expr.literal.as_deref().is_some_and(|text| matches!(text, "true" | "false")),
            "value" => expr.value.and_then(|id| values.get(&id)).is_some_and(|value| {
                matches!(&value.types, Knowledge::Exact(types) if !types.open && types.atoms.len() == 1
                    && matches!(types.atoms[0].as_str(), "bool" | "builtins.bool"))
            }),
            "py.truth" | "py.falsy" | "py.binding_intact" => expr.args.len() == 1,
            "eq" | "ne" | "lt" | "le" | "gt" | "ge" => expr.args.len() == 2,
            "not" | "and" | "or" => {
                pending.extend(&expr.args);
                if expr.op == "not" { expr.args.len() == 1 } else { expr.args.len() >= 2 }
            }
            _ => false,
        };
        if !valid {
            return false;
        }
    }
    true
}

fn expression_values_dominate(
    root: ExprId,
    expressions: &BTreeMap<ExprId, &SymbolicExpr>,
    dominates: impl Fn(ValueId) -> bool,
) -> bool {
    let mut pending = vec![root];
    let mut checked = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !checked.insert(id) {
            continue;
        }
        let Some(expr) = expressions.get(&id) else {
            return false;
        };
        if !expr.value.is_none_or(&dominates) {
            return false;
        }
        pending.extend(&expr.args);
    }
    true
}

fn dag<T: Copy + Ord>(
    nodes: impl IntoIterator<Item = T>,
    edges: impl IntoIterator<Item = (T, T)>,
) -> bool {
    let mut counts: BTreeMap<_, usize> = nodes.into_iter().map(|node| (node, 0)).collect();
    let mut children = BTreeMap::<_, Vec<_>>::new();
    for (from, to) in edges {
        if !counts.contains_key(&from) {
            return false;
        }
        let Some(count) = counts.get_mut(&to) else {
            return false;
        };
        *count += 1;
        children.entry(from).or_default().push(to);
    }
    let mut ready: VecDeque<_> = counts
        .iter()
        .filter_map(|(&node, &count)| (count == 0).then_some(node))
        .collect();
    let mut visited = 0;
    while let Some(node) = ready.pop_front() {
        visited += 1;
        for child in children.get(&node).into_iter().flatten() {
            let count = counts.get_mut(child).expect("edge endpoint checked");
            *count -= 1;
            if *count == 0 {
                ready.push_back(*child);
            }
        }
    }
    visited == counts.len()
}
