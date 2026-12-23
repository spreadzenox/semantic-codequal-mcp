use sci_verify::expr::{Expr, Type, Val};
use sci_verify::reduce::{reduce_witness, ReduceContext};
use sci_verify::smt::Param;
use sci_verify::{
    compute_cache_key, normalized_ir_digest, parse_domain, verify_equivalence,
    verify_equivalence_with_options, FallbackSolver, Options, RefinementBackend, SatResult,
    VerifyOutcome, Z3Backend, BACKEND_FALLBACK, BACKEND_Z3, SOLVER_PROFILE,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/g4")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path:?}: {error}"))
}

fn domains(entries: &[&str]) -> Vec<String> {
    entries.iter().map(|entry| entry.to_string()).collect()
}

fn expect_equal(outcome: VerifyOutcome) -> (bool, Vec<String>, String) {
    match outcome {
        VerifyOutcome::Equal {
            conditional,
            assumptions,
            backend,
            cache_key,
        } => {
            assert_eq!(cache_key.len(), 64);
            (conditional, assumptions, backend)
        }
        other => panic!("expected Equal, got {other:?}"),
    }
}

fn expect_unknown(outcome: VerifyOutcome) -> (Vec<String>, bool) {
    match outcome {
        VerifyOutcome::Unknown { missing, timed_out } => (missing, timed_out),
        other => panic!("expected Unknown, got {other:?}"),
    }
}

#[test]
fn fixtures_are_present() {
    for name in [
        "bound_diff.py",
        "algebra.py",
        "demorgan.py",
        "off_by_one.py",
        "conditional.py",
        "divmod.py",
        "annotated.py",
        "opaque_call.py",
        "dynamic_call.py",
        "loop.py",
        "floats.py",
        "effect.py",
    ] {
        let text = fixture(name);
        assert!(text.contains("def "), "{name} should define a function");
    }
}

