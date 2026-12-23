//! É13 loop lifting under the `loop-v3` profile.

use sci_frontend_py::lower_python;
use sci_ir::{FunctionIr, ModuleIr};
use sci_norm::laws::loop_v3;
use sci_norm::*;
use std::collections::BTreeMap;

fn core() -> LawSet {
    LawSet::python_loop_v3_core()
}

fn module(source: &str) -> ModuleIr {
    let ir = lower_python("case.py", source);
    ir.validate().expect("valid IR");
    ir
}

fn function(ir: &ModuleIr) -> &FunctionIr {
    ir.functions.iter().find(|f| f.id == 1).expect("function 1")
}

/// The single lift of function 1, with module context.
fn lifted(source: &str) -> Lift {
    let ir = module(source);
    let lifts = lift_module_function(&ir, 1, &core());
    assert_eq!(
        lifts.len(),
        1,
        "expected one lift for:\n{source}\n{lifts:#?}"
    );
    lifts.into_iter().next().unwrap()
}

fn refused(source: &str) {
    let ir = module(source);
    let lifts = lift_module_function(&ir, 1, &core());
    assert!(
        lifts.is_empty(),
        "expected refusal for:\n{source}\n{lifts:#?}"
    );
}

fn same(sources: &[&str]) {
    let lifts: Vec<_> = sources.iter().map(|s| lifted(s)).collect();
    for (i, a) in lifts.iter().enumerate() {
        for (j, b) in lifts.iter().enumerate() {
            assert!(
                equivalent_lifts(a, b, &core()),
                "{} !~ {}\n{a:#?}\n{b:#?}",
                sources[i],
                sources[j]
            );
        }
    }
}

fn different(a: &str, b: &str) {
    assert!(
        !equivalent_lifts(&lifted(a), &lifted(b), &core()),
        "{a} ~ {b}"
    );
}

fn node(lift: &Lift, id: TermId) -> &TermNode {
    &lift.arena.nodes[id as usize]
}

fn opcode(lift: &Lift, id: TermId) -> &str {
    match node(lift, id) {
        TermNode::PureOp { opcode, .. } => opcode,
        other => panic!("not an op: {other:?}"),
    }
}

fn input_param(lift: &Lift, seq: &Seq) {
    assert_eq!(*seq, Seq::Input(0), "{lift:#?}");
}

const MAP_LOOP: &str =
    "def f(xs):\n    out = []\n    for x in xs:\n        out.append(abs(x))\n    return out\n";
const MAP_COMP: &str = "def f(xs):\n    return [abs(y) for y in xs]\n";
const MAP_BUILTIN: &str = "def f(xs):\n    return list(map(abs, xs))\n";

#[test]
fn map_idiom_comprehension_and_list_map_coincide() {
    let lift = lifted(MAP_LOOP);
    let Seq::Map(f, inner) = &lift.term else {
        panic!("{lift:#?}")
    };
    input_param(&lift, inner);
    assert_eq!(opcode(&lift, *f), "py.call/builtins.abs");
    let TermNode::PureOp {
        args, semantics, ..
    } = node(&lift, *f)
    else {
        unreachable!()
    };
    assert_eq!(*semantics, loop_v3::op("py.call/builtins.abs"));
    assert!(matches!(
        node(&lift, args[0]),
        TermNode::Bound { index: 0, .. }
    ));
    same(&[MAP_LOOP, MAP_COMP, MAP_BUILTIN]);
    same(&[
        "def f(xs):\n    acc = []\n    for item in xs:\n        acc.append(item * 2)\n    return acc\n",
        "def f(xs):\n    return [x * 2 for x in xs]\n",
        "def f(xs):\n    return list(map(lambda v: v * 2, xs))\n",
    ]);
    different(MAP_LOOP, "def f(xs):\n    return [len(x) for x in xs]\n");
    different(
        "def f(xs):\n    return [x * 2 for x in xs]\n",
        "def f(xs):\n    return [x * 3 for x in xs]\n",
    );
}

const FILTER_LOOP: &str = "def f(xs):\n    out = []\n    for x in xs:\n        if x % 2:\n            out.append(x)\n    return out\n";
const FILTER_CONTINUE: &str = "def f(xs):\n    out = []\n    for x in xs:\n        if not x % 2:\n            continue\n        out.append(x)\n    return out\n";
const FILTER_COMP: &str = "def f(xs):\n    return [x for x in xs if x % 2]\n";
const FILTER_BUILTIN: &str = "def f(xs):\n    return list(filter(lambda v: v % 2, xs))\n";

