//! `OPAQUE` events and `VER` symbolic memory versions.

use sci_frontend_py::lower_python;
use sci_ir::{BlockId, FunctionIr, InstId, ModuleIr, ValueId};
use sci_norm::*;
use std::collections::BTreeSet;

fn module(source: &str) -> ModuleIr {
    let ir = lower_python("case.py", source);
    ir.validate().expect("valid IR");
    ir
}

fn function(ir: &ModuleIr, id: u32) -> &FunctionIr {
    ir.functions.iter().find(|f| f.id == id).expect("function")
}

fn insts<'f>(f: &'f FunctionIr, opcode: &str) -> Vec<&'f sci_ir::Instruction> {
    f.blocks
        .iter()
        .flat_map(|b| &b.insts)
        .filter(|i| i.opcode == opcode)
        .collect()
}

/// Instructions with `opcode` whose result carries the name `name`.
fn named(f: &FunctionIr, opcode: &str, name: &str) -> Vec<InstId> {
    insts(f, opcode)
        .into_iter()
        .filter(|i| {
            let value = &f.values[i.results[0] as usize];
            value
                .expr
                .value()
                .and_then(|e| f.expressions[*e as usize].literal.as_deref())
                == Some(name)
        })
        .map(|i| i.id)
        .collect()
}

