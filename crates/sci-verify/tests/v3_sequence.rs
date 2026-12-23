use sci_frontend_py::lower_python;
use sci_norm::{laws::loop_v3, LawSet, LawVerdict};
use sci_verify::{
    evaluate_function_coverage, verify_integer_python, verify_ir_equivalence,
    verify_module_equivalence, Options, VerifyOutcome,
};

fn core() -> LawSet {
    LawSet::python_loop_v3_core()
}
fn proof(a: &str, b: &str) -> VerifyOutcome {
    verify_integer_python(a, b, &core(), &Options::default().force_fallback(true))
}
fn proved(out: VerifyOutcome) {
    assert!(
        matches!(&out,VerifyOutcome::Equal{conditional:false,assumptions,..} if assumptions.is_empty()),
        "{out:?}"
    );
}
fn abstains(out: VerifyOutcome) {
    assert!(matches!(out, VerifyOutcome::Unknown { .. }), "{out:?}");
}

const MAP: &str = "def f(xs):\n out=[]\n for x in xs:\n  out.append(x*2)\n return out";
const COMP: &str = "def f(xs): return [v*2 for v in xs]";
const FILTER: &str = "def f(xs):\n out=[]\n for x in xs:\n  if x>0: out.append(x)\n return out";
const FOLD: &str = "def f(xs):\n total=0\n for x in xs:\n  total+=x\n return total";
const ANY: &str = "def f(xs):\n for x in xs:\n  if x>1: return True\n return False";
const ALL: &str = "def f(xs):\n for x in xs:\n  if not x>1: return False\n return True";

#[test]
fn five_inductions() {
    for (a, b) in [
        (MAP, COMP),
        (MAP, "def f(xs): return list(map(lambda x:x*2,xs))"),
        (FILTER, "def f(xs): return [v for v in xs if v>0]"),
        (FILTER, "def f(xs): return list(filter(lambda v:v>0,xs))"),
        (FOLD, "def f(xs): return sum(xs)"),
        (FOLD, "def f(xs): return sum(v for v in xs)"),
        (ANY, "def f(xs): return any(x>1 for x in xs)"),
        (ALL, "def f(xs): return all(x>1 for x in xs)"),
    ] {
        let result = proof(a, b);
        assert!(
            matches!(&result, VerifyOutcome::Equal { .. }),
            "{a} versus {b} {result:?}"
        );
        proved(result);
        proved(proof(b, a));
    }
}

#[test]
fn raw_ir_replays_only_closed_lifts() {
    let a = lower_python("a.py", MAP);
    let b = lower_python("b.py", COMP);
    a.validate().unwrap();
    b.validate().unwrap();
    let run = |laws: &LawSet| {
        verify_ir_equivalence(&a.functions[1], &b.functions[1], laws, &Options::default())
    };
    proved(run(&core()));
    abstains(run(&LawSet::empty()));
    for key in [
        loop_v3::ITER_NATIVE.to_string(),
        loop_v3::SEQ_MAP.into(),
        loop_v3::op("py.operator.*"),
    ] {
        let mut denied = core();
        denied.cells.get_mut(&key).unwrap().verdict = LawVerdict::Rejected;
        abstains(run(&denied));
    }
}

#[test]
fn adversarial_pairs() {
    for (class, a, b) in [
        ("boundary", ANY, "def f(xs): return any(x>=1 for x in xs)"),
        ("sign", MAP, "def f(xs): return [v*(-2) for v in xs]"),
        (
            "float",
            "def f(xs):\n a=0.0\n for x in xs: a+=x\n return a",
            "def f(xs): return sum(xs,0.0)",
        ),
        (
            "alias",
            "def f(xs):\n out=xs\n for x in xs: out.append(x*2)\n return out",
            COMP,
        ),
        (
            "exception",
            "def f(xs): return any([1//x for x in xs])",
            "def f(xs): return any(1//x for x in xs)",
        ),
        (
            "order",
            "def f(x): return g(x)+h(x)",
            "def f(x): return h(x)+g(x)",
        ),
        (
            "mutation",
            "def f(xs):\n xs.reverse()\n return [x*2 for x in xs]",
            COMP,
        ),
        (
            "opaque",
            "def f(xs):\n notify()\n return [x*2 for x in xs]",
            COMP,
        ),
        (
            "live target",
            "def f(xs):\n out=[]\n for x in xs: out.append(x*2)\n return x",
            COMP,
        ),
        (
            "return",
            "def f(xs):\n out=[x*2 for x in xs]\n return xs",
            COMP,
        ),
        (
            "short circuit",
            ANY,
            "def f(xs): return all(x>1 for x in xs)",
        ),
        ("start", FOLD, "def f(xs): return sum(xs,1)"),
    ] {
        assert!(
            !matches!(proof(a, b), VerifyOutcome::Equal { .. }),
            "{class}"
        );
    }
}

