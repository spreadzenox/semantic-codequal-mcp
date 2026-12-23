//! V3-3: every N3/N4 rewrite, e-graph rule and loop lift is gated by the
//! Docker-verified `sci-probes` registry, authenticated by its SHA-256 pin.

#[path = "egraph_ablation_support/mod.rs"]
mod egraph_support;
mod laws_support;

use laws_support::{reject_cell, sha256, VERDICTS};
use sci_frontend_py::lower_python;
use sci_ir::*;
use sci_norm::laws::{loop_v3, norm};
use sci_norm::*;
use sci_probes::ProbeError;
use std::collections::BTreeSet;

fn embedded() -> LawSet {
    LawSet::embedded().expect("pinned registry authenticates")
}

fn n3(result: &NormalizedFunction) -> &ProofCertificate {
    result
        .certificates
        .iter()
        .find(|certificate| certificate.signature.level == Level::N3)
        .expect("N3 certificate")
}

fn rules(certificate: &ProofCertificate) -> BTreeSet<String> {
    certificate
        .witnesses
        .iter()
        .map(|witness| witness.rule_id.clone())
        .collect()
}

const LITERALS: &str = "def f():\n    2\n    3\n    return 5\n";
const BRANCH: &str =
    "def f():\n    if False:\n        value = 8\n    else:\n        value = 5\n    return value\n";
const MAP_LOOP: &str =
    "def f(xs):\n    out = []\n    for x in xs:\n        out.append(x + 1)\n    return out\n";

