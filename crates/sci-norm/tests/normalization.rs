use sci_frontend_py::lower_python;
use sci_ir::*;
use sci_norm::*;

fn normalized(source: &str) -> (ModuleIr, NormalizedFunction) {
    let ir = lower_python("case.py", source);
    let normalized = normalize(&ir, 1, source).unwrap();
    (ir, normalized)
}

fn certificate(result: &NormalizedFunction, level: Level) -> &ProofCertificate {
    result
        .certificates
        .iter()
        .find(|certificate| certificate.signature.level == level)
        .unwrap_or_else(|| panic!("missing {level:?} certificate: {:?}", result.proof_blockers))
}

fn equivalent(left: &str, right: &str, level: Level) {
    let (a, a_norm) = normalized(left);
    let (b, b_norm) = normalized(right);
    let ca = certificate(&a_norm, level);
    let cb = certificate(&b_norm, level);
    assert_eq!(ca.signature, cb.signature);
    assert!(verify_equivalence((&a, 1, left, ca), (&b, 1, right, cb)).unwrap());
}

#[test]
fn lexical_trivia_and_alpha_binding_are_separate() {
    let old = "def f(port):\n    alpha = port\n    return alpha\n";
    let trivia = "def f (port):\n\talpha=port  # comment\n\treturn alpha\n";
    let rename = "def f(port):\n    beta = port\n    return beta\n";
    let (_, a) = normalized(old);
    let (_, b) = normalized(trivia);
    let (_, c) = normalized(rename);
    assert_eq!(
        a.fingerprints.lexical_pre_alpha,
        b.fingerprints.lexical_pre_alpha
    );
    assert_ne!(
        a.fingerprints.lexical_pre_alpha,
        c.fingerprints.lexical_pre_alpha
    );
    assert_eq!(a.fingerprints.alpha, c.fingerprints.alpha);
    for level in [Level::N1, Level::N2, Level::N3] {
        equivalent(old, rename, level);
    }
}

#[test]
fn names_in_interfaces_and_nonlocal_positions_are_preserved() {
    let cases = [
        ("def f(a):\n    return a\n", "def f(b):\n    return b\n"),
        ("def f():\n    return 1\n", "def g():\n    return 1\n"),
        (
            "def f():\n    return alpha\n",
            "def f():\n    return beta\n",
        ),
        (
            "def f(x):\n    return x.alpha\n",
            "def f(x):\n    return x.beta\n",
        ),
        (
            "def f():\n    import alpha\n",
            "def f():\n    import beta\n",
        ),
    ];
    for (a, b) in cases {
        assert_ne!(
            normalized(a).1.fingerprints.alpha,
            normalized(b).1.fingerprints.alpha,
            "{a} / {b}"
        );
    }
}

#[test]
fn docstrings_and_indentation_are_observable() {
    let (_, a) = normalized("def f():\n    'documentation'\n    1\n    return 5\n");
    let (_, b) = normalized("def f():\n    1\n    'documentation'\n    return 5\n");
    assert_ne!(a.fingerprints.normalized, b.fingerprints.normalized);
    let (_, a) = normalized("def f(x):\n    if x:\n        return 1\n    return 2\n");
    let (_, b) = normalized("def f(x):\n    if x:\n        return 1\n        return 2\n");
    assert_ne!(
        a.fingerprints.lexical_pre_alpha,
        b.fingerprints.lexical_pre_alpha
    );
}

#[test]
fn reflection_and_open_bindings_have_only_search_fingerprints() {
    for name in ["eval('x')", "locals()", "exec('x=2')", "unknown()"] {
        let source = format!("def f():\n    x = 1\n    return {name}\n");
        let (_, result) = normalized(&source);
        assert!(result.certificates.is_empty());
        assert_eq!(result.fingerprints.alpha.len(), 64);
        if name != "unknown()" {
            assert!(result.proof_blockers.contains(&ProofBlocker::Reflection));
        } else {
            assert!(result.proof_blockers.contains(&ProofBlocker::OpenBinding));
        }
    }
}

#[test]
fn partial_parse_has_only_search_fingerprints() {
    let (_, result) = normalized("def f():\n    return (3 + )\n");
    assert!(result.proof_blockers.contains(&ProofBlocker::PartialParse));
    assert!(result.certificates.is_empty());
}

