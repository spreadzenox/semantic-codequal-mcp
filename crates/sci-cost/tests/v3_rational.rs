//! Exact `Rat` arithmetic cross-checked against arbitrary-precision `BigRational`.
use num_rational::BigRational;
use sci_cost::v3::{Cause, Rat};
use std::cmp::Ordering;

/// Deterministic splitmix64 stream.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn i128(&mut self) -> i128 {
        let raw = ((self.next() as u128) << 64 | self.next() as u128) as i128;
        match self.next() % 8 {
            0 => i128::MIN + (self.next() % 4) as i128,
            1 => i128::MAX - (self.next() % 4) as i128,
            2 => (self.next() % 17) as i128 - 8,
            3 => 1i128 << (self.next() % 127),
            4 => -(1i128 << (self.next() % 127)),
            5 => raw >> (self.next() % 127),
            6 => (self.next() as i64) as i128,
            _ => raw,
        }
    }
    fn rat(&mut self) -> Rat {
        loop {
            let (n, d) = (self.i128(), self.i128());
            if let Ok(r) = Rat::new(n, d) {
                return r;
            }
        }
    }
}

fn big(r: Rat) -> BigRational {
    BigRational::new(r.num().into(), r.den().into())
}

/// The exact value as a `Rat`, or `None` when it does not fit.
fn fit(b: &BigRational) -> Option<Rat> {
    let n = i128::try_from(b.numer()).ok()?;
    let d = i128::try_from(b.denom()).ok()?;
    Some(Rat::new(n, d).expect("BigRational is reduced"))
}

fn check(op: &str, a: Rat, b: Rat, ours: Result<Rat, Cause>, exact: Option<BigRational>) {
    match exact {
        None => assert_eq!(ours, Err(Cause::Domain), "{op} {a} {b}"),
        Some(exact) => match fit(&exact) {
            Some(expected) => assert_eq!(ours, Ok(expected), "{op} {a} {b}"),
            None => assert_eq!(ours, Err(Cause::Overflow), "{op} {a} {b} = {exact}"),
        },
    }
}

#[test]
fn arithmetic_matches_big_rational() {
    let mut rng = Rng(0x5eed);
    for _ in 0..6_000 {
        let (a, b) = (rng.rat(), rng.rat());
        let (ba, bb) = (big(a), big(b));
        check("+", a, b, a.checked_add(b), Some(&ba + &bb));
        check("-", a, b, a.checked_sub(b), Some(&ba - &bb));
        check("*", a, b, a.checked_mul(b), Some(&ba * &bb));
        let quotient = (b.num() != 0).then(|| &ba / &bb);
        check("/", a, b, a.checked_div(b), quotient);
        check("neg", a, a, a.checked_neg(), Some(-ba.clone()));
        let abs = if ba < BigRational::from_integer(0.into()) {
            -ba.clone()
        } else {
            ba.clone()
        };
        check("abs", a, a, a.checked_abs(), Some(abs));
        assert_eq!(a.checked_cmp(b), Ok(ba.cmp(&bb)), "cmp {a} {b}");
        assert_eq!(
            a.floor_int().ok(),
            i128::try_from(&ba.floor().to_integer()).ok(),
            "floor {a}"
        );
        assert_eq!(
            a.ceil_int().ok(),
            i128::try_from(&ba.ceil().to_integer()).ok(),
            "ceil {a}"
        );
    }
}

#[test]
fn extreme_values() {
    let min = Rat::new(i128::MIN, 1).unwrap();
    let max = Rat::new(i128::MAX, 1).unwrap();
    let tiny = Rat::new(1, i128::MAX).unwrap();
    assert_eq!(min.checked_neg(), Err(Cause::Overflow));
    assert_eq!(min.checked_abs(), Err(Cause::Overflow));
    assert_eq!(max.checked_neg().unwrap().checked_sub(Rat::one()), Ok(min));
    assert_eq!(max.checked_add(Rat::one()), Err(Cause::Overflow));
    assert_eq!(min.checked_cmp(max), Ok(Ordering::Less));
    assert_eq!(tiny.checked_cmp(Rat::zero()), Ok(Ordering::Greater));
    // Cross products overflow i128 but the comparison stays exact.
    let a = Rat::new(i128::MAX, i128::MAX - 1).unwrap();
    let b = Rat::new(i128::MAX - 1, i128::MAX - 2).unwrap();
    assert_eq!(a.checked_cmp(b), Ok(Ordering::Less));
    // Intermediate overflow with a representable result goes through the wide path.
    let c = Rat::new(i128::MAX, 3).unwrap();
    let d = Rat::new(i128::MAX - 3, 3).unwrap();
    assert_eq!(c.checked_sub(d), Ok(Rat::one()));
    assert_eq!(min.floor_int(), Ok(i128::MIN));
    assert_eq!(Rat::new(-7, 2).unwrap().floor_int(), Ok(-4));
    assert_eq!(Rat::new(-7, 2).unwrap().ceil_int(), Ok(-3));
    assert_eq!(Rat::new(7, 2).unwrap().ceil_int(), Ok(4));
    assert_eq!(Rat::new(1, 0), Err(Cause::Domain));
    assert_eq!(Rat::one().checked_div(Rat::zero()), Err(Cause::Domain));
}

