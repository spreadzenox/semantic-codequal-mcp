use crate::{digest, DepEdge, DepKind, Error, Result, SnapshotInput};
use std::collections::{BTreeMap, BTreeSet};

type Graph = BTreeMap<String, BTreeSet<String>>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExportDigests {
    pub interface: String,
    pub summary: String,
}

/// Recompute exports against a stable view of the previous round. The analyzer
/// reads exports of declared dependencies and supplies the export for one unit.
/// A seed may be a missing target, such as a removed definition. The last
/// stable exports remain in the input if the analysis fails to converge.
pub fn stabilize_exports(
    input: &mut SnapshotInput,
    seeds: impl IntoIterator<Item = String>,
    max_rounds: usize,
    mut analyze: impl FnMut(&str, &BTreeMap<String, ExportDigests>) -> Result<ExportDigests>,
) -> Result<BTreeSet<String>> {
    let components = strongly_connected_components(input);
    let owners: BTreeMap<_, _> = components
        .iter()
        .enumerate()
        .flat_map(|(id, units)| units.iter().map(move |unit| (unit.as_str(), id)))
        .collect();
    let reverse = reverse_dependencies(&input.edges);
    let mut exports: BTreeMap<_, _> = input
        .units
        .iter()
        .map(|(id, unit)| {
            (
                id.clone(),
                ExportDigests {
                    interface: unit.interface_digest.clone(),
                    summary: unit.summary_digest.clone(),
                },
            )
        })
        .collect();
    let mut pending = BTreeSet::new();
    for seed in seeds {
        if let Some(&owner) = owners.get(seed.as_str()) {
            pending.insert(owner);
        }
        for (user, _) in reverse.get(&seed).into_iter().flatten() {
            if let Some(&owner) = owners.get(user.as_str()) {
                pending.insert(owner);
            }
        }
    }
    for _ in 0..max_rounds {
        if pending.is_empty() {
            break;
        }
        let current = std::mem::take(&mut pending);
        let mut updates = Vec::new();
        for component in current {
            for id in &components[component] {
                let new = analyze(id, &exports)?;
                if new != exports[id] {
                    for (user, _) in reverse.get(id).into_iter().flatten() {
                        if let Some(&owner) = owners.get(user.as_str()) {
                            pending.insert(owner);
                        }
                    }
                    updates.push((id.clone(), new));
                }
            }
        }
        exports.extend(updates);
    }
    if !pending.is_empty() {
        return Err(Error::Invalid("export summaries did not converge".into()));
    }
    let mut changed = BTreeSet::new();
    for (id, export) in exports {
        let unit = input.units.get_mut(&id).expect("existing export");
        if export.interface != unit.interface_digest || export.summary != unit.summary_digest {
            changed.insert(id);
            unit.interface_digest = export.interface;
            unit.summary_digest = export.summary;
        }
    }
    Ok(changed)
}

pub fn reverse_dependencies(
    edges: &BTreeSet<DepEdge>,
) -> BTreeMap<String, BTreeSet<(String, DepKind)>> {
    let mut result = BTreeMap::<_, BTreeSet<_>>::new();
    for edge in edges {
        result
            .entry(edge.target.clone())
            .or_default()
            .insert((edge.source.clone(), edge.kind));
    }
    result
}

/// A dependency may refer to a missing unit. SCCs include existing units only.
pub fn strongly_connected_components(input: &SnapshotInput) -> Vec<Vec<String>> {
    let mut forward: Graph = input
        .units
        .keys()
        .map(|key| (key.clone(), BTreeSet::new()))
        .collect();
    let mut reverse = forward.clone();
    for edge in &input.edges {
        if forward.contains_key(&edge.target) {
            if let Some(targets) = forward.get_mut(&edge.source) {
                targets.insert(edge.target.clone());
                reverse
                    .get_mut(&edge.target)
                    .expect("existing target")
                    .insert(edge.source.clone());
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut postorder = Vec::new();
    for root in forward.keys() {
        let mut pending = vec![(root, false)];
        while let Some((node, expanded)) = pending.pop() {
            if expanded {
                postorder.push(node);
            } else if seen.insert(node) {
                pending.push((node, true));
                pending.extend(forward[node].iter().rev().map(|next| (next, false)));
            }
        }
    }
    seen.clear();
    let mut components = Vec::new();
    for root in postorder.into_iter().rev() {
        let mut members = Vec::new();
        let mut pending = vec![root];
        while let Some(node) = pending.pop() {
            if seen.insert(node) {
                members.push(node.clone());
                pending.extend(&reverse[node]);
            }
        }
        if !members.is_empty() {
            members.sort_unstable();
            components.push(members);
        }
    }
    components.sort_unstable();
    components
}

/// Evaluate the dependency digest fixed point in dependency-first order on the
/// condensation DAG. Cycles share one digest. Body-only edits do not affect
/// incoming users unless their exported interface or summary changed.
pub fn dependency_digests(input: &SnapshotInput) -> BTreeMap<String, String> {
    let components = strongly_connected_components(input);
    let owner: BTreeMap<_, _> = components
        .iter()
        .enumerate()
        .flat_map(|(id, members)| members.iter().map(move |member| (member, id)))
        .collect();
    let mut outgoing = vec![BTreeSet::new(); components.len()];
    let mut incoming = outgoing.clone();
    let mut edges = vec![Vec::new(); components.len()];
    let mut scopes = vec![Vec::new(); components.len()];
    for edge in &input.edges {
        let Some(&source) = owner.get(&edge.source) else {
            continue;
        };
        edges[source].push(edge);
        if let Some(&target) = owner.get(&edge.target) {
            if source != target {
                outgoing[source].insert(target);
                incoming[target].insert(source);
            }
        }
    }
    for scope in &input.opaque_scopes {
        if let Some(&component) = owner.get(&scope.unit) {
            scopes[component].push(scope);
        }
    }
    let mut pending: BTreeSet<_> = (0..components.len())
        .filter(|&id| outgoing[id].is_empty())
        .collect();
    let mut remaining: Vec<_> = outgoing.iter().map(BTreeSet::len).collect();
    let mut digests = vec![String::new(); components.len()];
    while let Some(id) = pending.pop_first() {
        let exports: Vec<_> = components[id]
            .iter()
            .map(|member| {
                let unit = &input.units[member];
                (
                    member,
                    &unit.path,
                    &unit.interface_digest,
                    &unit.summary_digest,
                )
            })
            .collect();
        let dependencies: Vec<_> = edges[id]
            .iter()
            .map(|edge| {
                let target = match owner.get(&edge.target).copied() {
                    Some(target) if target == id => ("member", None),
                    Some(target) => ("component", Some(digests[target].as_str())),
                    None => ("missing", None),
                };
                let opaque_file = (edge.kind == DepKind::ExternalOpaque)
                    .then(|| {
                        input
                            .files
                            .get(&edge.target)
                            .or_else(|| input.files.get(&input.units[&edge.source].path))
                    })
                    .flatten();
                (edge, target, opaque_file)
            })
            .collect();
        let scopes: Vec<_> = scopes[id]
            .iter()
            .map(|scope| {
                let file = input
                    .files
                    .get(&scope.scope)
                    .or_else(|| input.files.get(&input.units[&scope.unit].path));
                (scope, file)
            })
            .collect();
        digests[id] = digest(&("sci/dependency-scc/1", exports, dependencies, scopes));
        for &user in &incoming[id] {
            remaining[user] -= 1;
            if remaining[user] == 0 {
                pending.insert(user);
            }
        }
    }
    owner
        .into_iter()
        .map(|(key, id)| (key.clone(), digests[id].clone()))
        .collect()
}