#[test]
fn language_and_snapshot_are_checked() {
    let mut m = lower_python("a.py", COMP);
    let verify = |m: &sci_ir::ModuleIr, s: &str| {
        verify_module_equivalence((m, 1, s), (m, 1, s), &core(), &Options::default())
    };
    proved(verify(&m, COMP));
    abstains(verify(&m, MAP));
    m.language = sci_ir::Language::Rust;
    abstains(verify(&m, COMP));
    abstains(verify(&m, "fn f(x:i64)->i64{x}"));
}

#[test]
fn scalar_backends_replay() {
    for fallback in [false, true] {
        let run = |a, b| {
            verify_integer_python(a, b, &core(), &Options::default().force_fallback(fallback))
        };
        proved(run("def f(x): return (x+2)*3", "def g(y): return 3*y+6"));
        proved(run("def f(x): return not (x<2)", "def g(y): return y>=2"));
        let out = run("def f(x): return x+1", "def g(y): return y-1");
        assert!(
            matches!(&out,VerifyOutcome::Different{counterexample,..} if counterexample.left!=counterexample.right && counterexample.reduced),
            "{out:?}"
        );
    }
    abstains(verify_integer_python(
        "def f(x): return x",
        "def f(x): return x",
        &LawSet::empty(),
        &Options::default(),
    ));
}

#[test]
fn coverage_is_independent_of_typed_pair_contract() {
    let run = |s: &str| evaluate_function_coverage((&lower_python("a.py", s), 1, s), &core());
    let m = run(MAP);
    assert!(
        !m.v2.closed && m.lift.replayed && m.combined.all_outputs,
        "{m:?}"
    );
    let out = run("def f(x): return (x, None)");
    assert!(
        out.world.closed && out.world.replayed && !out.v2.all_outputs,
        "{out:?}"
    );
    // The lift alone does not close a fold over untyped input, and +world
    // abstains on the loop. Combined folds it into a replayed summary.
    let fold = run(FOLD);
    assert!(
        !fold.lift.closed && !fold.world.closed && fold.combined.closed,
        "{fold:?}"
    );
    let opaque = run("def f(xs):\n notify()\n return [x*2 for x in xs]");
    assert!(
        !opaque.lift.closed && opaque.combined.closed && opaque.combined.local_regions > 0,
        "{opaque:?}"
    );
}

#[test]
fn untyped_sources_do_not_inherit_the_integer_contract() {
    let verify =
        |x, y| sci_verify::verify_python(x, y, &core(), &Options::default().force_fallback(true));
    abstains(verify("def f(x): return x+1-1", "def f(x): return x"));
    abstains(verify(
        "def f(x): return not (x<1)",
        "def f(x): return x>=1",
    ));
    abstains(verify(FOLD, "def f(xs): return sum(xs)"));
    proved(verify(
        "def f(x):\n y=x+1\n return y",
        "def g(x): return x+1",
    ));
    proved(verify(MAP, COMP));
    abstains(verify("def f(*xs): return xs", "def f(xs): return xs"));
}

#[test]
fn complementary_step_requires_integer_element_type() {
    let a = "def f(xs):\n for x in xs:\n  if x<=1: return False\n return True";
    let b = "def f(xs): return all(x>1 for x in xs)";
    proved(proof(a, b));
    abstains(sci_verify::verify_python(
        a,
        b,
        &core(),
        &Options::default(),
    ));
}

#[test]
fn world_replays_fresh_mutations_and_composed_outputs() {
    let run = |s: &str| evaluate_function_coverage((&lower_python("a.py", s), 1, s), &core());
    let local = run("def f(x):\n out=[]\n alias=out\n alias.append(x)\n return out");
    assert!(local.world.replayed && local.world.closed, "{local:?}");
    // A mutation of an escaped input is an ordered opaque step, not a gap.
    let mutated = run("def f(x):\n x.append(1)\n return x");
    assert!(
        mutated.world.closed && mutated.world.replayed,
        "{mutated:?}"
    );
    let joined = run("def f(xs): return ([x*2 for x in xs], None)");
    assert!(
        joined.combined.replayed && !joined.lift.closed && !joined.world.closed,
        "{joined:?}"
    );
    let notified = run("def f(xs): return ([x*2 for x in xs], notify())");
    assert!(
        !notified.lift.closed && !notified.world.closed && notified.combined.closed,
        "{notified:?}"
    );
}