const REORDERED: &str = "def f():\n    alpha = 2\n    beta = 1\n    return alpha\n";
const ORDERED: &str = "def f():\n    beta = 1\n    alpha = 2\n    return alpha\n";

#[test]
fn complete_pdg_canonicalizes_independent_operations() {
    let (_, a) = normalized(REORDERED);
    let (_, b) = normalized(ORDERED);
    assert_ne!(a.fingerprints.alpha, b.fingerprints.alpha);
    equivalent(REORDERED, ORDERED, Level::N2);
    assert!(certificate(&a, Level::N2)
        .witnesses
        .iter()
        .any(|witness| witness.rule_id == "n2.order-independent"));
}

#[test]
fn incomplete_pdg_and_may_alias_preserve_source_order() {
    let mut incomplete = lower_python("case.py", REORDERED);
    incomplete.functions[1].pdg.clear();
    let result = normalize(&incomplete, 1, REORDERED).unwrap();
    assert!(certificate(&result, Level::N2).witnesses.is_empty());

    let function = &mut incomplete.functions[1];
    let original = lower_python("case.py", REORDERED);
    function.pdg.clone_from(&original.functions[1].pdg);
    for alias in &mut function.aliases {
        alias.fact = Knowledge::Exact(AliasKind::May);
    }
    let result = normalize(&incomplete, 1, REORDERED).unwrap();
    assert!(certificate(&result, Level::N2).witnesses.is_empty());
}

const LITERALS: &str = "def f():\n    2\n    3\n    return 5\n";

/// A frontend with an exact primitive contract can lower the final definition
/// to an arithmetic node with a total dispatch and the two literal operands.
fn exact_binary(op: &str, source: &str) -> (ModuleIr, InstId) {
    let mut module = lower_python("case.py", source);
    let function = &mut module.functions[1];
    let literals: Vec<_> = function
        .blocks
        .iter()
        .flat_map(|block| &block.insts)
        .filter(|inst| inst.opcode == "py.literal")
        .map(|inst| (inst.id, inst.results[0]))
        .collect();
    let [(a_inst, a), (b_inst, b), (id, _)] = literals.as_slice() else {
        panic!("expected three literals")
    };
    let operation = function
        .blocks
        .iter_mut()
        .flat_map(|block| &mut block.insts)
        .find(|inst| inst.id == *id)
        .unwrap();
    operation.opcode = op.into();
    operation.args = vec![*a, *b];
    for (operand, (producer, value)) in [(a_inst, a), (b_inst, b)].into_iter().enumerate() {
        function.dfg.push(DfgEdge {
            value: *value,
            user: *id,
            operand: operand as u32,
            via: None,
        });
        function.pdg.push(PdgEdge {
            from: *producer,
            to: *id,
            kind: Dependence::Data,
        });
    }
    module.validate().unwrap();
    (module, *id)
}

#[test]
fn exact_integer_constant_folding_has_replayable_proof() {
    let (module, _) = exact_binary("py.operator.+", LITERALS);
    let result = normalize(&module, 1, LITERALS).unwrap();
    let right = "def f():\n    return 5\n";
    let (other, other_result) = normalized(right);
    let a = certificate(&result, Level::N3);
    let b = certificate(&other_result, Level::N3);
    assert!(a
        .witnesses
        .iter()
        .any(|witness| witness.rule_id == "n3.fold-primitive"));
    assert_eq!(a.signature, b.signature);
    assert!(verify_equivalence((&module, 1, LITERALS, a), (&other, 1, right, b)).unwrap());
}

#[test]
fn pure_infeasible_branch_normalizes_to_taken_path() {
    equivalent(
        "def f():\n    if False:\n        return 8\n    return 5\n",
        "def f():\n    return 5\n",
        Level::N3,
    );
}