#[test]
fn difference_of_bound_reduces_to_x_equals_three() {
    let outcome = verify_equivalence(
        "def less(x):\n    return x < 3\n",
        "def leq(x):\n    return x <= 3\n",
        &[],
    );
    match outcome {
        VerifyOutcome::Different {
            counterexample,
            backend,
            conditional,
            assumptions,
            cache_key,
        } => {
            assert_eq!(backend, BACKEND_Z3);
            assert!(conditional);
            assert!(assumptions.contains(&"param x: int".to_string()));
            assert_eq!(cache_key.len(), 64);
            assert_eq!(counterexample.inputs["x"], serde_json::json!(3));
            assert_eq!(counterexample.left, serde_json::json!(false));
            assert_eq!(counterexample.right, serde_json::json!(true));
            assert!(counterexample.reduced);
            assert!(counterexample.minimal_proved);
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn algebraic_identity_is_conditional_under_integer_domain() {
    let outcome = verify_equivalence(
        "def left(a, b):\n    return (a + b) * 2\n",
        "def right(a, b):\n    return 2 * a + 2 * b\n",
        &[],
    );
    let (conditional, assumptions, backend) = expect_equal(outcome);
    assert!(conditional);
    assert_eq!(backend, BACKEND_Z3);
    assert_eq!(assumptions, vec!["param a: int", "param b: int"]);
}

#[test]
fn demorgan_law_is_boolean_equivalence() {
    let outcome = verify_equivalence(
        "def left(a, b):\n    return not (a and b)\n",
        "def right(a, b):\n    return (not a) or (not b)\n",
        &[],
    );
    let (conditional, assumptions, _) = expect_equal(outcome);
    assert!(conditional);
    assert_eq!(assumptions, vec!["param a: bool", "param b: bool"]);
}

#[test]
fn off_by_one_produces_a_reduced_valid_witness() {
    let left = "def sum_to(n):\n    total = n * (n + 1) // 2\n    return total\n";
    let right = "def sum_to_off(n):\n    total = (n + 1) * (n + 2) // 2\n    return total\n";
    let outcome = verify_equivalence(left, right, &domains(&["n: int"]));
    match outcome {
        VerifyOutcome::Different {
            counterexample,
            backend,
            ..
        } => {
            assert_eq!(backend, BACKEND_Z3);
            assert!(counterexample.reduced);
            assert_ne!(counterexample.left, counterexample.right);
            let n = counterexample.inputs["n"].as_i64().unwrap();
            let expected_left = n * (n + 1) / 2;
            let expected_right = (n + 1) * (n + 2) / 2;
            assert_ne!(expected_left, expected_right);
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn opaque_call_is_unknown_never_equal() {
    let fixture_text = fixture("opaque_call.py");
    assert!(fixture_text.contains("helper(x)"));
    let (missing, timed_out) = expect_unknown(verify_equivalence(
        "def f(x):\n    return helper(x)\n",
        "def g(x):\n    return x\n",
        &[],
    ));
    assert!(!timed_out);
    assert!(missing.iter().any(|reason| reason.contains("call")));
}

#[test]
fn dynamic_getattr_and_eval_are_unknown() {
    for source in [
        "def f(x):\n    return getattr(x, 'real')\n",
        "def f(x):\n    return eval('x')\n",
        "def f(x):\n    return len(x)\n",
    ] {
        let (missing, timed_out) =
            expect_unknown(verify_equivalence(source, "def g(x):\n    return x\n", &[]));
        assert!(!timed_out);
        assert!(!missing.is_empty());
    }
}

#[test]
fn side_effects_and_aliasing_are_unknown() {
    let (missing, _) = expect_unknown(verify_equivalence(
        "def f(x):\n    xs = [x]\n    xs.append(1)\n    return xs[0]\n",
        "def g(x):\n    return x\n",
        &[],
    ));
    assert!(!missing.is_empty());
    let (missing, _) = expect_unknown(verify_equivalence(
        "def f(x):\n    a = x\n    a[0] = 2\n    return a\n",
        "def g(x):\n    return x\n",
        &[],
    ));
    assert!(!missing.is_empty());
}

#[test]
fn unbounded_loop_and_try_except_are_unknown() {
    for source in [
        "def f(x):\n    while x > 0:\n        x = x - 1\n    return x\n",
        "def f(x):\n    for i in range(3):\n        x = x + i\n    return x\n",
        "def f(x):\n    try:\n        return x + 1\n    except Exception:\n        return 0\n",
    ] {
        let (missing, timed_out) =
            expect_unknown(verify_equivalence(source, "def g(x):\n    return x\n", &[]));
        assert!(!timed_out);
        assert!(!missing.is_empty());
    }
    assert!(fixture("loop.py").contains("while"));
}

#[test]
fn float_operations_are_rejected() {
    for source in [
        "def f(x):\n    return x + 1.0\n",
        "def f(x):\n    return x / 2\n",
        "def f(x):\n    return x ** 2\n",
    ] {
        let (missing, _) =
            expect_unknown(verify_equivalence(source, "def g(x):\n    return x\n", &[]));
        assert!(!missing.is_empty());
    }
    assert!(fixture("floats.py").contains("1.0"));
}

#[test]
fn external_domain_predicate_is_unknown() {
    let (missing, timed_out) = expect_unknown(verify_equivalence(
        "def f(x):\n    return x + 1\n",
        "def g(x):\n    return x + 1\n",
        &domains(&["external(x)"]),
    ));
    assert!(!timed_out);
    assert!(missing.iter().any(|reason| reason.contains("external(x)")));
}

#[test]
fn unknown_or_malformed_domain_predicates_are_never_ignored() {
    for entry in ["x in {1, 2}", "foo(x)", "x: float", "x // 2 == 0"] {
        let (missing, _) = expect_unknown(verify_equivalence(
            "def f(x):\n    return x\n",
            "def g(x):\n    return x\n",
            &domains(&[entry]),
        ));
        assert!(!missing.is_empty(), "entry {entry}");
    }
}

#[test]
fn unsatisfiable_domain_is_unknown() {
    let (missing, timed_out) = expect_unknown(verify_equivalence(
        "def f(x):\n    return x < 3\n",
        "def g(x):\n    return x <= 3\n",
        &domains(&["x > 0", "x < 0"]),
    ));
    assert!(!timed_out);
    assert!(missing
        .iter()
        .any(|reason| reason.contains("unsatisfiable")));
}

#[test]
fn annotated_functions_give_p4_without_assumptions() {
    let outcome = verify_equivalence(
        "def left(x: int) -> int:\n    return x * 2\n",
        "def right(x: int) -> int:\n    return x + x\n",
        &[],
    );
    let (conditional, assumptions, backend) = expect_equal(outcome);
    assert!(!conditional);
    assert!(assumptions.is_empty());
    assert_eq!(backend, BACKEND_Z3);
    assert!(fixture("annotated.py").contains("x: int"));
}

#[test]
fn domain_predicates_populate_assumptions() {
    let outcome = verify_equivalence(
        "def f(x):\n    return x > 5\n",
        "def g(x):\n    return x >= 6\n",
        &domains(&["x >= 0"]),
    );
    let (conditional, assumptions, _) = expect_equal(outcome);
    assert!(conditional);
    assert!(assumptions.contains(&"param x: int".to_string()));
    assert!(assumptions.contains(&"x >= 0".to_string()));
}

#[test]
fn boolean_domain_and_bool_equal_false() {
    let outcome = verify_equivalence(
        "def f(b):\n    return not b\n",
        "def g(b):\n    return b == False\n",
        &domains(&["b: bool"]),
    );
    let (conditional, assumptions, _) = expect_equal(outcome);
    assert!(conditional);
    assert!(assumptions.contains(&"param b: bool".to_string()));
}

#[test]
fn early_return_elif_and_ternary_branches_match() {
    let left = "def early(x):\n    if x < 0:\n        return -x\n    return x\n";
    let right = "def ternary(x):\n    return -x if x < 0 else x\n";
    let (conditional, _, _) = expect_equal(verify_equivalence(left, right, &[]));
    assert!(conditional);
    let left = "def classify(x):\n    if x < 0:\n        return -1\n    elif x == 0:\n        return 0\n    else:\n        return 1\n";
    let right = "def classify2(x):\n    y = 0\n    if x < 0:\n        y = -1\n    elif x > 0:\n        y = 1\n    return y\n";
    let (_, _, _) = expect_equal(verify_equivalence(left, right, &[]));
    assert!(fixture("conditional.py").contains("ternary"));
}

#[test]
fn python_floor_division_and_modulo_match_smt_semantics() {
    for (left, right) in [
        (
            "def f(x):\n    return x // -2\n",
            "def g(x):\n    return -((x + 1) // 2)\n",
        ),
        (
            "def f(x):\n    return x % -2\n",
            "def g(x):\n    return -(x % 2)\n",
        ),
        (
            "def f(x):\n    return (x // 7) * 7 + x % 7\n",
            "def g(x):\n    return x\n",
        ),
    ] {
        let (conditional, _, _) =
            expect_equal(verify_equivalence(left, right, &domains(&["x: int"])));
        assert!(conditional);
    }
}

#[test]
fn division_by_zero_definedness_is_compared() {
    let outcome = verify_equivalence(
        "def f(x, y):\n    return x // y\n",
        "def g(x, y):\n    return x\n",
        &domains(&["x: int", "y: int", "y != 0"]),
    );
    match outcome {
        VerifyOutcome::Different { counterexample, .. } => {
            assert!(counterexample.inputs["y"].as_i64().is_some_and(|y| y != 0));
            let x = counterexample.inputs["x"].as_i64().unwrap();
            let y = counterexample.inputs["y"].as_i64().unwrap();
            assert_ne!(x.div_euclid(y), x);
        }
        other => panic!("unexpected {other:?}"),
    }
    let outcome = verify_equivalence(
        "def f(x, y):\n    return x // y if y != 0 else 0\n",
        "def g(x, y):\n    return x // y\n",
        &[],
    );
    match outcome {
        VerifyOutcome::Different { counterexample, .. } => {
            assert_eq!(counterexample.inputs["y"], serde_json::json!(0));
            assert_eq!(counterexample.left, serde_json::json!(0));
            assert_eq!(counterexample.right, serde_json::Value::Null);
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn z3_and_fallback_agree_on_linear_and_boolean_core() {
    let cases = [
        (
            "def f(x):\n    return x < 3\n",
            "def g(x):\n    return x <= 3\n",
            Vec::new(),
        ),
        (
            "def f(a, b):\n    return (a + b) * 2\n",
            "def g(a, b):\n    return 2 * a + 2 * b\n",
            Vec::new(),
        ),
        (
            "def f(a, b):\n    return not (a and b)\n",
            "def g(a, b):\n    return (not a) or (not b)\n",
            Vec::new(),
        ),
        (
            "def f(x):\n    if x < 0:\n        return -x\n    return x\n",
            "def g(x):\n    return -x if x < 0 else x\n",
            Vec::new(),
        ),
    ];
    for (left, right, domain) in cases {
        let real = verify_equivalence_with_options(
            left,
            right,
            &domain,
            &Options::default().with_timeout(Duration::from_secs(5)),
        );
        let fallback = verify_equivalence_with_options(
            left,
            right,
            &domain,
            &Options::default()
                .with_timeout(Duration::from_secs(5))
                .force_fallback(true),
        );
        assert_eq!(real.backend(), Some(BACKEND_Z3), "{real:?}");
        assert_eq!(fallback.backend(), Some(BACKEND_FALLBACK), "{fallback:?}");
        assert_eq!(real.relation_name(), fallback.relation_name());
        if let (
            VerifyOutcome::Different {
                counterexample: a, ..
            },
            VerifyOutcome::Different {
                counterexample: b, ..
            },
        ) = (&real, &fallback)
        {
            assert_eq!(a.inputs, b.inputs);
            assert_eq!(a.left, b.left);
            assert_eq!(a.right, b.right);
        }
    }
}

trait RelationName {
    fn relation_name(&self) -> &'static str;
}
impl RelationName for VerifyOutcome {
    fn relation_name(&self) -> &'static str {
        match self {
            VerifyOutcome::Equal { .. } => "equal",
            VerifyOutcome::Different { .. } => "different",
            VerifyOutcome::Unknown { .. } => "unknown",
        }
    }
}

#[test]
fn pure_rust_fallback_solver_handles_closed_and_linear_cases() {
    let solver = FallbackSolver::new();
    let hard = Expr::Bool(false);
    let params = vec![Param {
        name: "x".into(),
        ty: Type::Int,
    }];
    assert_eq!(
        solver.check_sat(&hard, &params, Instant::now() + Duration::from_secs(1)),
        SatResult::Unsat
    );
    let x = Expr::var("x", Type::Int);
    let formula = Expr::and(vec![
        Expr::cmp(sci_verify::CmpOp::Ge, x.clone(), Expr::Int(0)),
        Expr::cmp(sci_verify::CmpOp::Le, x.clone(), Expr::Int(2)),
        Expr::cmp(sci_verify::CmpOp::Eq, x.clone(), Expr::Int(2)),
    ]);
    match solver.check_sat(&formula, &params, Instant::now() + Duration::from_secs(1)) {
        SatResult::Sat(model) => assert_eq!(model.get("x"), Some(&Val::Int(2))),
        other => panic!("expected sat, got {other:?}"),
    }
    let outcome = verify_equivalence_with_options(
        "def f(x):\n    return x < 3\n",
        "def g(x):\n    return x <= 3\n",
        &[],
        &Options::default()
            .with_timeout(Duration::from_secs(5))
            .force_fallback(true),
    );
    match outcome {
        VerifyOutcome::Different {
            counterexample,
            backend,
            ..
        } => {
            assert_eq!(backend, BACKEND_FALLBACK);
            assert_eq!(counterexample.inputs["x"], serde_json::json!(3));
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn cache_key_is_stable_blake3_and_domain_sensitive() {
    let left = "def f(x):\n    return x + 1\n";
    let right = "def g(x):\n    return 1 + x\n";
    let left_digest = normalized_ir_digest(left);
    let right_digest = normalized_ir_digest(right);
    assert_eq!(left_digest.len(), 64);
    assert_eq!(left_digest, normalized_ir_digest(left));
    assert_ne!(
        left_digest,
        normalized_ir_digest("def f(x):\n    return x + 2\n")
    );
    let empty = parse_domain(&[]).unwrap();
    let restricted = parse_domain(&domains(&["x >= 0"])).unwrap();
    let base = compute_cache_key(
        &left_digest,
        &right_digest,
        &empty,
        SOLVER_PROFILE,
        "z3 5.5.0",
    );
    let same = compute_cache_key(
        &left_digest,
        &right_digest,
        &empty,
        SOLVER_PROFILE,
        "z3 5.5.0",
    );
    assert_eq!(base, same);
    assert_eq!(base.len(), 64);
    assert!(base.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let other_domain = compute_cache_key(
        &left_digest,
        &right_digest,
        &restricted,
        SOLVER_PROFILE,
        "z3 5.5.0",
    );
    let other_version = compute_cache_key(
        &left_digest,
        &right_digest,
        &empty,
        SOLVER_PROFILE,
        "z3 4.0.0",
    );
    let other_profile = compute_cache_key(
        &left_digest,
        &right_digest,
        &empty,
        "other-profile",
        "z3 5.5.0",
    );
    assert_ne!(base, other_domain);
    assert_ne!(base, other_version);
    assert_ne!(base, other_profile);
}

#[test]
fn real_z3_runner_reports_version_and_runs_script() {
    let backend = Z3Backend::detect(256).expect("z3 binary is expected in this environment");
    assert!(backend.version().to_lowercase().contains("z3"));
    let script =
        "(set-logic ALL)\n(declare-const x Int)\n(assert (= x 7))\n(check-sat)\n(get-value (x))\n";
    match backend.check_smt(
        script,
        &[Param {
            name: "x".into(),
            ty: Type::Int,
        }],
        Instant::now() + Duration::from_secs(2),
    ) {
        SatResult::Sat(model) => assert_eq!(model.get("x"), Some(&Val::Int(7))),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn hard_timeout_kills_child_and_never_returns_equal_or_different() {
    let dir = tempfile_dir();
    let script_path = dir.join("fake-z3");
    let pid_path = dir.join("pid");
    let body = format!(
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'fake z3 1.0'; exit 0; fi\necho $$ > '{}'\nexec sleep 30\n",
        pid_path.display()
    );
    std::fs::write(&script_path, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(&script_path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&script_path, permissions).unwrap();
    }
    let backend = Z3Backend::new(script_path, 64);
    let started = Instant::now();
    let result = backend.check_sat(
        &Expr::Bool(true),
        &[],
        Instant::now() + Duration::from_millis(80),
    );
    assert!(started.elapsed() < Duration::from_secs(2));
    match result {
        SatResult::Unknown { timed_out, .. } => assert!(timed_out),
        other => panic!("timeout must return Unknown, got {other:?}"),
    }
    let pid_text = std::fs::read_to_string(&pid_path).unwrap();
    let pid = pid_text.trim();
    assert!(!pid.is_empty());
    std::thread::sleep(Duration::from_millis(20));
    assert!(
        !std::path::Path::new(&format!("/proc/{pid}")).exists(),
        "timed-out child process {pid} must be killed and reaped"
    );
    let _ = std::fs::remove_dir_all(&dir);
    let outcome = verify_equivalence_with_options(
        "def f(x):\n    return x + 1\n",
        "def g(x):\n    return x + 2\n",
        &[],
        &Options::default().with_timeout(Duration::from_millis(1)),
    );
    let (_, timed_out) = expect_unknown(outcome);
    assert!(timed_out);
}

fn tempfile_dir() -> PathBuf {
    let base = std::env::temp_dir().join(format!(
        "sci-verify-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&base).unwrap();
    base
}

#[test]
fn incomplete_and_multi_function_boundaries_are_unknown() {
    for source in [
        "def f(x):\n    return x\n\ndef g(y):\n    return y\n",
        "def f(x):\n    return x\nprint(f(1))\n",
    ] {
        let (missing, _) =
            expect_unknown(verify_equivalence(source, "def g(x):\n    return x\n", &[]));
        assert!(!missing.is_empty());
    }
    let (missing, _) = expect_unknown(verify_equivalence(
        "def f(x):\n    return x\n",
        "return x\n",
        &[],
    ));
    assert!(!missing.is_empty());
}

#[test]
fn missing_identifiers_and_conflicting_types_are_unknown() {
    for source in [
        "def f(x):\n    return y\n",
        "def f(x):\n    return (x + 1) and True\n",
        "def f(x):\n    y = not x\n    return x + 1\n",
        "def f(x):\n    if x:\n        return x + 1\n    return 0\n",
    ] {
        let (missing, _) =
            expect_unknown(verify_equivalence(source, "def g(x):\n    return x\n", &[]));
        assert!(!missing.is_empty(), "source: {source}");
    }
}

#[test]
fn reducer_respects_candidate_order_and_minimality() {
    let params = vec![Param {
        name: "x".into(),
        ty: Type::Int,
    }];
    let x = Expr::var("x", Type::Int);
    let left = Expr::cmp(sci_verify::CmpOp::Lt, x.clone(), Expr::Int(3));
    let right = Expr::cmp(sci_verify::CmpOp::Le, x.clone(), Expr::Int(3));
    let domain = Expr::Bool(true);
    let left_defined = Expr::Bool(true);
    let right_defined = Expr::Bool(true);
    let constants = [3i128];
    let ctx = ReduceContext {
        params: &params,
        domain: &domain,
        left: &left,
        right: &right,
        left_defined: &left_defined,
        right_defined: &right_defined,
        guard_constants: &constants,
    };
    let mut initial = BTreeMap::new();
    initial.insert("x".to_string(), Val::Int(3));
    let reduced = reduce_witness(&initial, &ctx, Instant::now() + Duration::from_secs(1));
    assert_eq!(reduced.inputs["x"], serde_json::json!(3));
    assert_eq!(reduced.left, serde_json::json!(false));
    assert_eq!(reduced.right, serde_json::json!(true));
    assert!(reduced.reduced);
    assert!(reduced.minimal_proved);

    let left2 = Expr::cmp(sci_verify::CmpOp::Lt, x.clone(), Expr::Int(50));
    let right2 = Expr::cmp(sci_verify::CmpOp::Lt, x.clone(), Expr::Int(0));
    let domain2 = Expr::cmp(sci_verify::CmpOp::Ge, x.clone(), Expr::Int(10));
    let constants2 = [50i128, 0];
    let ctx2 = ReduceContext {
        params: &params,
        domain: &domain2,
        left: &left2,
        right: &right2,
        left_defined: &left_defined,
        right_defined: &right_defined,
        guard_constants: &constants2,
    };
    let mut initial2 = BTreeMap::new();
    initial2.insert("x".to_string(), Val::Int(40));
    let reduced2 = reduce_witness(&initial2, &ctx2, Instant::now() + Duration::from_secs(1));
    let value = reduced2.inputs["x"].as_i64().unwrap();
    assert!(
        (10..20).contains(&value),
        "expected magnitude reduction, got {value}"
    );
    assert!(reduced2.reduced);
}

#[test]
fn comparison_chain_and_bool_equality_are_translated() {
    let outcome = verify_equivalence(
        "def f(x, y, z):\n    return x < y < z\n",
        "def g(x, y, z):\n    return (x < y) and (y < z)\n",
        &[],
    );
    let (conditional, _, _) = expect_equal(outcome);
    assert!(conditional);
    let outcome = verify_equivalence(
        "def f(x):\n    return x < 3\n",
        "def g(x):\n    return x < 3\n",
        &domains(&["x: int"]),
    );
    let (_, assumptions, _) = expect_equal(outcome);
    assert_eq!(assumptions, vec!["param x: int"]);
}
