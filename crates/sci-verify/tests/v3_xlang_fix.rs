//! V3-3 Fix-Xlang: `dynamic_params`, indexed `while` loops, exact zero
//! remainders (divisibility), guarded non-negative floor-division
//! decomposition, and their traps.
//!
//! Non-Python fixtures are the canonical IR emitted by the real Go,
//! TypeScript / JavaScript and Rust frontends for the sibling sources in
//! `tests/fixtures/xlang` (sci-verify cannot depend on those frontends).

#[path = "support/ir_json.rs"]
mod ir_json;
#[path = "../../sci-norm/tests/laws_support/mod.rs"]
mod laws_support;

use laws_support::{reject_cell, sha256, VERDICTS};
use sci_frontend_py::lower_python;
use sci_ir::{Language, ModuleIr};
use sci_norm::LawSet;
use sci_verify::*;
use std::time::Duration;

struct Fx {
    module: ModuleIr,
    source: &'static str,
}

macro_rules! fixture {
    ($name:literal) => {
        Fx {
            module: ir_json::module(include_str!(concat!("fixtures/xlang/", $name, ".ir.json"))),
            source: include_str!(concat!("fixtures/xlang/", $name)),
        }
    };
}

fn py(source: &'static str) -> Fx {
    Fx {
        module: lower_python("f.py", source),
        source,
    }
}

fn laws() -> LawSet {
    LawSet::embedded().expect("pinned registry authenticates")
}

fn fallback() -> Options {
    Options::default()
        .force_fallback(true)
        .with_timeout(Duration::from_secs(30))
}

fn z3() -> Options {
    Options::default().with_timeout(Duration::from_secs(30))
}

/// The polyglot contract shape: bounded integers, bounded sequences, and
/// unannotated dynamic parameters typed by the contract.
fn contract(limit: u64, len: Option<u64>) -> CrossLanguageOptions {
    CrossLanguageOptions {
        input_bound: Some(limit),
        max_seq_len: len,
        dynamic_params: true,
        ..Default::default()
    }
}

fn run(
    a: &Fx,
    b: &Fx,
    laws: &LawSet,
    options: &Options,
    c: &CrossLanguageOptions,
) -> VerifyOutcome {
    verify_ir_equivalence_with_laws(
        (&a.module, 1, a.source),
        (&b.module, 1, b.source),
        laws,
        options,
        c,
    )
}

fn check(a: &Fx, b: &Fx, laws: &LawSet, c: &CrossLanguageOptions) -> VerifyOutcome {
    run(a, b, laws, &fallback(), c)
}

fn assert_equal(outcome: &VerifyOutcome) {
    match outcome {
        VerifyOutcome::Equal {
            conditional,
            assumptions,
            backend,
            ..
        } => {
            assert!(*conditional, "cross-language proofs carry their contract");
            assert!(!assumptions.is_empty());
            assert!(backend.starts_with("cross-language/"), "{backend}");
        }
        other => panic!("expected Equal, got {other:?}"),
    }
}

/// `Equal` in both directions, on the in-process solver and (when present)
/// with Z3 enabled.
fn assert_equal_both(a: &Fx, b: &Fx, laws: &LawSet, c: &CrossLanguageOptions) {
    for options in [fallback(), z3()] {
        assert_equal(&run(a, b, laws, &options, c));
        assert_equal(&run(b, a, laws, &options, c));
    }
}

fn assert_never_equal(a: &Fx, b: &Fx, laws: &LawSet, c: &CrossLanguageOptions) {
    for options in [fallback(), z3()] {
        for outcome in [run(a, b, laws, &options, c), run(b, a, laws, &options, c)] {
            assert!(
                !matches!(outcome, VerifyOutcome::Equal { .. }),
                "false proof: {outcome:?}"
            );
        }
    }
}

fn assert_different(outcome: &VerifyOutcome) -> &Counterexample {
    match outcome {
        VerifyOutcome::Different { counterexample, .. } => counterexample,
        other => panic!("expected Different, got {other:?}"),
    }
}

