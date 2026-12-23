//! Canonical expressions, asymptotic shapes, six-unit comparison and combinators.
use sci_cost::v3::expr::{
    self, ceil_div_upper, div_monomial, eval_exact, eval_upper, log2, log2_upper_bound, mul,
    n_log2_n, normalize, pow, relax_upper, subst,
};
use sci_cost::v3::{
    aggravations, compare_bounds, dominates, shapes_of_expr, Atom, Bound, Cause, Cost6,
    CostComparison6, Domain, Expr, Mono, Rat, Shape, Unit6, UnitComparison, Verdict6,
};
use std::collections::BTreeMap;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

const VARS: [&str; 3] = ["a", "b", "c"];

/// Random raw (non-canonical) expression over sizes, max and integer constants.
fn random_expr(rng: &mut Rng, depth: u32) -> Expr {
    let mut terms = BTreeMap::new();
    for _ in 0..1 + rng.below(3) {
        let mut mono = BTreeMap::new();
        for _ in 0..rng.below(3) {
            let atom = if depth > 0 && rng.below(4) == 0 {
                Atom::Max(
                    (0..1 + rng.below(3))
                        .map(|_| random_expr(rng, depth - 1))
                        .collect(),
                )
            } else {
                Atom::Size(VARS[rng.below(3) as usize].to_string())
            };
            *mono.entry(atom).or_insert(0) += rng.below(3) as i32;
        }
        let coeff = Rat::new(rng.below(7) as i128 - 2, 1 + rng.below(3) as i128).unwrap();
        terms.insert(Mono(mono), coeff);
    }
    Expr(terms)
}

#[test]
fn normalization_is_idempotent_and_value_preserving() {
    let mut rng = Rng(7);
    let dom = Domain::with_positive(["a"]);
    let mut normalized = 0;
    for _ in 0..1500 {
        let e = random_expr(&mut rng, 2);
        let Ok(n) = normalize(e.clone(), &dom) else {
            continue;
        };
        normalized += 1;
        assert_eq!(normalize(n.clone(), &dom).unwrap(), n, "idempotent: {e:?}");
        for _ in 0..3 {
            let env: BTreeMap<String, Rat> = VARS
                .iter()
                .map(|v| {
                    (
                        v.to_string(),
                        Rat::from_int(rng.below(6) as i128 + (*v == "a") as i128),
                    )
                })
                .collect();
            assert_eq!(
                eval_exact(&n, &env),
                eval_exact(&e, &env),
                "value: {e:?} -> {n}"
            );
        }
        // Canonical form: no zero coefficient, no zero exponent, no singleton/empty max.
        for (mono, c) in &n.0 {
            assert!(!c.is_zero());
            for (atom, k) in &mono.0 {
                assert_ne!(*k, 0);
                if let Atom::Max(args) = atom {
                    assert!(args.len() >= 2);
                    assert!(args.windows(2).all(|w| w[0] < w[1]));
                }
            }
        }
    }
    assert!(
        normalized > 1000,
        "property must not be vacuous: {normalized}"
    );
}

#[test]
fn product_of_sums_and_substitution() {
    let dom = Domain::with_positive(["c"]);
    let r = Expr::size("r");
    let c = Expr::size("c");
    let sum = expr::add(&r, &c, &dom).unwrap();
    let sq = pow(&sum, 2, &dom).unwrap();
    assert_eq!(sq.to_string(), "2*c*r + c^2 + r^2");
    assert_eq!(pow(&sum, -1, &dom), Err(Cause::Domain));
    let q = div_monomial(&sq, &c, &dom).unwrap();
    assert_eq!(q.to_string(), "c^-1*r^2 + c + 2*r");
    let map = BTreeMap::from([
        ("r".to_string(), Expr::int(3)),
        ("c".to_string(), Expr::int(2)),
    ]);
    assert_eq!(
        subst(&q, &map, &dom).unwrap(),
        Expr::constant(Rat::new(25, 2).unwrap())
    );
    // Substituting zero for a divisor is a domain error, not a silent value.
    let zero = BTreeMap::from([("c".to_string(), Expr::zero())]);
    assert_eq!(subst(&q, &zero, &dom), Err(Cause::Domain));
    // Empty size stays zero.
    let e = mul(&r, &Expr::size("n"), &dom).unwrap();
    assert!(
        subst(&e, &BTreeMap::from([("n".to_string(), Expr::zero())]), &dom)
            .unwrap()
            .is_zero()
    );
}