#[test]
fn captures_stay_bound_to_their_formal_input() {
    let a = "def f(xs,k):\n out=[]\n for x in xs: out.append(x+k)\n return out";
    let b = "def f(k,xs):\n out=[]\n for x in xs: out.append(x+k)\n return out";
    let left = lower_python("a.py", a);
    let right = lower_python("b.py", b);
    let report = evaluate_function_coverage((&left, 1, a), &core());
    assert!(report.combined.replayed, "{report:?}");
    abstains(verify_module_equivalence(
        (&left, 1, a),
        (&right, 1, b),
        &core(),
        &Options::default(),
    ));
}

mod outcome {
    use super::*;
    use sci_ir::{FunctionIr, ModuleIr};
    use sci_norm::{analyze_world, Memory};
    use sci_verify::{
        evaluate_outcomes, replay_outcome_tree, Abstention, OutcomeModel, OutcomeTree, SymExpr,
    };

    fn lower(s: &str) -> ModuleIr {
        let m = lower_python("a.py", s);
        m.validate().unwrap();
        m
    }

    fn model(s: &str, loops: bool) -> Result<OutcomeModel, Abstention> {
        let m = lower(s);
        let f = &m.functions[1];
        let w = analyze_world(f);
        let out = evaluate_outcomes(f, &w, loops.then_some(&[][..]));
        if let Ok(model) = &out {
            assert_eq!(replay_outcome_tree(f, &w, model), Ok(()), "{s}");
            // An independent re-lowering reproduces the exact digest.
            let again = lower(s);
            let g = &again.functions[1];
            let other = evaluate_outcomes(g, &analyze_world(g), loops.then_some(&[][..]));
            assert_eq!(other.as_ref().map(|o| &o.digest), Ok(&model.digest), "{s}");
        }
        out
    }

    fn certified(s: &str) -> sci_verify::sequence::CoverageReport {
        let report = evaluate_function_coverage((&lower(s), 1, s), &core());
        assert!(
            report.world.all_outputs && report.world.replayed && report.world.closed,
            "{s} {report:?}"
        );
        assert!(report.combined.closed && report.blocker.is_none(), "{s}");
        report
    }

    fn leaves(t: &OutcomeTree) -> Vec<&OutcomeTree> {
        match t {
            OutcomeTree::Ite {
                then_branch,
                else_branch,
                ..
            } => {
                let mut out = leaves(then_branch);
                out.extend(leaves(else_branch));
                out
            }
            leaf => vec![leaf],
        }
    }

    fn opcodes(m: &OutcomeModel) -> Vec<&str> {
        m.steps.iter().map(|s| s.opcode.as_str()).collect()
    }

    #[test]
    fn pure_and_opaque_functions_evaluate_to_replayable_trees() {
        for s in [
            "def f(x, y):\n z = x + y\n return z * 2",
            "def f(x):\n if x > 1:\n  return 1\n return 2",
            "def f(x): return [x, (x, None), {1: x}, {2}]",
            "def f(x): return x[1:2], x[0]",
            "def f(a):\n b = a.y\n a.y = g(b)\n return b",
            "def f(x):\n if x:\n  raise ValueError(x)\n return x",
            "def f(a):\n try:\n  v = g(a)\n except ValueError as e:\n  return None\n return v",
            "def f(p):\n with open(p) as fh:\n  return fh.read()",
            "def f(x):\n import os\n return os.path.join(x, 'a')",
        ] {
            certified(s);
            let m = model(s, false).unwrap();
            assert!(!leaves(&m.tree).is_empty() && m.tree.paths() <= 64, "{s}");
        }
        // Integer literals are exact scalars: no dispatch, no opaque step.
        let lit = model("def f():\n a = 2\n return a * 3", false).unwrap();
        assert!(lit.steps.is_empty(), "{:?}", lit.steps);
        // Operators on untyped inputs may dispatch, so they stay opaque steps.
        let add = model("def f(x, y):\n z = x + y\n return z * 2", false).unwrap();
        assert_eq!(opcodes(&add), ["py.operator.+", "py.operator.*"]);
        let OutcomeTree::Ret { value, .. } = &add.tree else {
            panic!("{:?}", add.tree)
        };
        assert_eq!(
            add.arena[*value as usize],
            SymExpr::StepOut { step: 1, index: 0 }
        );
    }