fn assert_unknown_with(outcome: &VerifyOutcome, needle: &str) {
    match outcome {
        VerifyOutcome::Unknown { missing, .. } => {
            assert!(missing.iter().any(|m| m.contains(needle)), "{missing:?}");
        }
        other => panic!("expected Unknown ({needle}), got {other:?}"),
    }
}

const PY_KEEP: &str =
    "def f(xs: list[int]) -> list[int]:\n    return [x for x in xs if x % 2 == 0]\n";
const PY_KEEP_WHILE: &str = "def f(xs: list[int]) -> list[int]:\n    out = []\n    i = 0\n    while i < len(xs):\n        if xs[i] % 2 == 0:\n            out.append(xs[i])\n        i += 1\n    return out\n";
const PY_KEEP_DYNAMIC: &str = "def f(xs):\n    out = []\n    i = 0\n    while i < len(xs):\n        if xs[i] % 2 == 0:\n            out.append(xs[i])\n        i += 1\n    return out\n";
const PY_SUM: &str =
    "def f(xs: list[int]) -> int:\n    acc = 0\n    for x in xs:\n        acc += x * 2\n    return acc\n";
const PY_SUM_WHILE: &str = "def f(xs: list[int]) -> int:\n    acc = 0\n    i = 0\n    while i < len(xs):\n        acc += xs[i] * 2\n        i += 1\n    return acc\n";
const PY_COUNT: &str =
    "def f(xs: list[int], k: int) -> int:\n    return len([x for x in xs if x > k])\n";
const PY_MAP: &str = "def f(xs: list[int]) -> list[int]:\n    return [x * 3 - 1 for x in xs]\n";
const PY_EVEN: &str = "def f(a: int) -> bool:\n    return a % 2 == 0\n";
const PY_NOT_THIRD: &str = "def f(a: int) -> bool:\n    return a % 3 != 0\n";
const PY_CEILISH: &str =
    "def f(x: int) -> int:\n    if x < 0:\n        return 0\n    return (x + 7) // 3\n";
const PY_CEILISH_UNGUARDED: &str = "def f(x: int) -> int:\n    return (x + 7) // 3\n";
const PY_CEILISH_VAR: &str = "def f(x: int, k: int, d: int) -> int:\n    if x < 0 or k < 0 or d <= 0:\n        return 0\n    return (x + k) // d\n";

#[test]
fn new_fixtures_are_real_frontend_output() {
    for (fx, language) in [
        (fixture!("wl_filter.ts"), Language::TypeScript),
        (fixture!("wl_filter.js"), Language::JavaScript),
        (fixture!("wl_filter.go"), Language::Go),
        (fixture!("wl_filter.rs"), Language::Rust),
        (fixture!("dz_even.go"), Language::Go),
        (fixture!("fd_floor.ts"), Language::TypeScript),
        (fixture!("fd_quot.rs"), Language::Rust),
    ] {
        assert_eq!(fx.module.language, language);
        assert_eq!(
            fx.module.files[0].digest,
            blake3::hash(fx.source.as_bytes()).to_hex().as_str()
        );
    }
    let default = CrossLanguageOptions::default();
    assert!(!default.dynamic_params);
    assert_eq!(default.input_bound, None);
    assert_eq!(default.max_seq_len, None);
}

