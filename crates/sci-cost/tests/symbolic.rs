use sci_cost::*;
use std::collections::BTreeMap;

#[test]
fn symbolic_algebra_and_classes() {
    let n = SymbolicCost::variable("n");
    let m = SymbolicCost::variable("m");
    assert_eq!(
        SymbolicCost::add([SymbolicCost::constant(1), SymbolicCost::constant(2)]),
        SymbolicCost::constant(3)
    );
    assert_eq!(SymbolicCost::constant(0).class_label(), "O(1)");
    assert_eq!(SymbolicCost::log(n.clone()).class_label(), "O(log N)");
    assert_eq!(n.class_label(), "O(N)");
    assert_eq!(
        SymbolicCost::mul([n.clone(), SymbolicCost::log(n.clone())]).class_label(),
        "O(N log N)"
    );
    assert_eq!(
        SymbolicCost::mul([n.clone(), n.clone()]).class_label(),
        "O(N^2)"
    );
    assert_eq!(
        SymbolicCost::mul([n.clone(), m.clone()]).class_label(),
        "O(N*M)"
    );
    assert_eq!(
        SymbolicCost::mul([n.clone(), n.clone(), n.clone()]).class_label(),
        "O(N^3)"
    );
    assert_eq!(
        SymbolicCost::mul([n.clone(), m.clone(), m]).class_label(),
        "O(N^2*M)"
    );
    assert_eq!(
        SymbolicCost::add([SymbolicCost::variable("n"), SymbolicCost::variable("m")]).class_label(),
        "O(N + M)"
    );
    assert_eq!(
        SymbolicCost::unknown("opaque", Some("deadbeef".into())).class_label(),
        "UNKNOWN"
    );
}

#[test]
fn triangular_sum_is_quadratic_and_substitution_works() {
    let sum = SymbolicCost::sum_over(
        "i",
        &BoundExpr::Param("n".into()),
        SymbolicCost::Variable("i".into()),
    );
    assert_eq!(sum.class_label(), "O(N^2)");
    assert!(sum.contains_variable("i"));
    let substituted = sum.substitute(&BTreeMap::from([(
        "n".into(),
        SymbolicCost::Variable("items".into()),
    )]));
    assert!(substituted.variables().contains(&"items".into()));
    assert_eq!(substituted.class_label(), "O(N^2)");

    let rect = SymbolicCost::sum_over(
        "j",
        &BoundExpr::Param("m".into()),
        SymbolicCost::Constant(1),
    );
    let nested = SymbolicCost::sum_over("i", &BoundExpr::Param("n".into()), rect);
    assert_eq!(nested.class_label(), "O(N*M)");

    let unknown_bound =
        SymbolicCost::sum_over("i", &BoundExpr::unknown("while"), SymbolicCost::Constant(1));
    assert!(unknown_bound.is_unknown());
}

#[test]
fn bound_expr_and_cost_bound_shapes() {
    assert_eq!(BoundExpr::Constant(4).to_string(), "4");
    assert_eq!(BoundExpr::Param("n".into()).to_string(), "n");
    assert_eq!(BoundExpr::LenOf("items".into()).to_string(), "len(items)");
    assert_eq!(BoundExpr::Dependent("i".into()).to_string(), "i");
    assert!(BoundExpr::unknown("x").is_unknown());

    let bounded = CostBound::bounded(CostUnit::Operations, SymbolicCost::variable("n"));
    assert_eq!(bounded.status, CostStatus::Bounded);
    assert_eq!(bounded.variables, vec!["n".to_owned()]);
    assert_eq!(bounded.class_label(), "O(N)");
    assert_eq!(bounded.unit.as_str(), "operations");

    let unknown =
        CostBound::unknown_with_symbol(CostUnit::Bytes, "opaque call", Some("abc".into()));
    assert_eq!(unknown.status, CostStatus::Unknown);
    assert_eq!(unknown.opaque_symbols(), vec!["abc".to_owned()]);
    assert_eq!(unknown.unknown_reasons(), vec!["opaque call".to_owned()]);
}

#[test]
fn optimality_gap_variants() {
    let none = OptimalityGap::no_proven_gain("optimal");
    assert!(none.is_no_proven_gain());
    let gap = OptimalityGap::ProvenGain {
        before: CostBound::bounded(CostUnit::Operations, SymbolicCost::variable("n")),
        after: CostBound::bounded(CostUnit::Operations, SymbolicCost::constant(1)),
        cpu_ratio: Some("O(N) -> O(1)".into()),
        ram_ratio: None,
    };
    assert!(!gap.is_no_proven_gain());
    let unknown = OptimalityGap::Unknown {
        reason: "opaque".into(),
        symbol: Some("s".into()),
    };
    assert!(!unknown.is_no_proven_gain());
}

#[test]
fn canonical_magnitudes_separate_classes() {
    use sci_cost::{BoundExpr, SymbolicCost as C};
    let n = || C::Variable("n".into());
    let at = |cost: C| cost.magnitude_at(100.0, None).unwrap();
    assert_eq!(at(C::Constant(1)), 1.0);
    assert!((at(C::log(n())) - 100f64.ln()).abs() < 1e-9);
    assert_eq!(at(n()), 100.0);
    assert!((at(C::mul([n(), C::log(n())])) - 100.0 * 100f64.ln()).abs() < 1e-9);
    assert_eq!(at(C::mul([n(), n()])), 1e4);
    assert_eq!(at(C::mul([n(), n(), n()])), 1e6);
    // sum_{i < n} i is bounded by n * n.
    let triangle = C::sum_over("i", &BoundExpr::Param("n".into()), C::Variable("i".into()));
    assert_eq!(at(triangle), 1e4);
    let unknown = C::add([n(), C::unknown("opaque", None)]);
    assert_eq!(unknown.magnitude_at(100.0, None), None);
    assert_eq!(unknown.magnitude_at(100.0, Some(5.0)), Some(105.0));
    let huge = C::mul((0..400).map(|_| n()));
    assert_eq!(huge.magnitude_at(100.0, None), Some(f64::MAX));
}