    #[test]
    fn branches_raises_and_handlers_are_explicit() {
        let m = model("def f(x):\n if x > 1:\n  return 1\n return 2", false).unwrap();
        let OutcomeTree::Ite { cond, .. } = &m.tree else {
            panic!("{:?}", m.tree)
        };
        let test = match m.arena[*cond as usize] {
            SymExpr::Not(t) => t,
            _ => *cond,
        };
        assert!(matches!(m.arena[test as usize], SymExpr::Test(_)));
        assert_eq!(m.tree.paths(), 2);
        let raise = model("def f(x):\n if x:\n  raise ValueError(x)\n return x", false).unwrap();
        let kinds: Vec<_> = leaves(&raise.tree)
            .iter()
            .map(|l| matches!(l, OutcomeTree::Raise { .. }))
            .collect();
        assert_eq!(kinds, [true, false]);
        // The handler is reached only when the call raised.
        let handled = model(
            "def f(a):\n try:\n  v = g(a)\n except ValueError:\n  return None\n return v",
            false,
        )
        .unwrap();
        assert!(handled
            .arena
            .iter()
            .any(|e| matches!(e, SymExpr::Raised { .. })));
        assert!(handled.steps.iter().any(
            |s| s.opcode == "py.call_opaque" && s.exception == sci_verify::Propagation::Handled
        ));
    }