#[test]
fn zero_multiplication_keeps_unknown_effectful_and_float_operands() {
    let zero = "def f(x):\n    return 0\n";
    for expression in ["0 * x", "0 * effect()", "0 * -0.0", "0 * float('nan')"] {
        let source = format!("def f(x):\n    return {expression}\n");
        let (_, result) = normalized(&source);
        assert_ne!(
            result.fingerprints.normalized,
            normalized(zero).1.fingerprints.normalized
        );
        assert!(result.certificates.is_empty());
    }
    let source = "def f():\n    0\n    3\n    return 0\n";
    let (mut module, operation) = exact_binary("py.operator.*", source);
    let function = &mut module.functions[1];
    let inst = function
        .blocks
        .iter()
        .flat_map(|block| &block.insts)
        .find(|inst| inst.id == operation)
        .unwrap();
    let arg = inst.args[1];
    function
        .values
        .iter_mut()
        .find(|value| value.id == arg)
        .unwrap()
        .types = Knowledge::Exact(TypeSet::closed(["builtins.float"]));
    let result = normalize(&module, 1, source).unwrap();
    assert!(certificate(&result, Level::N3)
        .witnesses
        .iter()
        .all(|witness| witness.rule_id != "n3.fold-primitive"));
}

#[test]
fn numeric_overflow_and_unknown_bool_dispatch_block_rules() {
    let source = "def f():\n    170141183460469231731687303715884105727\n    1\n    return 0\n";
    let (module, _) = exact_binary("py.operator.+", source);
    let result = normalize(&module, 1, source).unwrap();
    assert!(certificate(&result, Level::N3)
        .witnesses
        .iter()
        .all(|witness| witness.rule_id != "n3.fold-primitive"));
    let (_, left) = normalized("def f(p, q):\n    return not (p and q)\n");
    let (_, right) = normalized("def f(p, q):\n    return (not p) or (not q)\n");
    assert!(left.certificates.is_empty());
    assert_ne!(left.fingerprints.normalized, right.fingerprints.normalized);
}

#[test]
fn float_commutativity_and_distributivity_are_excluded() {
    for (a, b) in [
        ("1.0 + -0.0", "-0.0 + 1.0"),
        ("1.0*2.0+1.0*3.0", "1.0*(2.0+3.0)"),
    ] {
        let (_, a) = normalized(&format!("def f():\n    return {a}\n"));
        let (_, b) = normalized(&format!("def f():\n    return {b}\n"));
        assert_ne!(a.fingerprints.normalized, b.fingerprints.normalized);
        assert!(a.certificates.is_empty() && b.certificates.is_empty());
    }
}

#[test]
fn forged_collision_missing_fact_and_incomplete_witnesses_are_rejected() {
    let (module, _) = exact_binary("py.operator.+", LITERALS);
    let result = normalize(&module, 1, LITERALS).unwrap();
    let certificate = certificate(&result, Level::N3);
    for mode in 0..4 {
        let mut bad = certificate.clone();
        match mode {
            0 => {
                bad.signature.canonical = normalized("def f():\n    return 9\n").1.certificates[2]
                    .signature
                    .canonical
                    .clone()
            }
            1 => bad.witnesses.clear(),
            2 => bad.witnesses[0].substituted_facts.clear(),
            _ => bad.witnesses[0].version += 1,
        }
        assert!(verify_witnesses(&module, 1, LITERALS, &bad).is_err());
    }
}

#[test]
fn fingerprints_and_witnesses_are_byte_deterministic() {
    let (mut module, _) = exact_binary("py.operator.+", LITERALS);
    let original = normalize(&module, 1, LITERALS).unwrap();
    let function = &mut module.functions[1];
    function.values.reverse();
    function.expressions.reverse();
    function.pdg.reverse();
    function.dfg.reverse();
    function.unknowns.reverse();
    let repeated = normalize(&module, 1, LITERALS).unwrap();
    let bytes = serde_json::to_vec(&original).unwrap();
    assert_eq!(bytes, serde_json::to_vec(&repeated).unwrap());
    assert_eq!(
        original,
        serde_json::from_slice::<NormalizedFunction>(&bytes).unwrap()
    );
}

#[test]
fn branch_pruning_forwards_phi_on_the_reachable_edge() {
    equivalent(
        "def f():\n    if False:\n        value = 8\n    else:\n        value = 5\n    return value\n",
        "def f():\n    value = 5\n    return value\n",
        Level::N3,
    );
}