#[test]
fn filter_idiom_with_continue_and_builtin_coincide() {
    let lift = lifted(FILTER_LOOP);
    let Seq::Filter(p, inner) = &lift.term else {
        panic!("{lift:#?}")
    };
    input_param(&lift, inner);
    assert_eq!(opcode(&lift, *p), "py.operator.%");
    same(&[FILTER_LOOP, FILTER_CONTINUE, FILTER_COMP, FILTER_BUILTIN]);
    same(&[
        "def f(xs):\n    return [x for x in xs if x]\n",
        "def f(xs):\n    return list(filter(None, xs))\n",
        "def f(xs):\n    out = []\n    for x in xs:\n        if x:\n            out.append(x)\n    return out\n",
    ]);
    different(
        FILTER_LOOP,
        "def f(xs):\n    return [x for x in xs if not x % 2]\n",
    );
    different(FILTER_LOOP, MAP_LOOP);
}

#[test]
fn filter_with_transform_keeps_test_before_transform() {
    let source = "def f(xs):\n    out = []\n    for x in xs:\n        if x % 2:\n            out.append(x * 3)\n    return out\n";
    let lift = lifted(source);
    let Seq::Map(f, inner) = &lift.term else {
        panic!("{lift:#?}")
    };
    assert_eq!(opcode(&lift, *f), "py.operator.*");
    let Seq::Filter(p, inner) = inner.as_ref() else {
        panic!("{lift:#?}")
    };
    assert_eq!(opcode(&lift, *p), "py.operator.%");
    input_param(&lift, inner);
    same(&[
        source,
        "def f(xs):\n    return [x * 3 for x in xs if x % 2]\n",
        "def f(xs):\n    out = []\n    for x in xs:\n        if not x % 2:\n            continue\n        out.append(x * 3)\n    return out\n",
    ]);
    // The transform would run before the test: evaluation order differs.
    refused("def f(xs):\n    out = []\n    for x in xs:\n        y = x * 3\n        if x % 2:\n            out.append(y)\n    return out\n");
}

const FOLD_LOOP: &str =
    "def f(xs):\n    a = 0\n    for x in xs:\n        a += len(x)\n    return a\n";

#[test]
fn fold_add_is_a_left_fold_from_the_same_start() {
    let lift = lifted(FOLD_LOOP);
    let Seq::FoldAdd(z, inner) = &lift.term else {
        panic!("{lift:#?}")
    };
    assert!(
        matches!(node(&lift, *z), TermNode::Literal { value, .. } if value == "0"),
        "{lift:#?}"
    );
    let Seq::Map(f, inner) = inner.as_ref() else {
        panic!("{lift:#?}")
    };
    assert_eq!(opcode(&lift, *f), "py.call/builtins.len");
    input_param(&lift, inner);
    same(&[
        FOLD_LOOP,
        "def f(xs):\n    total = 0\n    for x in xs:\n        total = total + len(x)\n    return total\n",
        "def f(xs):\n    return sum(len(x) for x in xs)\n",
        "def f(xs):\n    return sum((len(x) for x in xs), 0)\n",
        "def f(xs):\n    return sum(map(len, xs))\n",
    ]);
    same(&[
        "def f(xs):\n    n = 0\n    for x in xs:\n        if x % 2:\n            n += 1\n    return n\n",
        "def f(xs):\n    return sum(1 for x in xs if x % 2)\n",
    ]);
    different(
        FOLD_LOOP,
        "def f(xs):\n    a = 1\n    for x in xs:\n        a += len(x)\n    return a\n",
    );
    different(FOLD_LOOP, "def f(xs):\n    return sum(map(len, xs), 1)\n");
}

