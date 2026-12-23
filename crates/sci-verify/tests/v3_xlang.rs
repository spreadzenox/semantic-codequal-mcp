//! V3-3 cross-language verification and law gating of every sci-verify path.
//!
//! Non-Python fixtures are the canonical IR emitted by the real Go,
//! TypeScript and Rust frontends for the sibling sources in
//! `tests/fixtures/xlang` (sci-verify cannot depend on those frontends).

#[path = "support/ir_json.rs"]
mod ir_json;
#[path = "../../sci-norm/tests/laws_support/mod.rs"]
mod laws_support;

use laws_support::{reject_cell, sha256, VERDICTS};
use sci_frontend_py::lower_python;
use sci_ir::{Language, ModuleIr};
use sci_norm::{LawSet, LawVerdict, ProbeError};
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

fn options() -> Options {
    Options::default()
        .force_fallback(true)
        .with_timeout(Duration::from_secs(30))
}

fn bound(limit: u64) -> CrossLanguageOptions {
    CrossLanguageOptions {
        input_bound: Some(limit),
        ..Default::default()
    }
}

fn check(a: &Fx, b: &Fx, laws: &LawSet, contract: &CrossLanguageOptions) -> VerifyOutcome {
    verify_ir_equivalence_with_laws(
        (&a.module, 1, a.source),
        (&b.module, 1, b.source),
        laws,
        &options(),
        contract,
    )
}

fn assert_equal(outcome: &VerifyOutcome) -> String {
    match outcome {
        VerifyOutcome::Equal {
            conditional,
            assumptions,
            cache_key,
            backend,
        } => {
            assert!(*conditional, "cross-language proofs carry their contract");
            assert!(!assumptions.is_empty());
            assert!(backend.starts_with("cross-language/"), "{backend}");
            cache_key.clone()
        }
        other => panic!("expected Equal, got {other:?}"),
    }
}

fn assert_not_equal(outcome: &VerifyOutcome) {
    assert!(
        !matches!(outcome, VerifyOutcome::Equal { .. }),
        "false proof: {outcome:?}"
    );
}

fn assert_different(outcome: &VerifyOutcome) -> &Counterexample {
    match outcome {
        VerifyOutcome::Different { counterexample, .. } => counterexample,
        other => panic!("expected Different, got {other:?}"),
    }
}

const PY_LINEAR: &str = "def f(a: int, b: int) -> int:\n    return a * 2 + b\n";
const PY_DISTANCE: &str =
    "def f(a: int, b: int) -> int:\n    if a < b:\n        return b - a\n    return a - b\n";
const PY_GUARD: &str = "def f(a: int, b: int) -> bool:\n    return not (a > b) and b != 3\n";
const PY_CLAMP: &str = "def f(x: int, flip: bool) -> int:\n    y = x * 3\n    if flip:\n        y = -y\n    return 100 if y > 100 else y\n";
const PY_HALVE: &str = "def f(a: int) -> int:\n    return a // 2\n";
const PY_REM: &str = "def f(a: int) -> int:\n    return a % 4\n";
const PY_INCREMENT: &str = "def f(a: int) -> int:\n    return a + 1\n";
const PY_TRIPLE: &str = "def f(a: int) -> int:\n    return a * 3\n";

#[test]
fn fixtures_are_real_frontend_output() {
    for (fx, language) in [
        (fixture!("linear.go"), Language::Go),
        (fixture!("distance.ts"), Language::TypeScript),
        (fixture!("guard.rs"), Language::Rust),
    ] {
        assert_eq!(fx.module.language, language);
        assert_eq!(
            fx.module.files[0].digest,
            blake3::hash(fx.source.as_bytes()).to_hex().as_str()
        );
    }
    assert_eq!(probe_profile(Language::Python, false), Some("python"));
    assert_eq!(
        probe_profile(Language::TypeScript, false),
        Some("typescript")
    );
    assert_eq!(
        probe_profile(Language::JavaScript, false),
        Some("javascript")
    );
    assert_eq!(probe_profile(Language::Go, false), Some("go"));
    assert_eq!(probe_profile(Language::Rust, false), Some("rust-debug"));
    assert_eq!(probe_profile(Language::Rust, true), Some("rust-release"));
    assert_eq!(probe_profile(Language::C, false), None);
}

