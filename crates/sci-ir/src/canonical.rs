use crate::*;

fn payload_mut<T>(knowledge: &mut Knowledge<T>) -> Option<&mut T> {
    match knowledge {
        Knowledge::Exact(value) | Knowledge::Approx(value) | Knowledge::Conditional(value, _) => {
            Some(value)
        }
        Knowledge::Unknown(_) => None,
    }
}

fn sort_types(types: &mut TypeSet) {
    types.atoms.sort_unstable();
}

/// Sort tables by identity and sets by member. Keep instruction, operand,
/// parameter and phi order (DFG operand indices refer to those positions).
pub fn to_canonical_json(module: &ModuleIr) -> Result<String, serde_json::Error> {
    let mut canonical = module.clone();
    canonical.files.sort_by_key(|file| file.id);
    canonical.functions.sort_by_key(|function| function.id);
    for function in &mut canonical.functions {
        function.values.sort_by_key(|value| value.id);
        function.blocks.sort_by_key(|block| block.id);
        function.cfg.sort_by_key(|edge| edge.id);
        function
            .dfg
            .sort_by_key(|edge| (edge.user, edge.operand, edge.via, edge.value));
        function
            .pdg
            .sort_by_key(|edge| (edge.from, edge.to, edge.kind));
        function.expressions.sort_by_key(|expr| expr.id);
        function.constraints.sort_by_key(|constraint| constraint.id);
        function.assumptions.sort_by_key(|assumption| assumption.id);
        for alias in &mut function.aliases {
            if alias.left > alias.right {
                std::mem::swap(&mut alias.left, &mut alias.right);
            }
        }
        function
            .aliases
            .sort_by_key(|alias| (alias.left, alias.right));
        function.unknowns.sort_by(|a, b| a.id.cmp(&b.id));
        function.calls.sort_by_key(|call| call.inst);
        function.external_deps.sort_by_key(|dep| dep.id);
        for value in &mut function.values {
            if let Some(types) = &mut value.declared_types {
                sort_types(types);
            }
            if let Some(types) = payload_mut(&mut value.types) {
                sort_types(types);
            }
        }
        for inst in function
            .blocks
            .iter_mut()
            .flat_map(|block| &mut block.insts)
        {
            if let Some(types) = payload_mut(&mut inst.raises) {
                sort_types(types);
            }
        }
        for unknown in &mut function.unknowns {
            unknown.causes.sort_unstable();
            unknown.dependencies.sort_unstable();
        }
        for call in &mut function.calls {
            if let Some(targets) = payload_mut(&mut call.targets) {
                targets.sort_by(|a, b| {
                    (&a.symbol, a.function, a.external_dep).cmp(&(
                        &b.symbol,
                        b.function,
                        b.external_dep,
                    ))
                });
            }
        }
    }
    serde_json::to_string(&canonical)
}