#[test]
fn fold_add_refuses_inexact_or_unknown_domains() {
    // Element type unknown: lists or floats would differ from `sum`.
    refused("def f(xs):\n    a = 0\n    for x in xs:\n        a += x\n    return a\n");
    refused("def f(xs):\n    return sum(xs)\n");
    // Compensated float summation in `sum` differs from repeated `+=`.
    refused("def f(xs):\n    a = 0.0\n    for x in xs:\n        a += 1.5\n    return a\n");
    refused("def f(xs):\n    return sum((1.5 for x in xs), 0.0)\n");
    // In-place mutation of a mutable start value.
    refused("def f(xs):\n    a = []\n    for x in xs:\n        a += [len(x)]\n    return a\n");
    // Accumulator read elsewhere in the body.
    refused("def f(xs):\n    a = 0\n    for x in xs:\n        if a % 2:\n            a += 1\n    return a\n");
    refused("def f(xs, out):\n    a = 0\n    for x in xs:\n        a += 1\n        out.append(a)\n    return a\n");
}

const ANY_LOOP: &str =
    "def f(xs):\n    for x in xs:\n        if x % 2:\n            return True\n    return False\n";
const ALL_LOOP: &str = "def f(xs):\n    for x in xs:\n        if not x % 2:\n            return False\n    return True\n";

#[test]
fn any_and_all_short_circuit_idioms() {
    let any = lifted(ANY_LOOP);
    let Seq::Any(inner) = &any.term else {
        panic!("{any:#?}")
    };
    let Seq::Map(p, inner) = inner.as_ref() else {
        panic!("{any:#?}")
    };
    assert_eq!(opcode(&any, *p), "py.operator.%");
    input_param(&any, inner);
    let all = lifted(ALL_LOOP);
    let Seq::All(inner) = &all.term else {
        panic!("{all:#?}")
    };
    let Seq::Map(p, _) = inner.as_ref() else {
        panic!("{all:#?}")
    };
    assert_eq!(opcode(&all, *p), "py.operator.%");
    same(&[ANY_LOOP, "def f(xs):\n    return any(x % 2 for x in xs)\n"]);
    same(&[
        ALL_LOOP,
        "def f(xs):\n    return all(x % 2 for x in xs)\n",
        "def f(xs):\n    return all(map(lambda v: v % 2, xs))\n",
    ]);
    same(&[
        "def f(xs):\n    for x in xs:\n        if x:\n            return True\n    return False\n",
        "def f(xs):\n    return any(xs)\n",
    ]);
    different(ANY_LOOP, ALL_LOOP);
    different(
        ANY_LOOP,
        "def f(xs):\n    return any(not x % 2 for x in xs)\n",
    );
    // Empty input must give the opposite of the short-circuit value.
    refused("def f(xs):\n    for x in xs:\n        if x % 2:\n            return True\n    return True\n");
    refused(
        "def f(xs):\n    for x in xs:\n        if x % 2:\n            return 1\n    return 0\n",
    );
    // Work after the test changes the short-circuit step.
    refused("def f(xs):\n    for x in xs:\n        if x % 2:\n            print(x)\n            return True\n    return False\n");
}

#[test]
fn refuses_mutation_aliases_unknown_callbacks_and_exits() {
    let cases = [
        // iterable mutation
        "def f(xs):\n    out = []\n    for x in xs:\n        out.append(x)\n        xs.append(x)\n    return out\n",
        "def f(xs):\n    out = []\n    for x in out:\n        out.append(x)\n    return out\n",
        // external alias of the accumulator
        "def f(xs):\n    out = []\n    alias = out\n    g(alias)\n    for x in xs:\n        out.append(x)\n    return out\n",
        "def f(xs):\n    out = []\n    for x in xs:\n        out.append(x)\n        g(out)\n    return out\n",
        "def f(xs, out):\n    for x in xs:\n        out.append(x)\n    return out\n",
        "def f(xs):\n    out = [0]\n    for x in xs:\n        out.append(x)\n    return out\n",
        // unknown callbacks
        "def f(xs, g):\n    return [g(x) for x in xs]\n",
        "def f(xs):\n    return [g(x) for x in xs]\n",
        "def f(xs, g):\n    return list(map(g, xs))\n",
        "def f(xs):\n    return [x.y for x in xs]\n",
        // unexpected break / return
        "def f(xs):\n    out = []\n    for x in xs:\n        if x % 2:\n            break\n        out.append(x)\n    return out\n",
        "def f(xs):\n    out = []\n    for x in xs:\n        if x % 2:\n            return out\n        out.append(x)\n    return out\n",
        // suspension
        "def f(xs):\n    for x in xs:\n        yield x\n",
        "async def f(xs):\n    out = []\n    for x in xs:\n        out.append(await x)\n    return out\n",
        "async def f(xs):\n    out = []\n    async for x in xs:\n        out.append(x)\n    return out\n",
        // finally and handled exceptions
        "def f(xs):\n    out = []\n    try:\n        for x in xs:\n            out.append(x % 2)\n    finally:\n        out = []\n    return out\n",
        "def f(xs):\n    out = []\n    try:\n        for x in xs:\n            out.append(x % 2)\n    except Exception:\n        pass\n    return out\n",
        // unmodeled observable exception: an unused computation may raise
        "def f(xs):\n    out = []\n    for x in xs:\n        x % 0\n        out.append(x)\n    return out\n",
        // two insertions per iteration
        "def f(xs):\n    out = []\n    for x in xs:\n        out.append(x)\n        out.append(x)\n    return out\n",
        // comparison operators are not recorded by the IR
        "def f(xs):\n    return [x for x in xs if x > 1]\n",
        // nested loops
        "def f(xs):\n    out = []\n    for x in xs:\n        for y in x:\n            out.append(y)\n    return out\n",
        // closures created in the body capture late
        "def f(xs):\n    return [lambda: x for x in xs]\n",
        // keyword arguments and conditional expressions
        "def f(xs):\n    return sum(map(len, xs), start=0)\n",
        "def f(xs):\n    return [x if x else 1 for x in xs]\n",
    ];
    for source in cases {
        refused(source);
    }
}