#[test]
fn safe_cross_language_pairs_are_proved_equal() {
    let laws = laws();
    let contract = bound(1000);
    let pairs = [
        (fixture!("linear.go"), py(PY_LINEAR)),
        (fixture!("distance.ts"), py(PY_DISTANCE)),
        (fixture!("guard.rs"), py(PY_GUARD)),
        (fixture!("clamp.go"), py(PY_CLAMP)),
    ];
    for (foreign, python) in &pairs {
        let forward = check(foreign, python, &laws, &contract);
        let key = assert_equal(&forward);
        assert_equal(&check(python, foreign, &laws, &contract));
        // Polyglot default entry point runs on the embedded registry.
        let default = verify_polyglot_equivalence(
            (&foreign.module, 1, foreign.source),
            (&python.module, 1, python.source),
            &options(),
            &contract,
        );
        assert_eq!(default.cache_key(), Some(key.as_str()));
    }
    // Same engine, IEEE-754 parameters under an explicit integer contract.
    assert_equal(&check(
        &fixture!("selfeq.ts"),
        &fixture!("alwaystrue.ts"),
        &laws,
        &contract,
    ));
    // Bounded increments agree even between wrapping and exact integers.
    assert_equal(&check(
        &fixture!("increment.go"),
        &py(PY_INCREMENT),
        &laws,
        &contract,
    ));
    assert_equal(&check(
        &fixture!("increment.rs"),
        &fixture!("increment.go"),
        &laws,
        &contract,
    ));
    // Python pairs fall back to the same verifier when loop-v3 abstains.
    assert_equal(&check(
        &py("def f(a: int, b: int) -> int:\n    return a + b\n"),
        &py("def f(a: int, b: int) -> int:\n    return b + a\n"),
        &laws,
        &CrossLanguageOptions::default(),
    ));
}

#[test]
fn floor_division_traps_are_refuted_never_equal() {
    let laws = laws();
    for contract in [bound(1000), CrossLanguageOptions::default()] {
        let outcome = check(&fixture!("halve.go"), &py(PY_HALVE), &laws, &contract);
        let witness = assert_different(&outcome);
        let a = witness.inputs["p0"].as_i64().unwrap();
        assert!(a < 0 && a % 2 != 0, "{witness:?}");
        assert_eq!(witness.left.as_i64().unwrap(), a / 2, "Go truncates");
        assert_eq!(
            witness.right.as_i64().unwrap(),
            a.div_euclid(2),
            "Python floors"
        );
        assert_different(&check(&fixture!("rem.go"), &py(PY_REM), &laws, &contract));
    }
}

#[test]
fn integer_overflow_traps_are_refuted_never_equal() {
    let laws = laws();
    let open = CrossLanguageOptions::default();
    // Go wraps at int64::MAX, Python does not.
    let witness = assert_different(&check(
        &fixture!("increment.go"),
        &py(PY_INCREMENT),
        &laws,
        &open,
    ))
    .clone();
    assert_eq!(witness.inputs["p0"].as_i64(), Some(i64::MAX));
    // rust-debug panics where Go wraps.
    let panic = check(
        &fixture!("increment.rs"),
        &fixture!("increment.go"),
        &laws,
        &open,
    );
    assert_eq!(
        assert_different(&panic).left,
        serde_json::json!({"abrupt": "overflow"})
    );
    // rust-release wraps like Go: no divergence, but no exact proof either.
    let release = CrossLanguageOptions {
        rust_release: true,
        ..Default::default()
    };
    let wrapping = check(
        &fixture!("increment.rs"),
        &fixture!("increment.go"),
        &laws,
        &release,
    );
    assert!(
        matches!(wrapping, VerifyOutcome::Unknown { .. }),
        "{wrapping:?}"
    );
    // IEEE-754 numbers lose precision beyond 2^53.
    assert_different(&check(&fixture!("triple.ts"), &py(PY_TRIPLE), &laws, &open));
}

#[test]
fn string_null_nan_and_alias_traps_are_never_equal() {
    let laws = laws();
    for contract in [bound(1000), CrossLanguageOptions::default()] {
        for (a, b) in [
            (
                fixture!("length.go"),
                py("def f(s: str) -> int:\n    return len(s)\n"),
            ),
            (fixture!("length.ts"), fixture!("length.go")),
            (
                fixture!("isnull.ts"),
                py("def f(p) -> bool:\n    return p is None\n"),
            ),
            (
                fixture!("selfeq.go"),
                py("def f(x: float) -> bool:\n    return x == x\n"),
            ),
            (fixture!("selfeq.go"), fixture!("selfeq.ts")),
            (
                fixture!("alias.go"),
                py("def f(xs: list) -> int:\n    ys = xs\n    ys[0] = 7\n    return xs[0]\n"),
            ),
        ] {
            let outcome = check(&a, &b, &laws, &contract);
            assert!(
                matches!(outcome, VerifyOutcome::Unknown { .. }),
                "{outcome:?}"
            );
            assert_not_equal(&check(&b, &a, &laws, &contract));
        }
    }
    // Both sides IEEE-754 without an integer contract: NaN is in the domain.
    let nan = check(
        &fixture!("selfeq.ts"),
        &fixture!("alwaystrue.ts"),
        &laws,
        &CrossLanguageOptions::default(),
    );
    assert!(matches!(nan, VerifyOutcome::Unknown { .. }), "{nan:?}");
}

