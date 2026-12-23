use crate::rewrite::{pure, State};
use sci_ir::*;
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn supported(inst: &Instruction) -> bool {
    matches!(
        inst.opcode.as_str(),
        "mem.state"
            | "py.unbound"
            | "py.none"
            | "py.literal"
            | "py.bind_local"
            | "py.pass"
            | "py.branch"
            | "py.return"
            | "phi"
            | "py.truth"
            | "py.not_operator"
            | "py.operator.+"
            | "py.operator.-"
            | "py.operator.*"
            | "py.operator.=="
            | "py.operator.!="
    ) && pure(inst)
}

pub(crate) fn expressions(function: &FunctionIr) -> BTreeMap<ExprId, &SymbolicExpr> {
    function
        .expressions
        .iter()
        .map(|expr| (expr.id, expr))
        .collect()
}

fn typed(types: &TypeSet) -> Json {
    let atoms: BTreeSet<_> = types.atoms.iter().collect();
    json!({ "open": types.open, "atoms": atoms })
}

fn fact<T>(knowledge: &Knowledge<T>, value: impl Fn(&T) -> Json) -> Json {
    match knowledge {
        Knowledge::Exact(item) => json!(["exact", value(item)]),
        Knowledge::Approx(item) => json!(["approx", value(item)]),
        Knowledge::Conditional(item, assumptions) => {
            let ids: BTreeSet<_> = assumptions.iter().map(|assumption| assumption.id).collect();
            json!(["conditional", value(item), ids])
        }
        Knowledge::Unknown(origin) => json!(["unknown", origin.kind, origin.reason]),
    }
}

struct Projection<'a> {
    expressions: BTreeMap<ExprId, &'a SymbolicExpr>,
    constraints: BTreeMap<ConstraintId, ExprId>,
    values: BTreeMap<ValueId, usize>,
    origins: BTreeMap<&'a str, &'a UnknownOrigin>,
}

impl Projection<'_> {
    fn expr(&self, root: ExprId, alpha: Option<usize>) -> Json {
        // Encode expression DAGs as a postorder table. This avoids expanding
        // repeated operands or recursing on source-controlled nesting.
        let mut table = Vec::new();
        let mut ids = BTreeMap::new();
        let mut pending = vec![(root, false)];
        while let Some((id, ready)) = pending.pop() {
            if ids.contains_key(&id) {
                continue;
            }
            let expr = self.expressions[&id];
            if ready {
                let args: Vec<_> = expr.args.iter().map(|arg| ids[arg]).collect();
                let literal = if id == root && expr.op == "py.bind_local" && alpha.is_some() {
                    json!(["local", alpha])
                } else {
                    json!(expr.literal)
                };
                let symbol = expr.symbol.as_deref().map(|symbol| {
                    self.origins.get(symbol).map_or_else(
                        || json!(symbol),
                        |origin| json!([origin.kind, origin.reason]),
                    )
                });
                ids.insert(id, table.len());
                table.push(json!([
                    expr.op,
                    args,
                    expr.value.and_then(|value| self.values.get(&value)),
                    literal,
                    symbol
                ]));
            } else {
                pending.push((id, true));
                pending.extend(expr.args.iter().rev().map(|id| (*id, false)));
            }
        }
        json!(table)
    }

    fn guard(&self, guard: Option<ConstraintId>) -> Option<Json> {
        guard.map(|id| self.expr(self.constraints[&id], None))
    }
}

pub(crate) fn order_blocks(state: &State<'_>) -> Vec<BlockId> {
    let mut outgoing = BTreeMap::<_, Vec<_>>::new();
    for edge in state.edges.values() {
        outgoing.entry(edge.from).or_default().push(edge);
    }
    let raw = Projection {
        expressions: expressions(state.function),
        constraints: state
            .function
            .constraints
            .iter()
            .map(|item| (item.id, item.predicate))
            .collect(),
        values: BTreeMap::new(),
        origins: BTreeMap::new(),
    };
    for successors in outgoing.values_mut() {
        successors.sort_by_cached_key(|edge| {
            let rank = edge
                .to
                .and_then(|id| state.blocks[&id].first())
                .map(|id| (state.insts[id].span.start, state.insts[id].span.end));
            (
                edge.kind,
                raw.guard(edge.guard).map(|guard| crate::encode(&guard)),
                rank,
                edge.to,
                edge.id,
            )
        });
    }
    let mut seen = BTreeSet::new();
    let mut postorder = Vec::new();
    let mut pending = vec![(state.function.entry, false)];
    while let Some((id, ready)) = pending.pop() {
        if ready {
            postorder.push(id);
        } else if seen.insert(id) {
            pending.push((id, true));
            pending.extend(
                outgoing
                    .get(&id)
                    .into_iter()
                    .flatten()
                    .rev()
                    .filter_map(|edge| edge.to.map(|to| (to, false))),
            );
        }
    }
    postorder.reverse();
    postorder
}