#[test]
fn dynamic_params_type_unannotated_sides_only_when_enabled() {
    let laws = laws();
    let strict = CrossLanguageOptions {
        dynamic_params: false,
        ..contract(1000, Some(16))
    };
    // Unannotated JavaScript and Python are refused by default...
    for (a, b) in [
        (fixture!("wl_filter.js"), py(PY_KEEP)),
        (py(PY_KEEP_DYNAMIC), fixture!("wl_filter.go")),
        (fixture!("dz_odd.js"), py(PY_NOT_THIRD)),
    ] {
        assert_unknown_with(&check(&a, &b, &laws, &strict), "parameter type");
        assert_unknown_with(&check(&b, &a, &laws, &strict), "parameter type");
    }
    // ...and receive the counterpart's declared sort under the contract.
    let dynamic = contract(1000, Some(16));
    assert_equal_both(&fixture!("wl_filter.js"), &py(PY_KEEP), &laws, &dynamic);
    assert_equal_both(
        &py(PY_KEEP_DYNAMIC),
        &fixture!("wl_filter.rs"),
        &laws,
        &dynamic,
    );
    // Both sides unannotated: the sort inferred from use (a sequence).
    assert_equal_both(
        &py(PY_KEEP_DYNAMIC),
        &fixture!("wl_filter.js"),
        &laws,
        &dynamic,
    );
    match check(&fixture!("wl_filter.js"), &py(PY_KEEP), &laws, &dynamic) {
        VerifyOutcome::Equal { assumptions, .. } => assert!(
            assumptions.iter().any(|a| a.contains("dynamic_params")),
            "{assumptions:?}"
        ),
        other => panic!("{other:?}"),
    }
    // Annotated sides are unaffected by the flag.
    assert_equal_both(&fixture!("wl_filter.go"), &py(PY_KEEP), &laws, &strict);
}

#[test]
fn while_filter_loops_are_equal_across_all_frontends() {
    let laws = laws();
    let c = contract(1000, Some(16));
    let sides = [
        py(PY_KEEP),
        py(PY_KEEP_WHILE),
        fixture!("wl_filter.ts"),
        fixture!("wl_filter.js"),
        fixture!("wl_filter.go"),
        fixture!("wl_filter.rs"),
    ];
    for (i, a) in sides.iter().enumerate() {
        for b in &sides[i + 1..] {
            assert_equal_both(a, b, &laws, &c);
        }
    }
}

#[test]
fn while_fold_count_and_map_loops_are_equal() {
    let laws = laws();
    let c = contract(1000, Some(16));
    for foreign in [
        fixture!("wl_sum.ts"),
        fixture!("wl_sum.go"),
        fixture!("wl_sum.rs"),
    ] {
        assert_equal_both(&foreign, &py(PY_SUM), &laws, &c);
        assert_equal_both(&foreign, &py(PY_SUM_WHILE), &laws, &c);
    }
    for foreign in [
        fixture!("wl_count.ts"),
        fixture!("wl_count.go"),
        fixture!("wl_count.rs"),
    ] {
        assert_equal_both(&foreign, &py(PY_COUNT), &laws, &c);
    }
    let maps = [
        py(PY_MAP),
        fixture!("wl_map.ts"),
        fixture!("wl_map.go"),
        fixture!("wl_map.rs"),
    ];
    for (i, a) in maps.iter().enumerate() {
        for b in &maps[i + 1..] {
            assert_equal_both(a, b, &laws, &c);
        }
    }
    // A while fold still needs a length bound to stay exact.
    assert_unknown_with(
        &check(
            &fixture!("wl_sum.go"),
            &py(PY_SUM),
            &laws,
            &contract(1000, None),
        ),
        "max_seq_len",
    );
}

#[test]
fn off_by_one_stride_start_and_break_while_traps_are_never_equal() {
    let laws = laws();
    let c = contract(1000, Some(16));
    let reference = py(PY_SUM);
    // `i = 1`, `< len - 1`, stride 2, a data-dependent step, and an early
    // `break` all diverge on a witness vector.
    for trap in [
        fixture!("wl_sum_start1.go"),
        fixture!("wl_sum_short.go"),
        fixture!("wl_sum_stride.rs"),
        fixture!("wl_sum_cond_step.ts"),
        fixture!("wl_sum_break.go"),
    ] {
        let outcome = check(&trap, &reference, &laws, &c);
        let witness = assert_different(&outcome);
        assert!(witness.inputs["p0"].as_array().is_some(), "{witness:?}");
        assert_never_equal(&trap, &reference, &laws, &c);
    }
    // `i <= length - 1` is outside the recognized single pass.
    assert_never_equal(&fixture!("wl_sum_le.ts"), &reference, &laws, &c);
}