#[test]
fn empty_laws_disable_every_proof_path() {
    let empty = LawSet::empty();
    let contract = bound(1000);
    for (a, b) in [
        (fixture!("linear.go"), py(PY_LINEAR)),
        (fixture!("distance.ts"), py(PY_DISTANCE)),
        (fixture!("halve.go"), py(PY_HALVE)),
    ] {
        let outcome = check(&a, &b, &empty, &contract);
        assert!(
            matches!(outcome, VerifyOutcome::Unknown { .. }),
            "{outcome:?}"
        );
    }
    let python = verify_equivalence_with_laws(
        "def f(x: int) -> int:\n    return x + x\n",
        "def f(x: int) -> int:\n    return 2 * x\n",
        &[],
        &empty,
        &options(),
    );
    assert!(
        matches!(python, VerifyOutcome::Unknown { .. }),
        "{python:?}"
    );
    let sequence = verify_python(
        "def f(xs):\n    return [x + 1 for x in xs]\n",
        "def f(xs):\n    return list(map(lambda x: x + 1, xs))\n",
        &empty,
        &options(),
    );
    assert!(matches!(sequence, VerifyOutcome::Unknown { .. }));
}

#[test]
fn rejecting_one_cell_changes_the_digest_cache_keys_and_disables_that_law() {
    let laws = laws();
    let contract = bound(1000);
    let (go, python) = (fixture!("linear.go"), py(PY_LINEAR));
    let proved = assert_equal(&check(&go, &python, &laws, &contract));

    let bytes = reject_cell(VERDICTS, "cross/go-python/entiers/op/add");
    assert!(matches!(
        LawSet::load_verified(&bytes, laws.digest),
        Err(ProbeError::DigestMismatch)
    ));
    let rejected = LawSet::load_verified(&bytes, sha256(&bytes)).unwrap();
    assert_ne!(rejected.digest, laws.digest);
    assert_eq!(
        rejected.cells["cross/go-python/entiers/op/add"].verdict,
        LawVerdict::Rejected
    );
    match check(&go, &python, &rejected, &contract) {
        VerifyOutcome::Unknown { missing, .. } => {
            assert!(
                missing.iter().any(|m| m.contains("entiers/op/add")),
                "{missing:?}"
            );
        }
        other => panic!("rejected law still proved: {other:?}"),
    }
    // Other pairs that never add are unaffected, under a new cache key.
    let guard = (fixture!("guard.rs"), py(PY_GUARD));
    let before = assert_equal(&check(&guard.0, &guard.1, &laws, &contract));
    let after = assert_equal(&check(&guard.0, &guard.1, &rejected, &contract));
    assert_ne!(before, after);
    assert_ne!(proved, before);

    // The Python SMT path: keys bind the registry digest, rules their cells.
    let domain = parse_domain(&[]).unwrap();
    let key = |digest: &[u8; 32]| compute_cache_key_with_laws("l", "r", &domain, "p", "v", digest);
    assert_ne!(key(&laws.digest), key(&rejected.digest));
    assert_eq!(
        compute_cache_key("l", "r", &domain, "p", "v"),
        key(&laws.digest)
    );
    let (left, right) = (
        "def f(x: int) -> int:\n    return x + x\n",
        "def f(x: int) -> int:\n    return 2 * x\n",
    );
    let equal = verify_equivalence_with_laws(left, right, &[], &laws, &options());
    let unrelated = verify_equivalence_with_laws(left, right, &[], &rejected, &options());
    assert!(matches!(equal, VerifyOutcome::Equal { .. }), "{equal:?}");
    assert!(matches!(unrelated, VerifyOutcome::Equal { .. }));
    assert_ne!(equal.cache_key(), unrelated.cache_key());
    let mul = reject_cell(VERDICTS, "python/entiers/law/exact-mul");
    let no_mul = LawSet::load_verified(&mul, sha256(&mul)).unwrap();
    match verify_equivalence_with_laws(left, right, &[], &no_mul, &options()) {
        VerifyOutcome::Unknown { missing, .. } => {
            assert!(
                missing.iter().any(|m| m.contains("exact-mul")),
                "{missing:?}"
            );
        }
        other => panic!("rejected SMT law still proved: {other:?}"),
    }
}

#[test]
fn flipped_verdict_bytes_never_authenticate() {
    let laws = laws();
    assert_eq!(sha256(VERDICTS), laws.digest);
    for index in [0, VERDICTS.len() / 2, VERDICTS.len() - 1] {
        let mut tampered = VERDICTS.to_vec();
        tampered[index] ^= 1;
        assert!(matches!(
            LawSet::load_verified(&tampered, laws.digest),
            Err(ProbeError::DigestMismatch)
        ));
    }
    assert_eq!(embedded_laws(), &laws);
}