    #[test]
    fn opaque_steps_are_ordered_and_renew_versions() {
        let s = "def f(a):\n b = a.y\n a.y = g(b)\n h()\n return b";
        let m = lower(s);
        let f: &FunctionIr = &m.functions[1];
        let w = analyze_world(f);
        let model = evaluate_outcomes(f, &w, None).unwrap();
        assert_eq!(
            opcodes(&model),
            [
                "py.getattr_opaque",
                "py.call_opaque",
                "py.setattr",
                "py.call_opaque"
            ]
        );
        // One step per world event, in program order, never merged.
        let sites: Vec<_> = w
            .opaque_events
            .iter()
            .map(|e| match e {
                Memory::Opaque { site, .. } => *site,
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(
            model.steps.iter().map(|s| s.site).collect::<Vec<_>>(),
            sites
        );
        assert!(model.steps.windows(2).all(|p| p[0].site < p[1].site));
        // The input `a` is read at one version and written to a fresh one.
        let a = f.params[0];
        let read = model.steps[0].reads.iter().find(|r| r.0 == a).unwrap().1;
        let written = model.steps[2].writes.iter().find(|r| r.0 == a).unwrap().1;
        assert_ne!(read, written);
        assert!(matches!(
            model.arena[written as usize],
            SymExpr::VerStep { step: 2, .. }
        ));
        let OutcomeTree::Ret {
            value,
            escaped_versions,
            effects,
        } = &model.tree
        else {
            panic!("{:?}", model.tree)
        };
        // The return is the value read before the mutation, the escaped input
        // is at the version after the last step, and the trace has four steps.
        assert_eq!(
            model.arena[*value as usize],
            SymExpr::StepOut { step: 0, index: 0 }
        );
        let last = escaped_versions.iter().find(|r| r.0 == a).unwrap().1;
        assert!(matches!(
            model.arena[last as usize],
            SymExpr::VerStep { step: 3, .. }
        ));
        assert!(matches!(
            model.arena[*effects as usize],
            SymExpr::TraceStep { step: 3, .. }
        ));
        // Distinct epochs per step, all fresh.
        let mut versions: Vec<_> = model.steps.iter().flat_map(|s| &s.writes).collect();
        let n = versions.len();
        versions.sort();
        versions.dedup();
        assert_eq!(versions.len(), n);
    }

    #[test]
    fn divergent_joins_get_fresh_phi_versions() {
        let m = model(
            "def f(a, c):\n if c:\n  a.x = 1\n else:\n  a.y = 2\n return a",
            false,
        )
        .unwrap();
        assert!(m.arena.iter().any(|e| matches!(e, SymExpr::VerPhi { .. })));
        assert!(m
            .arena
            .iter()
            .any(|e| matches!(e, SymExpr::TracePhi { .. })));
        // Equal-depth branches never share a version.
        let writes: Vec<_> = m.steps.iter().flat_map(|s| &s.writes).collect();
        assert!(writes
            .iter()
            .all(|w| writes.iter().filter(|v| v.1 == w.1).count() == 1));
    }

    #[test]
    fn loops_are_summarized_only_in_combined() {
        let s = "def f(xs, d):\n for x in xs:\n  if x:\n   d.add(x)\n   return x\n return None";
        assert_eq!(model(s, false), Err(Abstention::Loop));
        let m = model(s, true).unwrap();
        assert_eq!(m.loops.len(), 1);
        let summary = m.steps.iter().find(|s| s.summary.is_some()).unwrap();
        assert!(summary
            .writes
            .iter()
            .all(|(_, v)| matches!(m.arena[*v as usize], SymExpr::VerStep { .. })));
        assert!(m
            .arena
            .iter()
            .any(|e| matches!(e, SymExpr::LoopExit { .. })));
        assert_eq!(m.tree.paths(), 2);
        let report = evaluate_function_coverage((&lower(s), 1, s), &core());
        assert!(!report.world.closed && report.combined.closed, "{report:?}");
        assert_eq!(report.world_blocker, Some("unlifted-loop"));
        // A replayed lift supplies the exact sequence term.
        let lifted = evaluate_function_coverage((&lower(MAP), 1, MAP), &core());
        assert!(lifted.combined.closed, "{lifted:?}");
    }

    #[test]
    fn unsupported_functions_abstain() {
        let mut long = String::from("def f(x):\n");
        for k in 0..70 {
            long.push_str(&format!(" if True:\n  return {k}\n"));
        }
        long.push_str(" return None\n");
        for (s, why) in [
            ("@dec\ndef f(x): return x", "entry-or-decorator"),
            ("async def f(x): return x", "entry-or-decorator"),
            ("def f(x):\n yield x", "async-await-yield"),
            (
                "def f(x):\n y = yield from x\n return y",
                "async-await-yield",
            ),
            ("def f(x): return eval(x)", "exec-eval-locals"),
            ("def f(x):\n exec(x)\n return 1", "exec-eval-locals"),
            ("def f(x):\n y = locals()\n return y", "exec-eval-locals"),
            ("def f(x) return x", "invalid-source-or-ir"),
            ("def f(x): return f(x)", "open-assumptions"),
        ] {
            let report = evaluate_function_coverage((&lower_python("a.py", s), 1, s), &core());
            for mode in [report.v2, report.lift, report.world, report.combined] {
                assert!(!(mode.all_outputs && mode.replayed && mode.closed), "{s}");
            }
            if why != "open-assumptions" {
                assert!(
                    !report.combined.all_outputs && !report.combined.closed,
                    "{s}"
                );
            }
            assert_eq!(report.blocker, Some(why), "{s} {report:?}");
        }
        // More than 64 explicit exits exceed the path budget.
        assert_eq!(model(&long, true), Err(Abstention::PathBudget));
        let mut big = String::from("def f(x):\n");
        for k in 0..300 {
            big.push_str(&format!(" x = g(x, {k})\n"));
        }
        big.push_str(" return x\n");
        let report = evaluate_function_coverage((&lower_python("a.py", &big), 1, &big), &core());
        assert!(!report.combined.all_outputs && report.blocker == Some("budget"));
    }

    #[test]
    fn opaque_order_and_dependence_never_prove_equal() {
        let opts = Options::default().force_fallback(true);
        for (a, b) in [
            (
                "def f(x):\n g(x)\n h(x)\n return x",
                "def f(x):\n h(x)\n g(x)\n return x",
            ),
            (
                "def f(x): return g(x) + h(x)",
                "def f(x): return h(x) + g(x)",
            ),
            ("def f(x): return g(x)", "def f(x): return h(x)"),
            ("def f(x): return g(x)", "def f(x): return g(x)"),
            ("def f(x):\n x.append(1)\n return x", "def f(x): return x"),
            (
                "def f(x):\n y = x.a\n x.a = 1\n return y",
                "def f(x):\n x.a = 1\n return x.a",
            ),
        ] {
            let (l, r) = (lower(a), lower(b));
            abstains(verify_ir_equivalence(
                &l.functions[1],
                &r.functions[1],
                &core(),
                &opts,
            ));
            abstains(verify_module_equivalence(
                (&l, 1, a),
                (&r, 1, b),
                &core(),
                &opts,
            ));
            assert!(!matches!(
                sci_verify::verify_python(a, b, &core(), &opts),
                VerifyOutcome::Equal { .. }
            ));
            // Both sides are still fully modeled, with distinct trees when
            // the opaque order or target differs.
            let (x, y) = (model(a, false).unwrap(), model(b, false).unwrap());
            assert!(!x.steps.is_empty());
            if a != b {
                assert_ne!(x.digest, y.digest, "{a} {b}");
            }
        }
    }
}