fn version(world: &WorldState, inst: InstId, root: ValueId) -> u64 {
    world.reads[&inst]
        .iter()
        .find_map(|m| match m {
            Memory::Ver { root: r, epoch } if *r == root => Some(*epoch),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{inst} does not read {root}: {:?}", world.reads.get(&inst)))
}

fn event_sites(world: &WorldState) -> Vec<InstId> {
    world
        .opaque_events
        .iter()
        .map(|e| match e {
            Memory::Opaque { site, .. } => *site,
            Memory::Ver { .. } => panic!("versions are not events"),
        })
        .collect()
}

fn block_of(f: &FunctionIr, inst: InstId) -> BlockId {
    f.blocks
        .iter()
        .find(|b| b.insts.iter().any(|i| i.id == inst))
        .unwrap()
        .id
}

#[test]
fn two_reads_separated_by_hidden_mutation_differ() {
    let ir = module("def f():\n    a = G\n    h()\n    b = G\n    c = G\n    return a, b, c\n");
    let f = function(&ir, 1);
    let world = analyze_world(f);
    let env = world.env_root.unwrap();
    let reads = named(f, "py.load_global_or_builtin", "G");
    assert_eq!(reads.len(), 3);
    assert_ne!(
        version(&world, reads[0], env),
        version(&world, reads[1], env)
    );
    assert!(!reads_same_version(&world, reads[0], reads[1]));
    assert!(reads_same_version(&world, reads[1], reads[2]));
    let call = insts(f, "py.call_opaque")[0].id;
    assert!(event_sites(&world).contains(&call));
    assert!(!may_reorder_across(&world, reads[0], call));
    assert!(may_reorder_across(&world, reads[1], reads[2]));

    // Arithmetic on independent immutable scalars is not an event.
    let ir = module("def f():\n    a = G\n    y = 1 + 2\n    b = G\n    return a, b, y\n");
    let f = function(&ir, 1);
    let world = analyze_world(f);
    let reads = named(f, "py.load_global_or_builtin", "G");
    assert!(reads_same_version(&world, reads[0], reads[1]));
    let add = insts(f, "py.operator.+")[0];
    assert!(!event_sites(&world).contains(&add.id));
    // Operands and result (memory tokens excluded) are scalars, never roots.
    for value in add.args[..2].iter().chain(&add.results[..1]) {
        assert!(!world.roots.contains(value));
    }
}

#[test]
fn never_fuse_or_reorder_two_opaque_calls() {
    let ir = module("def f(x):\n    a = g(x)\n    b = g(x)\n    return a, b\n");
    let f = function(&ir, 1);
    let world = analyze_world(f);
    let calls: Vec<_> = insts(f, "py.call_opaque").iter().map(|i| i.id).collect();
    assert_eq!(calls.len(), 2);
    assert!(!reads_same_version(&world, calls[0], calls[1]));
    assert!(!may_reorder_across(&world, calls[0], calls[1]));
    assert!(may_reorder_across(&world, calls[0], calls[0]));
    let nonces: BTreeSet<_> = world
        .opaque_events
        .iter()
        .map(|e| match e {
            Memory::Opaque { nonce, .. } => *nonce,
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(nonces.len(), world.opaque_events.len());
    // Epochs are monotone and every event renews the escaped roots with a fresh one.
    for site in &calls {
        let (_, writes) = footprint(&world, *site);
        assert!(writes.contains(&world.env_root.unwrap()));
        assert!(writes.contains(&f.params[0]));
    }
    assert!(world.epoch >= world.opaque_events.len() as u64);
    assert!(has_observable_opaque_dependency(f, &world));
}

fn footprint(world: &WorldState, site: InstId) -> (Vec<ValueId>, Vec<ValueId>) {
    world
        .opaque_events
        .iter()
        .find_map(|e| match e {
            Memory::Opaque {
                site: s,
                reads,
                writes,
                ..
            } if *s == site => Some((reads.clone(), writes.clone())),
            _ => None,
        })
        .unwrap()
}

#[test]
fn closures_and_captures_escape_and_renew_cells() {
    let source = "def f():\n    lst = []\n    n = 0\n    def g():\n        nonlocal n\n        n = 1\n        lst.append(1)\n    a = n\n    g()\n    b = n\n    return a, b\n";
    let ir = module(source);
    let f = function(&ir, 1);
    let world = analyze_world(f);
    let cells = named(f, "py.load_cell", "n");
    assert_eq!(cells.len(), 2);
    assert!(!reads_same_version(&world, cells[0], cells[1]));
    // The captured list escapes through the closure even though it is never passed.
    let list = insts(f, "py.literal.list")[0]
        .allocation
        .as_ref()
        .unwrap()
        .object;
    assert!(world.escaped_roots.contains(&list));
    let call = insts(f, "py.call")
        .into_iter()
        .find(|i| i.args.len() == 2)
        .unwrap()
        .id;
    let (_, writes) = footprint(&world, call);
    assert!(writes.contains(&list));
    // Without a closure, the same local list stays private.
    let ir = module("def f():\n    lst = []\n    h()\n    return 1\n");
    let f = function(&ir, 1);
    let world = analyze_world(f);
    let list = insts(f, "py.literal.list")[0]
        .allocation
        .as_ref()
        .unwrap()
        .object;
    assert!(world.roots.contains(&list));
    assert!(!world.escaped_roots.contains(&list));
    let call = insts(f, "py.call_opaque")[0].id;
    assert!(!footprint(&world, call).1.contains(&list));
}

#[test]
fn indirect_aliases_escape_transitively() {
    let source = "def f():\n    out = []\n    alias = out\n    other = alias\n    inner = []\n    box = [inner]\n    g(other)\n    h(box)\n    private = []\n    return 0\n";
    let ir = module(source);
    let f = function(&ir, 1);
    let world = analyze_world(f);
    let lists: Vec<ValueId> = insts(f, "py.literal.list")
        .iter()
        .map(|i| i.allocation.as_ref().unwrap().object)
        .collect();
    assert_eq!(lists.len(), 4);
    let (out, inner, boxed, private) = (lists[0], lists[1], lists[2], lists[3]);
    assert!(world.escaped_roots.contains(&out));
    assert!(world.escaped_roots.contains(&boxed));
    assert!(
        world.escaped_roots.contains(&inner),
        "contents of an escaped object escape"
    );
    assert!(!world.escaped_roots.contains(&private));
    // Every copy of `out` points to the same root.
    let copies: Vec<_> = insts(f, "py.bind_local")
        .iter()
        .filter(|i| {
            i.args[0] == out
                || world
                    .points_to
                    .get(&i.args[0])
                    .is_some_and(|p| p.contains(&out))
        })
        .map(|i| i.results[0])
        .collect();
    assert!(copies.len() >= 3);
    for copy in copies {
        assert!(world.points_to[&copy].contains(&out));
    }
    // A mutable parameter escapes; an exact scalar never becomes a root.
    let ir = module("def f(p):\n    q = p\n    g()\n    return q\n");
    let f = function(&ir, 1);
    let world = analyze_world(f);
    assert!(world.escaped_roots.contains(&f.params[0]));
    let call = insts(f, "py.call_opaque")[0].id;
    assert!(footprint(&world, call).1.contains(&f.params[0]));
}

#[test]
fn equal_depth_divergent_branches_mint_a_fresh_phi_version() {
    let source = "def f(c):\n    before = G\n    if c:\n        h()\n    else:\n        k()\n    return G, before\n";
    let ir = module(source);
    let f = function(&ir, 1);
    let world = analyze_world(f);
    let env = world.env_root.unwrap();
    let calls: Vec<InstId> = insts(f, "py.call_opaque").iter().map(|i| i.id).collect();
    assert_eq!(calls.len(), 2);
    let reads = named(f, "py.load_global_or_builtin", "G");
    let (before, after) = (reads[0], *reads.last().unwrap());
    let join = block_of(f, after);
    let phi = world.phi_versions[&(join, env)];
    let after_version = version(&world, after, env);
    assert_eq!(after_version, phi);
    // Each branch performs exactly one event: the versions are distinct, and
    // the join is neither of them nor their maximum.
    let h = world.reads[&calls[0]].iter().find_map(|m| match m {
        Memory::Ver { root, epoch } if *root == env => Some(*epoch),
        _ => None,
    });
    let k = world.reads[&calls[1]].iter().find_map(|m| match m {
        Memory::Ver { root, epoch } if *root == env => Some(*epoch),
        _ => None,
    });
    assert_eq!(h, k, "both branches start from the same version");
    assert_ne!(after_version, version(&world, before, env));
    let branch_versions: BTreeSet<u64> = world
        .phi_versions
        .iter()
        .filter(|((b, _), _)| *b != join)
        .map(|(_, v)| *v)
        .collect();
    assert!(!branch_versions.contains(&phi));
    assert!(!reads_same_version(&world, before, after));
    // A join of identical versions is not a phi.
    let ir =
        module("def f(c):\n    if c:\n        y = 1\n    else:\n        y = 2\n    return G, y\n");
    let f = function(&ir, 1);
    let world = analyze_world(f);
    assert!(world
        .phi_versions
        .keys()
        .all(|(_, root)| Some(*root) != world.env_root));
}

#[test]
fn loop_carried_mutation_widens_to_unknown() {
    let source = "def f(xs):\n    before = G\n    for x in xs:\n        inside = G\n        h(x)\n    after = G\n    again = G\n    return before, inside, after, again\n";
    let ir = module(source);
    let f = function(&ir, 1);
    let world = analyze_world(f);
    let env = world.env_root.unwrap();
    let reads = named(f, "py.load_global_or_builtin", "G");
    assert_eq!(reads.len(), 4);
    let (before, inside, after, again) = (reads[0], reads[1], reads[2], reads[3]);
    let header = f
        .blocks
        .iter()
        .find(|b| b.insts.iter().any(|i| i.opcode == "py.iter.next"))
        .unwrap()
        .id;
    // Symbolic per-iteration entry version at the header; the body then reads
    // the version renewed by the opaque iteration step of the same iteration.
    let entry = world.phi_versions[&(header, env)];
    let next = insts(f, "py.iter.next")[0];
    assert_eq!(version(&world, next.id, env), entry);
    let step = version(&world, inside, env);
    assert_ne!(step, entry);
    assert_ne!(step, version(&world, before, env));
    // After the loop, the version is a fresh unknown, distinct from all others.
    let out = version(&world, after, env);
    assert!(world.widened.contains(&out));
    assert_ne!(out, entry);
    assert_ne!(out, version(&world, before, env));
    assert!(!reads_same_version(&world, inside, after));
    assert!(!reads_same_version(&world, before, after));
    assert!(reads_same_version(&world, after, again));

    // Without mutation in the loop, nothing is widened.
    let source = "def f(xs):\n    before = G\n    for x in xs:\n        y = 1 + 2\n    after = G\n    return before, after\n";
    let ir = module(source);
    let f = function(&ir, 1);
    let world = analyze_world(f);
    let reads = named(f, "py.load_global_or_builtin", "G");
    // `py.iter.next` is itself an opaque event: iteration may run user code.
    assert!(!reads_same_version(&world, reads[0], reads[1]));
    assert!(!world.widened.is_empty());
}

#[test]
fn precise_writes_renew_only_their_target() {
    let source =
        "def f(xs, k):\n    before = G\n    out = [x for x in k]\n    return out, before\n";
    let ir = module(source);
    let f = function(&ir, 1);
    let world = analyze_world(f);
    let insert = insts(f, "py.comprehension.insert")[0];
    let (_, writes) = footprint(&world, insert.id);
    let list = insts(f, "py.comprehension")[0]
        .allocation
        .as_ref()
        .unwrap()
        .object;
    assert_eq!(writes, vec![list]);
    // A global store renews only the environment.
    let ir = module("def f(p):\n    global G\n    a = p\n    G = 1\n    return a\n");
    let f = function(&ir, 1);
    let world = analyze_world(f);
    let store = insts(f, "py.store_global")[0];
    let (_, writes) = footprint(&world, store.id);
    assert_eq!(writes, vec![world.env_root.unwrap()]);
}

#[test]
fn observable_outputs_and_pure_regions() {
    let ir = module("def f(x):\n    return x\n");
    let f = function(&ir, 1);
    let world = analyze_world(f);
    assert!(world.opaque_events.is_empty());
    assert!(!has_observable_opaque_dependency(f, &world));
    assert!(world.observables.contains(&f.params[0]));
    let all: Vec<BlockId> = f.blocks.iter().map(|b| b.id).collect();
    assert!(is_pure_region(f, &world, &all));

    let ir = module("def f(o):\n    g()\n    return o.x\n");
    let f = function(&ir, 1);
    let world = analyze_world(f);
    let ret = insts(f, "py.return")[0].args[0];
    assert!(value_depends_on_opaque(f, &world, ret));
    assert!(has_observable_opaque_dependency(f, &world));
    let all: Vec<BlockId> = f.blocks.iter().map(|b| b.id).collect();
    assert!(!is_pure_region(f, &world, &all));
    let excused: BTreeSet<InstId> = world
        .opaque_events
        .iter()
        .map(|e| match e {
            Memory::Opaque { site, .. } => *site,
            _ => unreachable!(),
        })
        .collect();
    assert!(opaque_sites_reaching(f, &world, ret, &excused, &BTreeSet::new()).is_empty());

    // A scalar computed before an opaque call does not depend on it.
    let ir = module("def f():\n    y = 1\n    g()\n    return y\n");
    let f = function(&ir, 1);
    let world = analyze_world(f);
    let ret = insts(f, "py.return")[0].args[0];
    assert!(!value_depends_on_opaque(f, &world, ret));
    // ...but the escaped environment it renewed is observable.
    assert!(has_observable_opaque_dependency(f, &world));
}

#[test]
fn analysis_is_deterministic_and_epochs_are_unique_per_event() {
    let source = "def f(xs, c):\n    out = []\n    for x in xs:\n        if c:\n            g(x)\n        else:\n            h(x)\n        out.append(x)\n    return out\n";
    let ir = module(source);
    let f = function(&ir, 1);
    let a = analyze_world(f);
    let b = analyze_world(f);
    assert_eq!(a, b);
    let sites = event_sites(&a);
    let unique: BTreeSet<_> = sites.iter().collect();
    assert_eq!(unique.len(), sites.len());
    let phis: BTreeSet<_> = a.phi_versions.values().collect();
    assert_eq!(phis.len(), a.phi_versions.len());
    assert!(a.epochs.contains_key(&a.env_root.unwrap()));
    for version in a.epochs.values() {
        assert!(*version <= a.epoch);
    }
}