#[test]
fn refuses_shadowed_builtins() {
    let source = "abs = print\ndef f(xs):\n    return [abs(x) for x in xs]\n";
    let ir = module(source);
    let id = ir.functions.iter().find(|f| f.id != 0).unwrap().id;
    assert!(lift_module_function(&ir, id, &core()).is_empty());
    let source = "def f(xs, len):\n    return list(map(len, xs))\n";
    refused(source);
    let source = "def f(xs):\n    list = tuple\n    return list(map(abs, xs))\n";
    refused(source);
}

#[test]
fn loop_target_used_after_the_loop_is_refused() {
    refused(
        "def f(xs):\n    out = []\n    for x in xs:\n        out.append(x)\n    return out, x\n",
    );
    refused("def f(xs):\n    a = 0\n    for x in xs:\n        a += 1\n    return a + x\n");
    refused("def f(xs):\n    for x in xs:\n        if x:\n            return True\n    print(x)\n    return False\n");
    // The comprehension scopes its own target, so a later `x` is unrelated.
    let lift = lifted("def f(xs, x):\n    out = [y * 2 for y in xs]\n    return out, x\n");
    assert!(matches!(lift.term, Seq::Map(..)));
}

#[test]
fn empty_laws_fail_closed_everywhere() {
    for source in [
        MAP_LOOP,
        MAP_COMP,
        MAP_BUILTIN,
        FILTER_LOOP,
        FOLD_LOOP,
        ANY_LOOP,
        ALL_LOOP,
    ] {
        let ir = module(source);
        let f = function(&ir);
        assert!(lift_function(f, &LawSet::empty()).is_empty());
        assert!(lift_module_function(&ir, 1, &LawSet::empty()).is_empty());
        for &header in &f.blocks.iter().map(|b| b.id).collect::<Vec<_>>() {
            assert!(lift(f, header, &LawSet::empty()).is_err());
        }
        let good = lifted(source);
        assert!(!equivalent_lifts(&good, &good, &LawSet::empty()));
        let world = analyze_world(f);
        assert!(!verify_lift_replay(f, &good, &world, &LawSet::empty()));
    }
}