#[test]
fn non_python_input_never_reaches_the_python_translator() {
    let laws = laws();
    let ts = fixture!("distance.ts");
    let outcome = verify_source_equivalence_with_laws(
        (ts.source, Language::TypeScript),
        (PY_DISTANCE, Language::Python),
        &[],
        &laws,
        &options(),
    );
    assert!(
        matches!(outcome, VerifyOutcome::Unknown { .. }),
        "{outcome:?}"
    );
    let go = fixture!("linear.go");
    let function = &go.module.functions[1];
    let refused = verify_ir_equivalence(function, function, &laws, &options());
    assert!(
        matches!(refused, VerifyOutcome::Unknown { .. }),
        "{refused:?}"
    );
    // Python-annotated source is still accepted on the Python-only path.
    let python = verify_source_equivalence_with_laws(
        (
            "def f(x: int) -> int:\n    return x + x\n",
            Language::Python,
        ),
        (
            "def f(x: int) -> int:\n    return 2 * x\n",
            Language::Python,
        ),
        &[],
        &laws,
        &options(),
    );
    assert!(matches!(python, VerifyOutcome::Equal { .. }), "{python:?}");
}

#[test]
fn near_miss_pairs_are_refuted_with_replayed_witnesses() {
    let laws = laws();
    let contract = bound(1000);
    for (a, b) in [
        (
            fixture!("linear.go"),
            py("def f(a: int, b: int) -> int:\n    return a * 2 + b + 1\n"),
        ),
        (
            fixture!("distance.ts"),
            py("def f(a: int, b: int) -> int:\n    if a <= b:\n        return b - a\n    return b - a\n"),
        ),
        (
            fixture!("guard.rs"),
            py("def f(a: int, b: int) -> bool:\n    return not (a >= b) and b != 3\n"),
        ),
        (
            fixture!("clamp.go"),
            py("def f(x: int, flip: bool) -> int:\n    y = x * 3\n    if flip:\n        y = -y\n    return 99 if y > 100 else y\n"),
        ),
    ] {
        let outcome = check(&a, &b, &laws, &contract);
        let witness = assert_different(&outcome);
        assert_ne!(witness.left, witness.right, "{witness:?}");
        for value in witness.inputs.values() {
            if let Some(x) = value.as_i64() {
                assert!(x.abs() <= 1000, "witness outside the contract: {witness:?}");
            }
        }
    }
}

// ---------------------------------------------------------------------------
// V3-3 W3-Seq: bounded sequence loops and safe non-negative division.

fn seq(limit: u64, len: Option<u64>) -> CrossLanguageOptions {
    CrossLanguageOptions {
        input_bound: Some(limit),
        max_seq_len: len,
        ..Default::default()
    }
}

/// Both directions prove `Equal` under the same cache key on each side.
fn assert_equal_both(a: &Fx, b: &Fx, laws: &LawSet, contract: &CrossLanguageOptions) {
    assert_equal(&check(a, b, laws, contract));
    assert_equal(&check(b, a, laws, contract));
}

fn assert_never_equal(a: &Fx, b: &Fx, laws: &LawSet, contract: &CrossLanguageOptions) {
    assert_not_equal(&check(a, b, laws, contract));
    assert_not_equal(&check(b, a, laws, contract));
}

const PY_SUM: &str =
    "def f(xs: list[int]) -> int:\n    acc = 0\n    for x in xs:\n        acc += x * 2\n    return acc\n";
const PY_SUM_IDX: &str = "def f(xs: list[int]) -> int:\n    total = 0\n    for i in range(len(xs)):\n        total = total + xs[i] * 2\n    return total\n";
const PY_COUNT: &str =
    "def f(xs: list[int], k: int) -> int:\n    return len([x for x in xs if x > k])\n";
const PY_COUNT_LOOP: &str = "def f(xs: list[int], k: int) -> int:\n    n = 0\n    for x in xs:\n        if x > k:\n            n += 1\n    return n\n";
const PY_FILTER: &str = "def f(xs: list[int]) -> list[int]:\n    return [x for x in xs if x > 0]\n";
const PY_FILTER_LOOP: &str = "def f(xs: list[int]) -> list[int]:\n    out = []\n    for x in xs:\n        if not x > 0:\n            continue\n        out.append(x)\n    return out\n";
const PY_MAP: &str =
    "def f(xs: list[int]) -> list[int]:\n    return [abs(x) * 3 - 1 for x in xs]\n";
const PY_HALVES: &str =
    "def f(xs: list[int]) -> list[int]:\n    return [x // 2 for x in xs if x > 0]\n";
const PY_GUARD_HALF: &str =
    "def f(a: int) -> int:\n    if a < 0:\n        return 0\n    return a // 2\n";
const PY_GUARD_QUOT: &str = "def f(a: int, b: int) -> int:\n    if a < 0 or b <= 0:\n        return -1\n    return a // b\n";
const PY_QUOT: &str = "def f(a: int, b: int) -> int:\n    return a // b\n";
const PY_ABS_DIFF: &str = "def f(a: int, b: int) -> int:\n    return abs(a - b)\n";