#[test]
fn logarithm_bounds_are_monotone_only() {
    let dom = Domain::with_positive(["n"]);
    let n = Expr::size("n");
    let five_n = expr::scale(&n, Rat::from_int(5), &dom).unwrap();
    let exact = log2(&five_n, &dom).unwrap();
    let up = log2_upper_bound(&five_n, &dom).unwrap();
    assert_eq!(up.to_string(), "3 + log2(n)");
    // Upper bound dominates the exact log at every sampled point.
    for v in 1..200 {
        let env = BTreeMap::from([("n".to_string(), Rat::from_int(v))]);
        let lhs = eval_upper(&exact, &env).unwrap();
        let rhs = eval_upper(&up, &env).unwrap();
        assert!(lhs.checked_cmp(rhs).unwrap().is_le(), "{v}");
    }
    let mixed = expr::sub(&Expr::size("m"), &exact, &dom).unwrap();
    assert_eq!(relax_upper(&mixed, &dom).unwrap(), mixed);
    // n log n for sorting and the batch ceiling.
    let s = n_log2_n(&n, &dom).unwrap();
    let env = BTreeMap::from([("n".to_string(), Rat::from_int(1))]);
    assert_eq!(eval_upper(&s, &env), Ok(Rat::one()));
    let c = Expr::size("c");
    let posc = Domain::with_positive(["c"]);
    let b = ceil_div_upper(&Expr::size("r"), &c, &posc).unwrap();
    for (r, cv) in [(0, 3), (1, 3), (3, 3), (10, 3), (7, 1)] {
        let env = BTreeMap::from([
            ("r".to_string(), Rat::from_int(r)),
            ("c".to_string(), Rat::from_int(cv)),
        ]);
        let bound = eval_exact(&b, &env).unwrap();
        let exact = Rat::from_int((r + cv - 1) / cv);
        assert!(exact.checked_cmp(bound).unwrap().is_le());
    }
    assert_eq!(
        ceil_div_upper(&Expr::size("r"), &c, &Domain::default()),
        Err(Cause::Domain)
    );
}

fn shape(pairs: &[(&str, (i32, i32))]) -> Shape {
    Shape(pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect())
}

#[test]
fn asymptotic_shapes() {
    let dom = Domain::default();
    let n = Expr::size("n");
    let r = Expr::size("r");
    let c = Expr::size("c");
    let maxrc = expr::max(vec![r.clone(), c.clone()], &dom).unwrap();
    let s = shapes_of_expr(&mul(&maxrc, &n, &dom).unwrap(), &dom).unwrap();
    assert_eq!(
        s,
        vec![
            shape(&[("c", (1, 0)), ("n", (1, 0))]),
            shape(&[("n", (1, 0)), ("r", (1, 0))])
        ]
    );
    let n2_minus_n = expr::sub(&mul(&n, &n, &dom).unwrap(), &n, &dom).unwrap();
    assert_eq!(
        shapes_of_expr(&n2_minus_n, &dom).unwrap(),
        vec![shape(&[("n", (2, 0))])]
    );
    // Unresolved cancellation and non-separable forms are refused.
    let cancel = expr::sub(&n, &mul(&n, &Expr::int(2), &dom).unwrap(), &dom).unwrap();
    assert_eq!(shapes_of_expr(&cancel, &dom), Err(Cause::Unsupported));
    let posdom = Domain::with_positive(["r", "c"]);
    let inv_max = pow(
        &expr::max(vec![r.clone(), c.clone()], &posdom).unwrap(),
        -1,
        &posdom,
    )
    .unwrap();
    assert_eq!(shapes_of_expr(&inv_max, &posdom), Err(Cause::Unsupported));
    let rc = div_monomial(&r, &c, &posdom).unwrap();
    assert_eq!(
        shapes_of_expr(&rc, &posdom).unwrap(),
        vec![shape(&[("c", (-1, 0)), ("r", (1, 0))])]
    );
    assert_eq!(shapes_of_expr(&Expr::zero(), &dom).unwrap(), vec![]);
    assert_eq!(
        shapes_of_expr(&Expr::int(5), &dom).unwrap(),
        vec![Shape::default()]
    );
    // log of a product splits by size.
    let lg = log2(
        &expr::max(vec![Expr::int(2), mul(&r, &c, &dom).unwrap()], &dom).unwrap(),
        &dom,
    )
    .unwrap();
    assert_eq!(
        shapes_of_expr(&lg, &dom).unwrap(),
        vec![shape(&[("c", (0, 1))]), shape(&[("r", (0, 1))])]
    );
    // Dominance and aggravations.
    assert!(dominates(
        &shape(&[("n", (2, 0))]),
        &shape(&[("n", (1, 5))])
    ));
    assert!(!dominates(
        &shape(&[("r", (1, 0))]),
        &shape(&[("c", (1, 0))])
    ));
    assert!(aggravations(&[shape(&[("n", (1, 0))])], &[Shape::default()]).is_empty());
    assert_eq!(
        aggravations(&[shape(&[("r", (1, 0))])], &[shape(&[("c", (1, 0))])]),
        vec![shape(&[("c", (1, 0))])]
    );
}