/// Reference: smallest k with 2^k >= x, by exact BigRational comparison.
fn ceil_log2_ref(x: &BigRational) -> i32 {
    let two = BigRational::from_integer(2.into());
    let one = BigRational::from_integer(1.into());
    let mut k = 0i32;
    let mut p = one.clone();
    if *x <= one {
        while &p / &two >= *x {
            p = &p / &two;
            k -= 1;
        }
    } else {
        while p < *x {
            p = &p * &two;
            k += 1;
        }
    }
    k
}

#[test]
fn ceil_log2_exact() {
    let r = |n, d| Rat::new(n, d).unwrap();
    assert_eq!(r(3, 2).ceil_log2(), Ok(1));
    assert_eq!(r(1, 4).ceil_log2(), Ok(-2));
    assert_eq!(r(1, 1).ceil_log2(), Ok(0));
    assert_eq!(r(2, 1).ceil_log2(), Ok(1));
    assert_eq!(r(5, 1).ceil_log2(), Ok(3));
    assert_eq!(r(1, 3).ceil_log2(), Ok(-1));
    assert_eq!(r(i128::MAX, 1).ceil_log2(), Ok(127));
    assert_eq!(r(1, i128::MAX).ceil_log2(), Ok(-126));
    assert_eq!(r(1, 4).ceil_log2_nonneg(), Ok(0));
    assert_eq!(r(3, 2).ceil_log2_nonneg(), Ok(1));
    for bad in [Rat::zero(), r(-1, 2), r(i128::MIN, 1)] {
        assert_eq!(bad.ceil_log2(), Err(Cause::Domain));
        assert_eq!(bad.ceil_log2_nonneg(), Err(Cause::Domain));
    }
    let mut rng = Rng(42);
    for _ in 0..3_000 {
        let x = rng.rat();
        if x.num() <= 0 {
            continue;
        }
        assert_eq!(x.ceil_log2(), Ok(ceil_log2_ref(&big(x))), "{x}");
        let gap = x.ceil_log2().unwrap() - x.floor_log2().unwrap();
        assert_eq!(gap, i32::from(x.exact_log2().is_none()), "{x}");
    }
}

#[test]
fn serde_and_structural_order() {
    let r = Rat::new(-6, 4).unwrap();
    let json = serde_json::to_string(&r).unwrap();
    assert_eq!(json, r#"{"num":"-3","den":"2"}"#);
    assert_eq!(serde_json::from_str::<Rat>(&json).unwrap(), r);
    let big_json = format!(r#"{{"num":"{}","den":"1"}}"#, i128::MIN);
    assert_eq!(
        serde_json::from_str::<Rat>(&big_json).unwrap().num(),
        i128::MIN
    );
    assert!(serde_json::from_str::<Rat>(r#"{"num":"1.5","den":"1"}"#).is_err());
    assert!(serde_json::from_str::<Rat>(r#"{"num":"1","den":"2","x":"1"}"#).is_err());
    // Non-canonical input is reduced.
    assert_eq!(
        serde_json::from_str::<Rat>(r#"{"num":"2","den":"-4"}"#).unwrap(),
        Rat::new(-1, 2).unwrap()
    );
    // Structural Ord (num, den) differs from numeric order.
    let (half, third) = (Rat::new(1, 2).unwrap(), Rat::new(1, 3).unwrap());
    assert_eq!(half.cmp(&third), Ordering::Less);
    assert_eq!(half.checked_cmp(third), Ok(Ordering::Greater));
}

#[test]
fn powers() {
    let r = |n, d| Rat::new(n, d).unwrap();
    assert_eq!(r(2, 3).checked_pow(3), Ok(r(8, 27)));
    assert_eq!(r(2, 3).checked_pow(-2), Ok(r(9, 4)));
    assert_eq!(Rat::zero().checked_pow(-1), Err(Cause::Domain));
    assert_eq!(r(2, 1).checked_pow(127), Err(Cause::Overflow));
    assert_eq!(
        r(-2, 1).checked_pow(127),
        Ok(Rat::new(i128::MIN, 1).unwrap())
    );
    assert_eq!(r(8, 1).exact_log2(), Some(3));
    assert_eq!(r(1, 8).exact_log2(), Some(-3));
    assert_eq!(r(3, 1).exact_log2(), None);
}