#[test]
fn canonical_phi_inputs_stay_bound_to_edges_when_ids_and_tables_change() {
    let source = "def f(p):\n    if p:\n        result = 5\n    else:\n        result = 8\n    return result\n";
    let (mut module, original) = normalized(source);
    let function = &mut module.functions[1];
    let remap = |id| 500 - id;
    for block in &mut function.blocks {
        block.id = remap(block.id);
        for inst in &mut block.insts {
            for input in &mut inst.phi_inputs {
                input.cfg_edge = remap(input.cfg_edge);
            }
            if inst.phi_inputs.len() == 2 {
                inst.phi_inputs.reverse();
                for edge in function.dfg.iter_mut().filter(|edge| edge.user == inst.id) {
                    edge.operand = 1 - edge.operand;
                }
            }
        }
    }
    function.blocks.reverse();
    function.entry = remap(function.entry);
    for edge in &mut function.cfg {
        edge.id = remap(edge.id);
        edge.from = remap(edge.from);
        edge.to = edge.to.map(remap);
    }
    function.cfg.reverse();
    for edge in &mut function.dfg {
        edge.via = edge.via.map(remap);
    }
    assert_eq!(
        normalize(&module, 1, source).unwrap().fingerprints,
        original.fingerprints
    );
}

#[test]
fn bounded_integer_interval_propagation_and_commutation_replay() {
    let source = "def f(x):\n    2\n    3\n    return 5\n";
    let (mut module, operation) = exact_binary("py.operator.+", source);
    let function = &mut module.functions[1];
    let x = function.params[0];
    let parameter = function
        .values
        .iter_mut()
        .find(|value| value.id == x)
        .unwrap();
    let unresolved = parameter.range.clone();
    parameter.types = Knowledge::Exact(TypeSet::closed(["builtins.int"]));
    parameter.range = Knowledge::Exact(ValueRange {
        repr: "bigint".into(),
        lower: Some("10".into()),
        upper: Some("20".into()),
        finite: true,
        may_nan: false,
        may_neg_inf: false,
        may_pos_inf: false,
        may_neg_zero: false,
    });
    let inst = function
        .blocks
        .iter_mut()
        .flat_map(|block| &mut block.insts)
        .find(|inst| inst.id == operation)
        .unwrap();
    let input = inst.args[1];
    inst.args = vec![input, x];
    let output = inst.results[0];
    function
        .values
        .iter_mut()
        .find(|value| value.id == output)
        .unwrap()
        .range = unresolved;
    function.dfg.retain(|edge| edge.user != operation);
    function.dfg.extend([
        DfgEdge {
            value: input,
            user: operation,
            operand: 0,
            via: None,
        },
        DfgEdge {
            value: x,
            user: operation,
            operand: 1,
            via: None,
        },
    ]);
    let producer = function
        .blocks
        .iter()
        .flat_map(|block| &block.insts)
        .find(|inst| inst.results.contains(&input))
        .unwrap()
        .id;
    function
        .pdg
        .retain(|edge| edge.to != operation || edge.from == producer);
    let original = normalize(&module, 1, source).unwrap();
    let cert = certificate(&original, Level::N3);
    for rule in [
        "n3.propagate-integer-interval",
        "n3.commute-integer-operands",
    ] {
        assert!(
            cert.witnesses.iter().any(|witness| witness.rule_id == rule),
            "{rule}"
        );
    }
    let mut reversed = module.clone();
    let function = &mut reversed.functions[1];
    function
        .blocks
        .iter_mut()
        .flat_map(|block| &mut block.insts)
        .find(|inst| inst.id == operation)
        .unwrap()
        .args
        .reverse();
    for edge in function
        .dfg
        .iter_mut()
        .filter(|edge| edge.user == operation)
    {
        edge.operand = 1 - edge.operand;
    }
    let normalized = normalize(&reversed, 1, source).unwrap();
    assert!(verify_equivalence(
        (&module, 1, source, cert),
        (&reversed, 1, source, certificate(&normalized, Level::N3))
    )
    .unwrap());
}

#[test]
fn ambient_defaults_annotations_and_decorators_block_callable_proofs() {
    for source in [
        "def f(x=ambient):\n    return x\n",
        "def f(x: Ambient):\n    return x\n",
        "@decorate\ndef f(x):\n    return x\n",
    ] {
        let (_, result) = normalized(source);
        assert!(
            result.proof_blockers.contains(&ProofBlocker::OpenBinding),
            "{source}"
        );
        assert!(result.certificates.is_empty());
    }
}