#[test]
fn every_law_is_needed_and_conditions_are_enforced() {
    let lift_with = |laws: &LawSet, source: &str| {
        let ir = module(source);
        lift_module_function(&ir, 1, laws)
    };
    let full = core();
    for (key, _) in loop_v3::core_requirements() {
        let mut cells = full.cells.clone();
        cells.get_mut(&key).unwrap().verdict = LawVerdict::Rejected;
        let laws = LawSet::from_cells([7; 32], cells);
        // Each law is used by at least one idiom, and removing it refuses that idiom.
        let refused_somewhere = [
            MAP_LOOP,
            MAP_COMP,
            MAP_BUILTIN,
            FILTER_LOOP,
            FILTER_BUILTIN,
            FOLD_LOOP,
            ANY_LOOP,
            ALL_LOOP,
            "def f(xs):\n    return sum(1 for x in xs if x % 2)\n",
            "def f(xs):\n    return [~(x + 1) - (x & 3) ^ (x | 4) for x in xs]\n",
            "def f(xs):\n    return [(x // 2) << 1 >> 1 for x in xs]\n",
            "def f(xs):\n    return [x * 2 for x in xs]\n",
            "def f(xs):\n    return [bool(x) for x in xs]\n",
            "def f(xs):\n    return [int(x) for x in xs]\n",
            "def f(xs):\n    return [str(x) for x in xs]\n",
            "def f(xs):\n    return [ord(x) for x in xs]\n",
            "def f(xs):\n    return [chr(x) for x in xs]\n",
            "def f(xs):\n    return [x for x in xs if not x]\n",
            "def f(xs):\n    return any(xs)\n",
            "def f(xs):\n    return all(xs)\n",
        ]
        .iter()
        .any(|source| lift_with(&laws, source).len() < lift_with(&full, source).len());
        let rewrite = key.starts_with("python/loop-v3/rewrite/");
        assert!(refused_somewhere || rewrite, "{key} is never checked");
    }
    // A condition the lifter cannot establish keeps the law closed.
    let mut cells = full.cells.clone();
    cells.get_mut(loop_v3::SEQ_MAP).unwrap().verdict =
        LawVerdict::Conditional(vec!["docker-verified".into()]);
    let laws = LawSet::from_cells([9; 32], cells);
    assert!(lift_with(&laws, MAP_LOOP).is_empty());
    assert_eq!(lift_with(&laws, FILTER_LOOP).len(), 1);
    // Unknown keys are never consulted implicitly.
    let mut cells: BTreeMap<String, LawCell> = full.cells.clone();
    cells.retain(|key, _| !key.starts_with(loop_v3::OP_PREFIX));
    let laws = LawSet::from_cells([3; 32], cells);
    assert!(lift_with(&laws, MAP_LOOP).is_empty());
    assert!(lift_with(&laws, "def f(xs):\n    return [x for x in xs]\n").len() == 1);
}

#[test]
fn rewrites_are_certified_by_their_laws() {
    let mut cells = core().cells;
    cells.remove(loop_v3::REWRITE_TRUTH_DOUBLE_NEGATION);
    let laws = LawSet::from_cells([5; 32], cells);
    let ir = module(FILTER_CONTINUE);
    let continue_form = lift_module_function(&ir, 1, &laws).pop().expect("lifts");
    let plain = lifted(FILTER_COMP);
    assert!(!equivalent_lifts(&continue_form, &plain, &laws));
    let mut cells = core().cells;
    cells.remove(loop_v3::REWRITE_MAP_IDENTITY);
    let laws = LawSet::from_cells([6; 32], cells);
    let a = lifted("def f(xs):\n    return any(x for x in xs if x % 2)\n");
    let b = lifted("def f(xs):\n    for x in xs:\n        if x % 2:\n            if x:\n                return True\n    return False\n");
    assert!(equivalent_lifts(&a, &b, &core()));
    assert!(equivalent_lifts(&a, &b, &laws));
    // A producer that does not materialize the identity map.
    let mapped = lifted("def f(xs):\n    return any(xs)\n");
    assert!(matches!(&mapped.term, Seq::Any(inner) if matches!(inner.as_ref(), Seq::Map(..))));
    let bare = Lift {
        term: Seq::Any(Box::new(Seq::Input(0))),
        ..mapped.clone()
    };
    assert!(equivalent_lifts(&mapped, &bare, &core()));
    assert!(!equivalent_lifts(&mapped, &bare, &laws));
}

#[test]
fn canonical_digest_is_alpha_invariant() {
    let a = lifted("def f(xs, k):\n    out = []\n    for x in xs:\n        out.append(x * k)\n    return out\n");
    let b = lifted("def g(items, factor):\n    result = []\n    for item in items:\n        result.append(item * factor)\n    return result\n");
    let c = lifted("def f(xs, k):\n    return [k * x for x in xs]\n");
    let d = lifted("def f(xs, k):\n    return [x * k for x in xs]\n");
    assert_eq!(canonical_seq_digest(&a), canonical_seq_digest(&b));
    assert_eq!(canonical_seq_digest(&a), canonical_seq_digest(&d));
    assert_ne!(canonical_seq_digest(&a), canonical_seq_digest(&c));
    assert!(equivalent_lifts(&a, &d, &core()));
    assert!(!equivalent_lifts(&a, &c, &core()));
    let distinct: std::collections::BTreeSet<_> =
        [MAP_LOOP, FILTER_LOOP, FOLD_LOOP, ANY_LOOP, ALL_LOOP]
            .iter()
            .map(|s| canonical_seq_digest(&lifted(s)))
            .collect();
    assert_eq!(distinct.len(), 5);
}