fn cost(cpu: Expr, ram: Expr) -> Cost6 {
    Cost6 {
        cpu_ops: Bound::Upper(cpu),
        peak_ram_bytes: Bound::Upper(ram),
        ..Cost6::zero()
    }
}

#[test]
fn six_unit_comparison() {
    let dom = Domain::default();
    let n = Expr::size("n");
    let n2 = mul(&n, &n, &dom).unwrap();
    let nlogn = n_log2_n(&n, &dom).unwrap();
    // Faster but hungrier: published as a tradeoff, still blocking on RAM.
    let cmp = CostComparison6::compare(
        &cost(n2.clone(), n.clone()),
        &cost(nlogn.clone(), n2.clone()),
        &dom,
    );
    assert_eq!(cmp.cpu_ops, UnitComparison::Improved);
    assert!(matches!(cmp.peak_ram_bytes, UnitComparison::Aggravated(_)));
    assert!(cmp.has_tradeoff());
    assert!(cmp.blocks());
    assert_eq!(cmp.verdict(), Verdict6::Tradeoff);
    // Constant factors alone never regress.
    let three_n2 = expr::scale(&n2, Rat::from_int(3), &dom).unwrap();
    let cmp = CostComparison6::compare(
        &cost(n2.clone(), n.clone()),
        &cost(three_n2, n.clone()),
        &dom,
    );
    assert_eq!(cmp.verdict(), Verdict6::Unchanged);
    assert!(!cmp.blocks());
    // Incomparable sizes are a candidate, never a proof.
    let cmp = CostComparison6::compare(
        &cost(Expr::size("r"), Expr::zero()),
        &cost(Expr::size("c"), Expr::zero()),
        &dom,
    );
    assert!(matches!(
        cmp.cpu_ops,
        UnitComparison::Unknown(Cause::Unsupported)
    ));
    assert_eq!(cmp.candidates["cpu_ops"], vec![shape(&[("c", (1, 0))])]);
    assert!(!cmp.blocks());
    assert_eq!(cmp.verdict(), Verdict6::Unknown);
    // Different assumption sets are not a common domain.
    assert_eq!(
        compare_bounds(
            &Bound::Upper(n.clone()),
            &Bound::Conditional(n.clone(), vec!["x".into()]),
            &dom
        ),
        UnitComparison::Unknown(Cause::Domain)
    );
    // Strict increase from a constant.
    assert_eq!(
        compare_bounds(&Bound::int(1), &Bound::Upper(n.clone()), &dom),
        UnitComparison::Aggravated(vec![shape(&[("n", (1, 0))])])
    );
    let cmp = CostComparison6::compare(&cost(n2.clone(), n.clone()), &cost(nlogn, n), &dom);
    assert_eq!(cmp.verdict(), Verdict6::Improved);
}

#[test]
fn combinators_preserve_partial_units() {
    let dom = Domain::with_positive(["n"]);
    let body = Cost6 {
        cpu_ops: Bound::int(2),
        db_roundtrips: Bound::int(1),
        alloc_volume_bytes: Bound::Unknown(Cause::Unsupported),
        peak_ram_bytes: Bound::int(8),
        ..Cost6::zero()
    };
    let l = Cost6::loop_bound_in(&Bound::Upper(Expr::size("n")), &body, None, &dom);
    assert_eq!(l.db_roundtrips.expr().unwrap().to_string(), "n");
    assert!(
        l.peak_ram_bytes.is_unknown(),
        "unknown retention and volume"
    );
    let l = Cost6::loop_bound_in(
        &Bound::Upper(Expr::size("n")),
        &body,
        Some(&Bound::zero()),
        &dom,
    );
    assert_eq!(l.peak_ram_bytes, Bound::int(8));
    let cond = Cost6::seq(&body, &body.with_condition("warm_pool"), &Bound::int(8));
    assert_eq!(
        cond.db_roundtrips,
        Bound::Conditional(Expr::int(2), vec!["warm_pool".into()])
    );
    let unk = Cost6::zero().unknown_unit(Unit6::HttpRoundtrips, Cause::Budget);
    assert_eq!(unk.known_units().len(), 5);
    assert_eq!(Unit6::ALL.map(Unit6::name)[4], "http_roundtrips");
    let b = Cost6::branch_max(&body, &Cost6::zero());
    assert_eq!(b.cpu_ops, Bound::int(2));
    assert!(b.alloc_volume_bytes.is_unknown());
}