#[test]
fn zero_remainder_tests_are_equal_even_on_negative_dividends() {
    let laws = laws();
    let c = contract(1000, None);
    let evens = [
        py(PY_EVEN),
        fixture!("dz_even.ts"),
        fixture!("dz_even.go"),
        fixture!("dz_even.rs"),
    ];
    for (i, a) in evens.iter().enumerate() {
        for b in &evens[i + 1..] {
            assert_equal_both(a, b, &laws, &c);
        }
    }
    // `!= 0` (JavaScript `!==`) on an unannotated dynamic parameter.
    assert_equal_both(&fixture!("dz_odd.js"), &py(PY_NOT_THIRD), &laws, &c);
    // Restricted to negative dividends only, the zero test still agrees
    // with the floor-modulo model: `a % 2 == 0` on `a < 0`.
    let negative =
        py("def f(a: int) -> bool:\n    if a >= 0:\n        return False\n    return a % 2 == 0\n");
    let shifted = py("def f(a: int) -> bool:\n    if a >= 0:\n        return False\n    return (a + 2) % 2 == 0\n");
    for (x, y) in [(&negative, &shifted), (&shifted, &negative)] {
        let outcome = run(x, y, &laws, &z3(), &c);
        if resolve_z3_binary().is_some() {
            assert_equal(&outcome);
        } else {
            assert!(
                !matches!(outcome, VerifyOutcome::Equal { .. }),
                "{outcome:?}"
            );
        }
    }
}

#[test]
fn nonzero_remainder_comparisons_are_refuted_never_equal() {
    let laws = laws();
    let c = contract(1000, None);
    // (-7) % 3 is 2 in Python but -1 in TypeScript / Go: `== 1` and `== 2`
    // are never generalized from the zero test.
    let one = py("def f(a: int) -> bool:\n    return a % 3 == 1\n");
    let two = py("def f(a: int) -> bool:\n    return a % 3 == 2\n");
    let witness = assert_different(&check(&fixture!("dz_rem1.ts"), &one, &laws, &c)).clone();
    assert!(witness.inputs["p0"].as_i64().unwrap() < 0, "{witness:?}");
    let witness = assert_different(&check(&fixture!("dz_rem2.go"), &two, &laws, &c)).clone();
    assert!(witness.inputs["p0"].as_i64().unwrap() < 0, "{witness:?}");
    assert_never_equal(&fixture!("dz_rem1.ts"), &one, &laws, &c);
    assert_never_equal(&fixture!("dz_rem2.go"), &two, &laws, &c);
    // The remainder value itself (not only its zero test) stays floor vs
    // truncated on negative dividends.
    let remainder = py("def f(a: int) -> int:\n    return a % 4\n");
    assert_different(&check(&fixture!("rem.go"), &remainder, &laws, &c));
    assert_never_equal(&fixture!("rem.go"), &remainder, &laws, &c);
    // A remainder also used outside a zero test keeps the strict rule.
    let mixed = py("def f(a: int) -> bool:\n    r = a % 2\n    return r == 0 or r == 1\n");
    assert_never_equal(&fixture!("dz_even.go"), &mixed, &laws, &c);
}

#[test]
fn int64_min_remainder_by_minus_one_is_refuted_and_never_proved() {
    let laws = laws();
    // Default contract: full int64 operands. Go yields 0 for MIN % -1 where
    // Rust panics.
    let open = CrossLanguageOptions::default();
    let outcome = check(&fixture!("dz_var.go"), &fixture!("dz_var.rs"), &laws, &open);
    let witness = assert_different(&outcome);
    assert_eq!(witness.inputs["p0"], serde_json::json!(i64::MIN));
    assert_eq!(witness.inputs["p1"], serde_json::json!(-1));
    assert_eq!(witness.right, serde_json::json!({"abrupt": "overflow"}));
    assert_never_equal(&fixture!("dz_var.go"), &fixture!("dz_var.rs"), &laws, &open);
    // Go and Python agree on MIN % -1 but the 2^53 / int64 bounds of the
    // cross-profile law are not proved on the open domain: never Equal.
    let python = py("def f(a: int, d: int) -> bool:\n    if d == 0:\n        return False\n    return a % d == 0\n");
    assert_never_equal(&fixture!("dz_var.go"), &python, &laws, &open);
    // A divisor that may be zero is never a proof either.
    assert_never_equal(
        &py("def f(a: int, d: int) -> bool:\n    return a % d == 0\n"),
        &python,
        &laws,
        &contract(1000, None),
    );
}