pub(crate) fn signature(state: &State<'_>, header: &Json, alpha: bool) -> String {
    let function = state.function;
    let ids = order_blocks(state);
    let blocks: BTreeMap<_, _> = ids
        .iter()
        .enumerate()
        .map(|(index, id)| (*id, index))
        .collect();
    let ordered = ids.iter().flat_map(|id| &state.blocks[id]);
    let insts: BTreeMap<_, _> = ordered
        .clone()
        .enumerate()
        .map(|(index, id)| (*id, index))
        .collect();
    let mut values: BTreeMap<_, _> = function
        .params
        .iter()
        .copied()
        .chain(ordered.flat_map(|id| state.insts[id].results.iter().copied()))
        .enumerate()
        .map(|(index, id)| (id, index))
        .collect();
    for &value in state.redirects.keys() {
        if let Some(&definition) = values.get(&state.representative(value)) {
            values.insert(value, definition);
        }
    }
    let project = Projection {
        expressions: expressions(function),
        constraints: function
            .constraints
            .iter()
            .map(|item| (item.id, item.predicate))
            .collect(),
        values,
        origins: function
            .unknowns
            .iter()
            .map(|item| (item.id.as_str(), item))
            .collect(),
    };
    let mut edges: Vec<_> = state.edges.values().collect();
    edges.sort_by_cached_key(|edge| {
        (
            blocks[&edge.from],
            edge.kind,
            project.guard(edge.guard).map(|guard| crate::encode(&guard)),
            edge.to.map(|id| blocks[&id]),
            edge.id,
        )
    });
    let edge_ids: BTreeMap<_, _> = edges
        .iter()
        .enumerate()
        .map(|(index, edge)| (edge.id, index))
        .collect();
    let edge_records: Vec<_> = edges
        .iter()
        .map(|edge| {
            json!([
                blocks[&edge.from],
                edge.to.map(|id| blocks[&id]),
                edge.kind,
                project.guard(edge.guard)
            ])
        })
        .collect();
    let mut locals = BTreeMap::new();
    let value_record = |id, alpha| {
        let facts: &Value = state.values[&id];
        if let Some(constant) = state.literal(id) {
            return json!(["constant", constant]);
        }
        json!([
            facts.declared_types.as_ref().map(typed),
            fact(&facts.types, typed),
            state.ranges.get(&id).map_or_else(
                || fact(&facts.range, |range| json!(range)),
                |range| json!(["approx", range]),
            ),
            fact(&facts.expr, |expr| project.expr(*expr, alpha))
        ])
    };
    let parameters: Vec<_> = function
        .params
        .iter()
        .map(|id| value_record(*id, None))
        .collect();
    let mut dfg = Vec::new();
    let producers: BTreeMap<_, _> = insts
        .iter()
        .flat_map(|(id, index)| {
            state.insts[id]
                .results
                .iter()
                .map(|value| (project.values[value], *index))
        })
        .collect();
    let mut actual_data = BTreeSet::new();
    let block_records: Vec<_> = ids
        .iter()
        .map(|block| {
            state.blocks[block]
                .iter()
                .map(|id| {
                    let inst = state.insts[id];
                    let literal = inst.results.first().and_then(|id| state.literal(*id));
                    let mut args: Vec<_> = if state.folds.contains_key(id) {
                        vec![]
                    } else {
                        inst.args
                            .iter()
                            .map(|value| project.values[value])
                            .collect()
                    };
                    if state.swapped.contains(id) {
                        args.reverse();
                    }
                    let mut phi: Vec<_> = inst
                        .phi_inputs
                        .iter()
                        .filter_map(|input| {
                            Some((
                                edge_ids.get(&input.cfg_edge)?,
                                project.values.get(&input.value)?,
                            ))
                        })
                        .collect();
                    phi.sort_unstable();
                    for (operand, value) in args.iter().enumerate() {
                        dfg.push(json!([*value, insts[id], operand, Json::Null]));
                        if let Some(&producer) = producers.get(value) {
                            actual_data.insert((producer, insts[id], Dependence::Data));
                        }
                    }
                    for (operand, (edge, value)) in phi.iter().enumerate() {
                        dfg.push(json!([value, insts[id], args.len() + operand, edge]));
                        if let Some(&producer) = producers.get(value) {
                            actual_data.insert((producer, insts[id], Dependence::Data));
                        }
                    }
                    let results: Vec<_> = inst
                        .results
                        .iter()
                        .map(|value| {
                            let local = if alpha && inst.opcode == "py.bind_local" {
                                state.name(*value).map(|name| {
                                    let next = locals.len();
                                    *locals.entry(name).or_insert(next)
                                })
                            } else {
                                None
                            };
                            value_record(*value, local)
                        })
                        .collect();
                    let mutations: Vec<_> = inst
                        .mutations
                        .iter()
                        .map(|mutation| {
                            json!([
                                project.values[&mutation.target],
                                project.values[&mutation.before],
                                project.values[&mutation.after],
                                project.guard(mutation.guard)
                            ])
                        })
                        .collect();
                    let allocation = inst.allocation.as_ref().map(|allocation| {
                        json!([
                            project.values[&allocation.object],
                            fact(&allocation.size_bytes, |id| project.expr(*id, None)),
                            fact(&allocation.escapes, |value| json!(value))
                        ])
                    });
                    json!([
                        if literal.is_some()
                            && (inst.opcode == "py.literal" || state.folds.contains_key(id))
                        {
                            "py.literal"
                        } else {
                            &inst.opcode
                        },
                        args,
                        phi,
                        results,
                        inst.effects,
                        mutations,
                        fact(&inst.raises, typed),
                        allocation
                    ])
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let aliases: BTreeSet<_> = function
        .aliases
        .iter()
        .filter_map(|alias| {
            let (left, right) = (
                project.values.get(&alias.left)?,
                project.values.get(&alias.right)?,
            );
            if left == right && alias.fact == Knowledge::Exact(AliasKind::Must) {
                return None;
            }
            Some((
                left.min(right),
                left.max(right),
                crate::encode(&fact(&alias.fact, |kind| json!(kind))),
            ))
        })
        .collect();
    let mut pdg: BTreeSet<_> = function
        .pdg
        .iter()
        .filter_map(|edge| {
            if edge.kind == Dependence::Data && state.folds.contains_key(&edge.to) {
                return None;
            }
            Some((*insts.get(&edge.from)?, *insts.get(&edge.to)?, edge.kind))
        })
        .collect();
    pdg.extend(actual_data);
    let deps: BTreeMap<_, _> = function
        .external_deps
        .iter()
        .map(|dep| (dep.id, (&dep.key, &dep.digest)))
        .collect();
    let mut calls: Vec<_> = function
        .calls
        .iter()
        .filter_map(|call| {
            let inst = insts.get(&call.inst)?;
            let targets = fact(&call.targets, |targets| {
                let targets: BTreeSet<_> = targets
                    .iter()
                    .map(|target| {
                        (
                            &target.symbol,
                            target.external_dep.and_then(|dep| deps.get(&dep)),
                        )
                    })
                    .collect();
                json!(targets)
            });
            Some((inst, targets))
        })
        .collect();
    calls.sort_by_key(|item| item.0);
    let unknowns: BTreeSet<_> = function
        .unknowns
        .iter()
        .filter(|origin| !matches!(origin.kind, OriginKind::Widening | OriginKind::Join))
        .filter_map(|origin| {
            let inst = insts.get(&origin.inst?)?;
            let dependencies: BTreeSet<_> = origin.dependencies.iter().map(|id| deps[id]).collect();
            Some((inst, origin.kind, &origin.reason, dependencies))
        })
        .collect();
    let deps: BTreeSet<_> = deps.into_values().collect();
    crate::encode(&json!({
        "interface": header,
        "parameters": parameters, "blocks": block_records, "cfg": edge_records,
        "dfg": dfg, "pdg": pdg, "aliases": aliases, "calls": calls,
        "dependencies": deps, "unknowns": unknowns,
    }))
}