#[test]
fn new_fixtures_are_real_frontend_output() {
    for fx in [
        fixture!("seq_sum.ts"),
        fixture!("seq_sum.go"),
        fixture!("seq_sum.rs"),
        fixture!("seq_filter.rs"),
        fixture!("seq_map.go"),
        fixture!("div_guard.ts"),
        fixture!("absdiff.rs"),
    ] {
        assert_eq!(
            fx.module.files[0].digest,
            blake3::hash(fx.source.as_bytes()).to_hex().as_str()
        );
    }
    assert_eq!(CrossLanguageOptions::default().max_seq_len, None);
    assert_eq!(CrossLanguageOptions::default().input_bound, None);
}

#[test]
fn fold_add_for_each_loops_are_equal_across_all_frontends() {
    let laws = laws();
    let contract = seq(1000, Some(16));
    let sides = [
        py(PY_SUM),
        fixture!("seq_sum.ts"),
        fixture!("seq_sum.go"),
        fixture!("seq_sum.rs"),
    ];
    for (i, a) in sides.iter().enumerate() {
        for b in &sides[i + 1..] {
            assert_equal_both(a, b, &laws, &contract);
        }
    }
}

#[test]
fn fold_add_indexed_loops_are_equal_to_for_each_loops() {
    let laws = laws();
    let contract = seq(1000, Some(16));
    for indexed in [
        py(PY_SUM_IDX),
        fixture!("seq_sum_idx.ts"),
        fixture!("seq_sum_idx.go"),
        fixture!("seq_sum_idx.rs"),
    ] {
        assert_equal_both(&indexed, &fixture!("seq_sum.go"), &laws, &contract);
    }
    assert_equal_both(&fixture!("seq_sum_idx.ts"), &py(PY_SUM), &laws, &contract);
}

#[test]
fn count_loops_are_equal_across_frontends() {
    let laws = laws();
    let contract = seq(1000, Some(16));
    let sides = [
        py(PY_COUNT),
        py(PY_COUNT_LOOP),
        fixture!("seq_count.ts"),
        fixture!("seq_count.go"),
        fixture!("seq_count.rs"),
    ];
    for foreign in &sides[2..] {
        assert_equal_both(&sides[0], foreign, &laws, &contract);
        assert_equal_both(&sides[1], foreign, &laws, &contract);
    }
    assert_equal_both(&sides[2], &sides[4], &laws, &contract);
}

#[test]
fn filter_loops_are_equal_even_without_a_length_bound() {
    let laws = laws();
    for contract in [seq(1000, Some(16)), seq(1000, None)] {
        let sides = [
            py(PY_FILTER),
            py(PY_FILTER_LOOP),
            fixture!("seq_filter.ts"),
            fixture!("seq_filter.go"),
            fixture!("seq_filter.rs"),
        ];
        for foreign in &sides[2..] {
            assert_equal_both(&sides[0], foreign, &laws, &contract);
            assert_equal_both(&sides[1], foreign, &laws, &contract);
        }
        assert_equal_both(&sides[3], &sides[4], &laws, &contract);
    }
}

#[test]
fn map_loops_with_abs_are_equal_across_frontends() {
    let laws = laws();
    let contract = seq(1000, Some(16));
    let sides = [
        py(PY_MAP),
        fixture!("seq_map.ts"),
        fixture!("seq_map.go"),
        fixture!("seq_map.rs"),
    ];
    for (i, a) in sides.iter().enumerate() {
        for b in &sides[i + 1..] {
            assert_equal_both(a, b, &laws, &contract);
        }
    }
}

#[test]
fn guarded_filter_with_floor_division_is_equal() {
    let laws = laws();
    let contract = seq(1000, Some(16));
    let sides = [
        py(PY_HALVES),
        fixture!("seq_halves.ts"),
        fixture!("seq_halves.go"),
    ];
    for (i, a) in sides.iter().enumerate() {
        for b in &sides[i + 1..] {
            assert_equal_both(a, b, &laws, &contract);
        }
    }
}

#[test]
fn non_negative_constant_division_is_equal_in_every_spelling() {
    let laws = laws();
    let contract = bound(1000);
    let sides = [
        py(PY_GUARD_HALF),
        fixture!("div_guard_half.ts"),
        fixture!("div_guard_trunc.ts"),
        fixture!("div_guard_or.ts"),
        fixture!("div_guard_half.go"),
        fixture!("div_guard_half.rs"),
    ];
    for (i, a) in sides.iter().enumerate() {
        for b in &sides[i + 1..] {
            assert_equal_both(a, b, &laws, &contract);
        }
    }
}