#[test]
fn replay_checks_every_obligation_on_the_original_cfg() {
    let laws = core();
    for source in [
        MAP_LOOP,
        MAP_COMP,
        MAP_BUILTIN,
        FILTER_LOOP,
        FILTER_CONTINUE,
        FOLD_LOOP,
        ANY_LOOP,
        ALL_LOOP,
    ] {
        let ir = module(source);
        let f = function(&ir);
        let lifts = lift_function(f, &laws);
        assert_eq!(lifts.len(), 1, "{source}");
        let lift = &lifts[0];
        let world = analyze_world(f);
        assert!(verify_lift_replay(f, lift, &world, &laws), "{source}");
        assert!(verify_module_lift_replay(&ir, 1, lift, &world, &laws));
        let mut tampered = lift.clone();
        tampered.live_out += 1;
        assert!(!verify_lift_replay(f, &tampered, &world, &laws));
        let mut tampered = lift.clone();
        tampered.evidence.pop();
        assert!(!verify_lift_replay(f, &tampered, &world, &laws));
        let mut tampered = lift.clone();
        tampered.term = Seq::Any(Box::new(tampered.term));
        assert!(!verify_lift_replay(f, &tampered, &world, &laws));
        let mut tampered = lift.clone();
        if let Some(TermNode::Literal { value, .. }) = tampered
            .arena
            .nodes
            .iter_mut()
            .find(|n| matches!(n, TermNode::Literal { .. }))
        {
            value.push('1');
            assert!(!verify_lift_replay(f, &tampered, &world, &laws));
        }
        let mut stale = world.clone();
        stale.epoch += 1;
        assert!(!verify_lift_replay(f, lift, &stale, &laws));
    }
    // Generator and lambda forms need the module to be replayed.
    for source in [
        "def f(xs):\n    return sum(1 for x in xs if x % 2)\n",
        "def f(xs):\n    return list(map(lambda v: v * 2, xs))\n",
        "def f(xs):\n    return all(x % 2 for x in xs)\n",
    ] {
        let ir = module(source);
        let f = function(&ir);
        let lift = lifted(source);
        let world = analyze_world(f);
        assert!(
            verify_module_lift_replay(&ir, 1, &lift, &world, &laws),
            "{source}"
        );
        assert!(!verify_lift_replay(f, &lift, &world, &laws), "{source}");
    }
}

#[test]
fn lifts_record_regions_guards_and_evidence() {
    let ir = module(FILTER_LOOP);
    let f = function(&ir);
    let lift = lifted(FILTER_LOOP);
    let header = lift.blocks[0];
    assert!(f.blocks[header as usize]
        .insts
        .iter()
        .any(|inst| inst.opcode == "py.iter.next"));
    assert_eq!(lift.guards.len(), 2);
    let opcodes: Vec<_> = lift
        .evidence
        .iter()
        .map(|&id| {
            f.blocks
                .iter()
                .flat_map(|b| &b.insts)
                .find(|i| i.id == id)
                .unwrap()
                .opcode
                .as_str()
        })
        .collect();
    for expected in [
        "py.iter",
        "py.iter.next",
        "py.literal.list",
        "py.getattr_opaque",
        "py.call_opaque",
        "py.operator.%",
    ] {
        assert!(
            opcodes.contains(&expected),
            "{expected} missing from {opcodes:?}"
        );
    }
    let alloc = f
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .find(|i| i.opcode == "py.literal.list")
        .unwrap();
    assert_eq!(lift.live_out, alloc.results[0]);
    assert_eq!(LOOP_V3_PROFILE, "loop-v3");
    assert_eq!(lift.clone(), lift);
    let header_lift = lift_function(f, &core()).pop().unwrap();
    assert_eq!(header_lift, lift);
    assert_eq!(sci_norm::lift(f, header, &core()).unwrap(), lift);
}