#[test]
fn guarded_variable_divisibility_needs_z3_and_is_equal() {
    let laws = laws();
    let c = contract(1000, None);
    {
        let options = z3();
        for (a, b) in [
            (fixture!("dz_var_pos.ts"), fixture!("dz_var_pos.go")),
            (
                fixture!("dz_var_pos.go"),
                py("def f(a: int, d: int) -> bool:\n    if d <= 0:\n        return False\n    return a % d == 0\n"),
            ),
        ] {
            for outcome in [run(&a, &b, &laws, &options, &c), run(&b, &a, &laws, &options, &c)] {
                if resolve_z3_binary().is_some() {
                    assert_equal(&outcome);
                } else {
                    assert!(
                        !matches!(outcome, VerifyOutcome::Equal { .. }),
                        "{outcome:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn guarded_floor_division_decomposition_is_equal_in_every_spelling() {
    let laws = laws();
    let c = contract(1000, None);
    let sides = [
        py(PY_CEILISH),
        fixture!("fd_floor.ts"),
        fixture!("fd_trunc.js"),
        fixture!("fd_quot.go"),
        fixture!("fd_quot.rs"),
        fixture!("fd_naive.go"),
    ];
    for (i, a) in sides.iter().enumerate() {
        for b in &sides[i + 1..] {
            assert_equal_both(a, b, &laws, &c);
        }
    }
    // Variable addend and divisor, `x, k >= 0`, `d > 0`: non-linear, Z3.
    let python = py(PY_CEILISH_VAR);
    for foreign in [fixture!("fd_var.go"), fixture!("fd_var.ts")] {
        for outcome in [
            run(&foreign, &python, &laws, &z3(), &c),
            run(&python, &foreign, &laws, &z3(), &c),
        ] {
            if resolve_z3_binary().is_some() {
                assert_equal(&outcome);
            } else {
                assert!(
                    !matches!(outcome, VerifyOutcome::Equal { .. }),
                    "{outcome:?}"
                );
            }
        }
    }
}

#[test]
fn unguarded_floor_division_decomposition_is_refuted() {
    let laws = laws();
    let c = contract(1000, None);
    // Without `x >= 0` the decomposition diverges from Python on a negative
    // input, against both the guarded and the unguarded Python.
    for foreign in [fixture!("fd_unguarded.ts"), fixture!("fd_unguarded.go")] {
        for python in [py(PY_CEILISH), py(PY_CEILISH_UNGUARDED)] {
            let outcome = check(&foreign, &python, &laws, &c);
            let witness = assert_different(&outcome);
            assert!(witness.inputs["p0"].as_i64().unwrap() < 0, "{witness:?}");
            assert_never_equal(&foreign, &python, &laws, &c);
        }
    }
    // Guarded Go against unguarded Python: different on negatives.
    assert_different(&check(
        &fixture!("fd_quot.go"),
        &py(PY_CEILISH_UNGUARDED),
        &laws,
        &c,
    ));
}

#[test]
fn floor_division_overflow_and_precision_traps_are_never_equal() {
    let laws = laws();
    // Open int64 domain: `(x + 7) / 3` wraps in Go near int64::MAX while
    // Python stays exact.
    let open = CrossLanguageOptions::default();
    let witness = assert_different(&check(
        &fixture!("fd_naive.go"),
        &py(PY_CEILISH),
        &laws,
        &open,
    ))
    .clone();
    assert!(
        witness.inputs["p0"].as_i64().unwrap() > i64::MAX - 7,
        "{witness:?}"
    );
    assert_never_equal(&fixture!("fd_naive.go"), &py(PY_CEILISH), &laws, &open);
    // Beyond 2^52 the JavaScript quotient `Math.floor(x / 3)` is not provably
    // exact (IEEE-754 rounding): never proved.
    let wide = contract(1 << 53, None);
    assert_never_equal(&fixture!("fd_floor.ts"), &py(PY_CEILISH), &laws, &wide);
    assert_never_equal(
        &fixture!("fd_trunc.js"),
        &fixture!("fd_quot.rs"),
        &laws,
        &wide,
    );
}

#[test]
fn empty_and_rejected_laws_disable_the_new_proofs() {
    let laws = laws();
    let c = contract(1000, Some(16));
    let empty = LawSet::empty();
    for (a, b) in [
        (fixture!("wl_filter.ts"), py(PY_KEEP)),
        (fixture!("wl_sum.go"), py(PY_SUM)),
        (fixture!("wl_count.rs"), py(PY_COUNT)),
        (fixture!("wl_map.go"), fixture!("wl_map.rs")),
        (fixture!("dz_even.go"), py(PY_EVEN)),
        (fixture!("fd_floor.ts"), py(PY_CEILISH)),
    ] {
        for outcome in [check(&a, &b, &empty, &c), check(&b, &a, &empty, &c)] {
            assert!(
                matches!(outcome, VerifyOutcome::Unknown { .. }),
                "{outcome:?}"
            );
        }
    }
    // The divisibility proof rests on each side's own `%` cell and on the
    // cross-profile `%` cell over `|a| % |b|`.
    let (go, python) = (fixture!("dz_even.go"), py(PY_EVEN));
    assert_equal(&check(&go, &python, &laws, &c));
    for cell in ["cross/go-python/division/op/rem", "go/division/op/rem"] {
        let bytes = reject_cell(VERDICTS, cell);
        let rejected = LawSet::load_verified(&bytes, sha256(&bytes)).unwrap();
        assert_unknown_with(&check(&go, &python, &rejected, &c), "division/op/rem");
        assert_unknown_with(&check(&python, &go, &rejected, &c), "division/op/rem");
    }
    // Rejecting the cross-profile quotient law disables the decomposition.
    let bytes = reject_cell(VERDICTS, "cross/python-typescript/division/op/quot");
    let rejected = LawSet::load_verified(&bytes, sha256(&bytes)).unwrap();
    assert_unknown_with(
        &check(&fixture!("fd_floor.ts"), &py(PY_CEILISH), &rejected, &c),
        "division/op/quot",
    );
}

#[test]
fn pre_screened_pairs_keep_their_verdicts_and_cache_keys() {
    let laws = laws();
    let c = contract(1000, Some(16));
    // A different pair is refuted by the native pre-screen with a replayed
    // witness, deterministically and under one cache key.
    let a = fixture!("wl_filter.go");
    let b = py("def f(xs: list[int]) -> list[int]:\n    return [x for x in xs if x % 2 != 0]\n");
    let first = check(&a, &b, &laws, &c);
    let second = check(&a, &b, &laws, &c);
    assert_different(&first);
    assert_eq!(first.cache_key(), second.cache_key());
    assert!(first.cache_key().is_some());
    // An arity mismatch is refused before any lowering or solving.
    assert_unknown_with(
        &check(&fixture!("wl_count.go"), &py(PY_SUM), &laws, &c),
        "arity",
    );
    // A proved pair under the same contract keeps a stable key.
    let x = check(&fixture!("wl_sum.rs"), &py(PY_SUM), &laws, &c);
    let y = check(&fixture!("wl_sum.rs"), &py(PY_SUM), &laws, &c);
    assert_equal(&x);
    assert_eq!(x.cache_key(), y.cache_key());
}