#[test]
fn non_negative_variable_division_is_equal_with_z3_and_never_refuted() {
    let laws = laws();
    let contract = bound(1000);
    let z3 = Options::default().with_timeout(Duration::from_secs(30));
    let sides = [
        py(PY_GUARD_QUOT),
        fixture!("div_guard.ts"),
        fixture!("div_guard.go"),
        fixture!("div_guard.rs"),
    ];
    for (i, a) in sides.iter().enumerate() {
        for b in &sides[i + 1..] {
            for (x, y) in [(a, b), (b, a)] {
                let outcome = verify_ir_equivalence_with_laws(
                    (&x.module, 1, x.source),
                    (&y.module, 1, y.source),
                    &laws,
                    &z3,
                    &contract,
                );
                if resolve_z3_binary().is_some() {
                    assert_equal(&outcome);
                } else {
                    // Without Z3 the linear core may still prove the pair
                    // (both sides reduce to the same guarded quotient once
                    // the `or` guard narrows `b >= 1`), but never refutes it.
                    assert!(
                        !matches!(outcome, VerifyOutcome::Different { .. }),
                        "{outcome:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn abs_diff_and_boolean_guards_are_equal() {
    let laws = laws();
    let contract = bound(1000);
    let abs = [
        py(PY_ABS_DIFF),
        fixture!("absdiff.ts"),
        fixture!("absdiff.rs"),
        fixture!("distance.ts"),
    ];
    for (i, a) in abs.iter().enumerate() {
        for b in &abs[i + 1..] {
            assert_equal_both(a, b, &laws, &contract);
        }
    }
    let python = py(
        "def f(a: int, b: int, flag: bool) -> bool:\n    if flag and a != b:\n        return True\n    return not (a < b or b == 3)\n",
    );
    // `! && || and or not`, `!==`, `===`: three-parameter boolean guards
    // exceed the linear fallback solver, so they are proved with Z3.
    let z3 = Options::default().with_timeout(Duration::from_secs(30));
    for (a, b) in [
        (&fixture!("bools.ts"), &fixture!("bools.go")),
        (&python, &fixture!("bools.go")),
        (&python, &fixture!("bools.ts")),
    ] {
        for (x, y) in [(a, b), (b, a)] {
            let outcome = verify_ir_equivalence_with_laws(
                (&x.module, 1, x.source),
                (&y.module, 1, y.source),
                &laws,
                &z3,
                &contract,
            );
            if resolve_z3_binary().is_some() {
                assert_equal(&outcome);
            } else {
                assert_not_equal(&outcome);
            }
        }
    }
    // Two-parameter guards stay within the fallback core.
    assert_equal_both(
        &fixture!("guard.rs"),
        &py("def f(a: int, b: int) -> bool:\n    return a <= b and not b == 3\n"),
        &laws,
        &contract,
    );
    // Dropping one disjunct is refuted.
    let near = py("def f(a: int, b: int, flag: bool) -> bool:\n    return not (a < b or b == 3)\n");
    assert_different(&check(&near, &fixture!("bools.ts"), &laws, &contract));
}

#[test]
fn negative_division_traps_are_refuted() {
    let laws = laws();
    let contract = bound(1000);
    // Math.floor floors, Rust `/` truncates.
    let floor = check(
        &fixture!("div_floor.ts"),
        &fixture!("div_half.rs"),
        &laws,
        &contract,
    );
    let witness = assert_different(&floor);
    assert!(witness.inputs["p0"].as_i64().unwrap() < 0, "{witness:?}");
    // Math.trunc and `| 0` truncate, Python `//` floors.
    for js in [fixture!("div_trunc.ts"), fixture!("div_or.ts")] {
        let witness = assert_different(&check(&js, &py(PY_HALVE), &laws, &contract)).clone();
        let a = witness.inputs["p0"].as_i64().unwrap();
        assert!(a < 0 && a % 2 != 0, "{witness:?}");
    }
    // Plain `/` is IEEE-754 division.
    assert_different(&check(
        &fixture!("div_slash.ts"),
        &py(PY_HALVE),
        &laws,
        &contract,
    ));
    // Unguarded floor division agrees with Python but is never proved:
    // the operands may be negative.
    let unguarded = check(&fixture!("div_floor.ts"), &py(PY_HALVE), &laws, &contract);
    assert!(
        matches!(unguarded, VerifyOutcome::Unknown { .. }),
        "{unguarded:?}"
    );
    // Go truncates where Python floors, on a negative variable dividend.
    assert_different(&check(
        &fixture!("div_var.go"),
        &py(PY_QUOT),
        &laws,
        &contract,
    ));
}

#[test]
fn division_by_zero_traps_are_refuted() {
    let laws = laws();
    let contract = bound(1000);
    // Python raises ZeroDivisionError; JavaScript yields ±Infinity or NaN.
    let outcome = check(&fixture!("div_var.ts"), &py(PY_QUOT), &laws, &contract);
    let witness = assert_different(&outcome);
    assert!(
        witness.inputs["p1"].as_i64() == Some(0) || witness.right.get("abrupt").is_none(),
        "{witness:?}"
    );
    // Go panics where Python floors: never equal.
    assert_never_equal(&fixture!("div_var.go"), &py(PY_QUOT), &laws, &contract);
    assert_never_equal(
        &fixture!("div_var.ts"),
        &fixture!("div_var.go"),
        &laws,
        &contract,
    );
}

#[test]
fn off_by_one_and_stride_traps_are_never_equal() {
    let laws = laws();
    let contract = seq(1000, Some(16));
    let reference = fixture!("seq_sum.go");
    // Skipping the first element is refuted on a singleton.
    let skip = check(
        &fixture!("seq_sum_skip_first.go"),
        &py(PY_SUM),
        &laws,
        &contract,
    );
    let witness = assert_different(&skip);
    assert!(witness.inputs["p0"].as_array().is_some(), "{witness:?}");
    // `0..len - 1` panics on the empty slice (usize underflow).
    let short = check(&fixture!("seq_sum_short.rs"), &reference, &laws, &contract);
    assert_different(&short);
    // Stride 2 and `<= length` are never proved.
    assert_different(&check(
        &fixture!("seq_sum_stride.go"),
        &reference,
        &laws,
        &contract,
    ));
    assert_never_equal(&fixture!("seq_sum_le.ts"), &reference, &laws, &contract);
}

#[test]
fn reversed_mutating_aliased_and_early_exit_loops_are_never_equal() {
    let laws = laws();
    let contract = seq(1000, Some(16));
    // Reversed traversal changes the order of a filter.
    assert_different(&check(
        &fixture!("seq_filter_reversed.go"),
        &py(PY_FILTER),
        &laws,
        &contract,
    ));
    // `ys := append(out, x)` never grows `out`.
    assert_different(&check(
        &fixture!("seq_filter_alias.go"),
        &fixture!("seq_filter.rs"),
        &laws,
        &contract,
    ));
    // Writing the input inside the loop and breaking early.
    assert_never_equal(
        &fixture!("seq_sum_mutate.go"),
        &py(PY_SUM),
        &laws,
        &contract,
    );
    assert_different(&check(
        &fixture!("seq_sum_break.ts"),
        &py(PY_SUM),
        &laws,
        &contract,
    ));
    // Wrong initial accumulator.
    let wrong = check(
        &fixture!("seq_sum_wrong_init.ts"),
        &py(PY_SUM),
        &laws,
        &contract,
    );
    let witness = assert_different(&wrong);
    assert_eq!(witness.inputs["p0"], serde_json::json!([]), "{witness:?}");
}

#[test]
fn unbounded_folds_are_never_proved_and_overflow_is_refuted() {
    let laws = laws();
    // No max_seq_len: a fold is never proved, even on agreeing samples.
    let unbounded = check(
        &fixture!("seq_sum.go"),
        &py(PY_SUM),
        &laws,
        &seq(1000, None),
    );
    match &unbounded {
        VerifyOutcome::Unknown { missing, .. } => {
            assert!(
                missing.iter().any(|m| m.contains("max_seq_len")),
                "{missing:?}"
            );
        }
        other => panic!("unbounded fold proved: {other:?}"),
    }
    // Default contract: int64 elements overflow in Go, not in Python.
    let open = CrossLanguageOptions {
        max_seq_len: Some(4),
        ..Default::default()
    };
    let witness =
        assert_different(&check(&fixture!("seq_sum.go"), &py(PY_SUM), &laws, &open)).clone();
    assert!(witness.inputs["p0"].as_array().is_some(), "{witness:?}");
    // rust-debug panics where Go wraps.
    let panic = check(
        &fixture!("seq_sum.rs"),
        &fixture!("seq_sum.go"),
        &laws,
        &open,
    );
    assert_eq!(
        assert_different(&panic).left,
        serde_json::json!({"abrupt": "overflow"})
    );
    // rust-release wraps like Go: never proved.
    let release = CrossLanguageOptions {
        rust_release: true,
        max_seq_len: Some(4),
        ..Default::default()
    };
    assert_not_equal(&check(
        &fixture!("seq_sum.rs"),
        &fixture!("seq_sum.go"),
        &laws,
        &release,
    ));
    // A bound too large for 2^53 over 16 elements: never proved for JS.
    let wide = seq(1 << 52, Some(16));
    assert_never_equal(&fixture!("seq_sum.ts"), &py(PY_SUM), &laws, &wide);
    let precise = check(&fixture!("seq_sum.ts"), &py(PY_SUM), &laws, &wide);
    assert_different(&precise);
}

#[test]
fn sequence_shape_mismatches_and_float_arrays_are_never_equal() {
    let laws = laws();
    let contract = seq(1000, Some(16));
    // Filter vs map, count vs sum, filter of a different predicate.
    assert_different(&check(
        &fixture!("seq_filter.ts"),
        &py(PY_MAP),
        &laws,
        &contract,
    ));
    assert_different(&check(
        &fixture!("seq_count.go"),
        &py("def f(xs: list[int], k: int) -> int:\n    return len([x for x in xs if x >= k])\n"),
        &laws,
        &contract,
    ));
    assert_never_equal(
        &fixture!("seq_sum.ts"),
        &fixture!("seq_filter.ts"),
        &laws,
        &contract,
    );
    // Two IEEE-754 arrays without an integer contract: NaN and 0.5 exist.
    let floats = CrossLanguageOptions {
        max_seq_len: Some(16),
        ..Default::default()
    };
    let outcome = check(
        &fixture!("seq_sum.ts"),
        &fixture!("seq_sum_idx.ts"),
        &laws,
        &floats,
    );
    assert!(
        matches!(outcome, VerifyOutcome::Unknown { .. }),
        "{outcome:?}"
    );
}

#[test]
fn shadowed_math_and_empty_laws_never_prove_sequences_or_division() {
    let laws = laws();
    let contract = seq(1000, Some(16));
    assert_never_equal(
        &fixture!("absdiff_shadow.ts"),
        &py(PY_ABS_DIFF),
        &laws,
        &contract,
    );
    let empty = LawSet::empty();
    for (a, b) in [
        (fixture!("seq_sum.ts"), py(PY_SUM)),
        (fixture!("seq_filter.go"), py(PY_FILTER)),
        (fixture!("seq_count.rs"), py(PY_COUNT)),
        (fixture!("seq_map.rs"), fixture!("seq_map.go")),
        (fixture!("div_guard_half.ts"), py(PY_GUARD_HALF)),
        (fixture!("absdiff.rs"), py(PY_ABS_DIFF)),
    ] {
        for outcome in [
            check(&a, &b, &empty, &contract),
            check(&b, &a, &empty, &contract),
        ] {
            assert!(
                matches!(outcome, VerifyOutcome::Unknown { .. }),
                "{outcome:?}"
            );
        }
    }
}

#[test]
fn rejecting_a_sequence_law_disables_only_that_proof() {
    let laws = laws();
    let contract = seq(1000, Some(16));
    let (go, python) = (fixture!("seq_filter.go"), py(PY_FILTER));
    assert_equal(&check(&go, &python, &laws, &contract));
    let bytes = reject_cell(VERDICTS, "python/loop-v3/seq/filter");
    let rejected = LawSet::load_verified(&bytes, sha256(&bytes)).unwrap();
    match check(&go, &python, &rejected, &contract) {
        VerifyOutcome::Unknown { missing, .. } => {
            assert!(
                missing.iter().any(|m| m.contains("loop-v3/seq/filter")),
                "{missing:?}"
            );
        }
        other => panic!("rejected law still proved: {other:?}"),
    }
    // A non-Python pair never needs the Python loop law.
    assert_equal(&check(
        &go,
        &fixture!("seq_filter.rs"),
        &rejected,
        &contract,
    ));
    let add = reject_cell(VERDICTS, "cross/go-rust-debug/entiers/op/add");
    let no_add = LawSet::load_verified(&add, sha256(&add)).unwrap();
    assert_not_equal(&check(
        &fixture!("seq_sum.go"),
        &fixture!("seq_sum.rs"),
        &no_add,
        &contract,
    ));
}

#[test]
fn short_circuit_none_and_exception_traps_in_loops() {
    let laws = laws();
    let contract = seq(1000, Some(16));
    // `x <= 0 || out.push(x)` pushes exactly the positives...
    assert_equal_both(
        &fixture!("seq_shortcircuit.ts"),
        &py(PY_FILTER),
        &laws,
        &contract,
    );
    // ...while `x > 0 || out.push(x)` pushes the others.
    assert_different(&check(
        &fixture!("seq_shortcircuit_wrong.ts"),
        &py(PY_FILTER),
        &laws,
        &contract,
    ));
    // `and` with a side effect on the right: appends only the positives.
    assert_equal_both(
        &py("def f(xs: list[int]) -> list[int]:\n    out = []\n    for x in xs:\n        x > 0 and out.append(x)\n    return out\n"),
        &fixture!("seq_filter.go"),
        &laws,
        &contract,
    );
    // Identity tests against None and returns from inside the loop.
    for python in [
        "def f(xs: list[int]) -> list[int]:\n    return [x for x in xs if x is not None]\n",
        "def f(xs: list[int]) -> int:\n    for x in xs:\n        return x * 2\n    return 0\n",
        "def f(xs: list[int]) -> int:\n    acc = 0\n    for x in xs:\n        acc += x * 2\n    return None\n",
    ] {
        assert_never_equal(&py(python), &fixture!("seq_sum.go"), &laws, &contract);
        assert_never_equal(&py(python), &fixture!("seq_filter.go"), &laws, &contract);
    }
    // IndexError on the last element versus a total Go loop.
    let lookahead = py(
        "def f(xs: list[int]) -> int:\n    acc = 0\n    for i in range(len(xs)):\n        acc += xs[i + 1] * 2\n    return acc\n",
    );
    let outcome = check(&lookahead, &fixture!("seq_sum.go"), &laws, &contract);
    let witness = assert_different(&outcome);
    assert_eq!(
        witness.left,
        serde_json::json!({"abrupt": "index out of range"})
    );
}