/// The final literal becomes `a + b` over the two literal operands.
fn exact_binary(source: &str) -> (ModuleIr, InstId) {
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
    operation.opcode = "py.operator.+".into();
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

/// `literal + x` with `x` an exact int in [10, 20]: interval propagation and
/// commutation fire (see `normalization.rs`).
fn commute_module() -> (ModuleIr, &'static str) {
    let source = "def f(x):\n    2\n    3\n    return 5\n";
    let (mut module, operation) = exact_binary(source);
    let function = &mut module.functions[1];
    let x = function.params[0];
    let parameter = function.values.iter_mut().find(|v| v.id == x).unwrap();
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
        .find(|v| v.id == output)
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
    module.validate().unwrap();
    (module, source)
}

fn samples() -> Vec<(ModuleIr, String)> {
    let (folded, _) = exact_binary(LITERALS);
    let (commuted, source) = commute_module();
    vec![
        (folded, LITERALS.into()),
        (commuted, source.into()),
        (lower_python("case.py", BRANCH), BRANCH.into()),
        (
            lower_python("case.py", "def f():\n    0\n    3\n    return 0\n"),
            "def f():\n    0\n    3\n    return 0\n".into(),
        ),
    ]
}

#[test]
fn flipping_one_byte_fails_authentication() {
    let laws = embedded();
    assert_eq!(sha256(VERDICTS), laws.digest, "pin is SHA-256 of the bytes");
    assert_eq!(LawSet::load_verified(VERDICTS, laws.digest).unwrap(), laws);
    assert_eq!(laws.cells.len(), 1917);
    for index in [
        0,
        1,
        VERDICTS.len() / 3,
        VERDICTS.len() / 2,
        VERDICTS.len() - 1,
    ] {
        for bit in [0x01, 0x20] {
            let mut tampered = VERDICTS.to_vec();
            tampered[index] ^= bit;
            assert!(matches!(
                LawSet::load_verified(&tampered, laws.digest),
                Err(ProbeError::DigestMismatch)
            ));
        }
    }
    assert!(matches!(
        LawSet::load_verified(VERDICTS, [0; 32]),
        Err(ProbeError::DigestMismatch)
    ));
    // A re-pinned but non-canonical manifest is still refused.
    let mut spaced = VERDICTS.to_vec();
    spaced.push(b'\n');
    assert!(LawSet::load_verified(&spaced, sha256(&spaced)).is_err());
}

#[test]
fn every_norm_rule_maps_to_a_verified_conditional_cell() {
    let laws = embedded();
    let none = BTreeSet::new();
    for rule in [
        "n3.fold-primitive",
        "n3.propagate-integer-interval",
        "n3.commute-integer-operands",
        "n3.discard-dead-primitive",
        "n3.remove-infeasible-branch",
        "n3.forward-reachable-phi",
        "n3.bypass-empty-block",
        "n3.join-linear-block",
        "n3.egraph.fold-const",
        "n3.egraph.add-comm",
        "n3.egraph.demorgan-and",
        "n3.egraph.eq-comm",
        "n4.egraph.distributivity-right",
        "n4.egraph.sub-self",
    ] {
        let key = norm::law_key(rule).unwrap();
        let cell = &laws.cells[&key];
        assert!(
            matches!(cell.verdict, LawVerdict::Conditional(_)),
            "{rule}: {key}"
        );
        assert!(!laws.permits(&key, &none), "{key} needs its obligations");
        assert!(norm::permits_rule(&laws, rule), "{rule}");
        assert!(!norm::permits_rule(&LawSet::empty(), rule), "{rule}");
    }
    assert_eq!(norm::law_key("n2.order-independent"), None);
    assert!(!norm::permits_rule(&laws, "n3.unknown-rule"));
    assert!(!norm::permits_rule(&laws, "n2.order-independent"));
    // Every `python/norm/*` cell is reachable from some rule id.
    for key in laws.cells.keys().filter(|k| k.starts_with("python/norm/")) {
        let rule = key
            .strip_prefix("python/norm/")
            .unwrap()
            .replacen('/', ".", 1);
        assert_eq!(norm::law_key(&rule).as_deref(), Some(key.as_str()), "{key}");
    }
}

#[test]
fn empty_laws_disable_all_n3_n4_egraph_and_lift_rules() {
    let laws = embedded();
    let empty = LawSet::empty();
    let mut fired = BTreeSet::new();
    for (module, source) in samples() {
        let verified = normalize_with_laws(&module, 1, &source, ProfileConfig::default(), &laws)
            .expect("normalizes");
        assert_eq!(verified, normalize(&module, 1, &source).unwrap());
        fired.extend(rules(n3(&verified)));
        let closed =
            normalize_with_laws(&module, 1, &source, ProfileConfig::default(), &empty).unwrap();
        let certificate = n3(&closed);
        assert!(
            rules(certificate)
                .iter()
                .all(|rule| rule.starts_with("n2.")),
            "{source}: {:?}",
            rules(certificate)
        );
        let n2 = &closed.certificates[1];
        assert_eq!(n2.signature.level, Level::N2);
        assert_eq!(certificate.signature.canonical, n2.signature.canonical);
        assert!(verify_witnesses_with_laws(&module, 1, &source, certificate, &empty).is_ok());
        // An N3 certificate made under the verified laws never replays without them.
        if rules(n3(&verified)).iter().any(|r| r.starts_with("n3.")) {
            assert!(
                verify_witnesses_with_laws(&module, 1, &source, n3(&verified), &empty).is_err()
            );
        }
    }
    for rule in [
        "n3.fold-primitive",
        "n3.propagate-integer-interval",
        "n3.commute-integer-operands",
        "n3.remove-infeasible-branch",
        "n3.forward-reachable-phi",
        "n3.discard-dead-primitive",
    ] {
        assert!(fired.contains(rule), "{rule} not exercised: {fired:?}");
    }

    // E-graph and N4: nothing rewrites without verified laws.
    let n4 = ProfileConfig {
        use_egraph: true,
        enable_n4: true,
        budget: EGraphBudget::default(),
    };
    let mut proved_verified = 0;
    for fixture in egraph_support::load_fixtures() {
        if fixture.contract.is_none() {
            continue;
        }
        let left = (&fixture.module, fixture.left_id, fixture.source.as_str());
        let right = (&fixture.module, fixture.right_id, fixture.source.as_str());
        let verified = check_egraph_equivalence_with_laws(left, right, n4, &laws).unwrap();
        if verified.verdict == EGraphVerdict::Proved && !verified.witnesses.is_empty() {
            proved_verified += 1;
        }
        let closed = check_egraph_equivalence_with_laws(left, right, n4, &empty).unwrap();
        assert!(closed.witnesses.is_empty(), "{}", fixture.name);
        assert!(closed.assumptions.is_empty(), "{}", fixture.name);
        for id in [fixture.left_id, fixture.right_id] {
            let normalized =
                normalize_with_laws(&fixture.module, id, &fixture.source, n4, &empty).unwrap();
            for certificate in &normalized.certificates {
                assert!(
                    certificate
                        .witnesses
                        .iter()
                        .all(|w| !w.rule_id.starts_with("n3.") && !w.rule_id.starts_with("n4.")),
                    "{}",
                    fixture.name
                );
            }
        }
    }
    assert!(proved_verified >= 5, "{proved_verified}");

    // Loop lifts.
    let ir = lower_python("case.py", MAP_LOOP);
    assert_eq!(lift_module_function(&ir, 1, &laws).len(), 1);
    assert!(lift_module_function(&ir, 1, &empty).is_empty());
}

#[test]
fn rejecting_one_cell_changes_the_digest_and_disables_exactly_that_rule() {
    let laws = embedded();
    let mutated_bytes = reject_cell(VERDICTS, norm::COMMUTE);
    // The old pin no longer authenticates the edited registry.
    assert!(matches!(
        LawSet::load_verified(&mutated_bytes, laws.digest),
        Err(ProbeError::DigestMismatch)
    ));
    let mutated = LawSet::load_verified(&mutated_bytes, sha256(&mutated_bytes)).unwrap();
    assert_ne!(mutated.digest, laws.digest);
    assert_eq!(mutated.cells[norm::COMMUTE].verdict, LawVerdict::Rejected);
    let changed: Vec<_> = laws
        .cells
        .iter()
        .filter(|(key, cell)| mutated.cells[*key] != **cell)
        .map(|(key, _)| key.clone())
        .collect();
    assert_eq!(changed, vec![norm::COMMUTE.to_owned()]);

    let (module, source) = commute_module();
    let before = normalize_with_laws(&module, 1, source, ProfileConfig::default(), &laws).unwrap();
    let after =
        normalize_with_laws(&module, 1, source, ProfileConfig::default(), &mutated).unwrap();
    assert!(rules(n3(&before)).contains("n3.commute-integer-operands"));
    assert!(!rules(n3(&after)).contains("n3.commute-integer-operands"));
    assert!(rules(n3(&after)).contains("n3.propagate-integer-interval"));
    // Certificates are bound to the law digest that produced them.
    assert_ne!(n3(&before).source_ir_digest, n3(&after).source_ir_digest);
    assert!(verify_witnesses_with_laws(&module, 1, source, n3(&before), &laws).is_ok());
    assert!(verify_witnesses_with_laws(&module, 1, source, n3(&after), &mutated).is_ok());
    assert!(verify_witnesses_with_laws(&module, 1, source, n3(&before), &mutated).is_err());
    assert!(verify_witnesses_with_laws(&module, 1, source, n3(&after), &laws).is_err());
    // Same digest, rule disabled in memory: the forged witness still fails.
    let mut forged = n3(&before).clone();
    forged.source_ir_digest = n3(&after).source_ir_digest.clone();
    assert!(verify_witnesses_with_laws(&module, 1, source, &forged, &mutated).is_err());

    // An e-graph cell: the rejected rule never appears in a proof.
    let key = "python/norm/n3/egraph.add-comm";
    let egraph_bytes = reject_cell(VERDICTS, key);
    let egraph_laws = LawSet::load_verified(&egraph_bytes, sha256(&egraph_bytes)).unwrap();
    assert_ne!(egraph_laws.digest, laws.digest);
    let comm = egraph_support::load_fixtures()
        .into_iter()
        .find(|fixture| fixture.name == "01_comm_add")
        .expect("comm fixture");
    let left = (&comm.module, comm.left_id, comm.source.as_str());
    let right = (&comm.module, comm.right_id, comm.source.as_str());
    let n3_only = ProfileConfig {
        use_egraph: true,
        enable_n4: false,
        budget: EGraphBudget::default(),
    };
    let proved = check_egraph_equivalence_with_laws(left, right, n3_only, &laws).unwrap();
    assert_eq!(proved.verdict, EGraphVerdict::Proved);
    assert!(proved
        .witnesses
        .iter()
        .any(|w| w.rule_id == "n3.egraph.add-comm"));
    let refused = check_egraph_equivalence_with_laws(left, right, n3_only, &egraph_laws).unwrap();
    assert!(refused
        .witnesses
        .iter()
        .all(|w| w.rule_id != "n3.egraph.add-comm"));
    assert_ne!(refused.verdict, EGraphVerdict::Proved);
}

#[test]
fn loop_v3_core_runs_on_the_docker_verified_registry() {
    let laws = embedded();
    let core = LawSet::python_loop_v3_core();
    assert_eq!(core, laws);
    let rows: Vec<_> = loop_v3::core_requirements()
        .into_iter()
        .chain(loop_v3::COMPARISONS.map(|op| (loop_v3::op(op), vec![])))
        .collect();
    assert_eq!(rows.len(), 41);
    let none = BTreeSet::new();
    let all: BTreeSet<String> = rows
        .iter()
        .flat_map(|(_, obligations)| obligations.iter().map(|o| (*o).to_owned()))
        .collect();
    for (key, obligations) in &rows {
        let cell = &core.cells[key];
        let expected = if obligations.is_empty() {
            LawVerdict::Accepted
        } else {
            LawVerdict::Conditional(obligations.iter().map(|o| (*o).to_owned()).collect())
        };
        assert_eq!(cell.verdict, expected, "{key}");
        assert!(cell.runtime.starts_with("cpython-3.13"), "{key}");
        assert!(core.permits(key, &all), "{key}");
        assert_eq!(core.permits(key, &none), obligations.is_empty(), "{key}");
    }
}

#[test]
fn pair_authorization_requires_both_profiles_and_the_cross_cell() {
    let laws = embedded();
    let none = BTreeSet::new();
    let bounded: BTreeSet<String> = ["abs-le-2^53".to_owned(), "no-overflow".to_owned()].into();
    let add = "entiers/op/add";
    assert!(!laws.permits_pair("python", "go", add, &none));
    assert!(laws.permits_pair("python", "go", add, &bounded));
    assert!(laws.permits_pair("go", "python", add, &bounded));
    assert!(laws.permits_pair("typescript", "javascript", add, &none));
    assert!(laws.permits_pair("python", "python", add, &none));
    for family in ["division", "chaines", "nul_et_indefini", "entiers"] {
        assert!(!laws.permits_pair("python", "javascript", family, &bounded));
    }
    assert!(!LawSet::empty().permits_pair("go", "go", add, &bounded));
    let probes = sci_probes::load_embedded().unwrap();
    for (a, b) in [("go", "python"), ("javascript", "rust-debug"), ("go", "go")] {
        for family in [add, "division/op/quot", "egalite/op/big_eq", "tri"] {
            for proved in [&none, &bounded] {
                assert_eq!(
                    laws.permits_pair(a, b, family, proved),
                    sci_probes::permits_pair(&probes, a, b, family, proved),
                    "{a} {b} {family}"
                );
            }
        }
    }
}
