use super::Cause;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// Reduced fraction. Ord is structural for map keys. Use checked_cmp for numeric order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "DecimalRat", into = "DecimalRat")]
pub struct Rat {
    num: i128,
    den: i128,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DecimalRat {
    num: String,
    den: String,
}

impl From<Rat> for DecimalRat {
    fn from(r: Rat) -> Self {
        Self {
            num: r.num.to_string(),
            den: r.den.to_string(),
        }
    }
}

impl TryFrom<DecimalRat> for Rat {
    type Error = &'static str;
    fn try_from(r: DecimalRat) -> Result<Self, Self::Error> {
        Self::new(
            r.num.parse().map_err(|_| "invalid numerator")?,
            r.den.parse().map_err(|_| "invalid denominator")?,
        )
        .map_err(|_| "invalid fraction")
    }
}

fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

impl Rat {
    pub fn new(num: i128, den: i128) -> Result<Self, Cause> {
        Self::fraction(
            num.unsigned_abs(),
            den.unsigned_abs(),
            (num < 0) != (den < 0),
        )
    }

    fn fraction(num: u128, den: u128, negative: bool) -> Result<Self, Cause> {
        if den == 0 {
            return Err(Cause::Domain);
        }
        let g = gcd(num, den);
        let den = i128::try_from(den / g).map_err(|_| Cause::Overflow)?;
        let magnitude = num / g;
        let num = if negative && magnitude == i128::MIN.unsigned_abs() {
            i128::MIN
        } else {
            let n = i128::try_from(magnitude).map_err(|_| Cause::Overflow)?;
            if negative {
                -n
            } else {
                n
            }
        };
        Ok(Self { num, den })
    }

    pub const fn zero() -> Self {
        Self { num: 0, den: 1 }
    }
    pub const fn one() -> Self {
        Self { num: 1, den: 1 }
    }
    pub const fn num(self) -> i128 {
        self.num
    }
    pub const fn den(self) -> i128 {
        self.den
    }

    fn combine(self, rhs: Self, subtract: bool) -> Result<Self, Cause> {
        let op = if subtract {
            i128::checked_sub
        } else {
            i128::checked_add
        };
        let g = gcd(self.den as u128, rhs.den as u128) as i128;
        let fast = (|| {
            let a = self.num.checked_mul(rhs.den / g)?;
            let b = rhs.num.checked_mul(self.den / g)?;
            op(a, b)
        })();
        let Some(n) = fast else {
            return self.combine_wide(rhs, subtract);
        };
        let reduce = gcd(n.unsigned_abs(), g as u128) as i128;
        let den = (self.den / g)
            .checked_mul(rhs.den / reduce)
            .ok_or(Cause::Overflow)?;
        Self::new(n / reduce, den)
    }

    /// Exact 256-bit path used when an intermediate cross product leaves `i128`.
    fn combine_wide(self, rhs: Self, subtract: bool) -> Result<Self, Cause> {
        let (q, s) = (self.den as u128, rhs.den as u128);
        let g = gcd(q, s);
        let x = U256::mul(self.num.unsigned_abs(), s / g);
        let y = U256::mul(rhs.num.unsigned_abs(), q / g);
        let (sx, sy) = (self.num < 0, (rhs.num < 0) != subtract);
        let (negative, magnitude) = if sx == sy {
            (sx, x.add(y))
        } else if x >= y {
            (sx, x.sub(y))
        } else {
            (sy, y.sub(x))
        };
        let reduce = gcd(magnitude.rem(g), g);
        let num = magnitude.div(reduce).ok_or(Cause::Overflow)?;
        let den = (q / g).checked_mul(s / reduce).ok_or(Cause::Overflow)?;
        Self::fraction(num, den, negative)
    }
    pub fn checked_add(self, rhs: Self) -> Result<Self, Cause> {
        self.combine(rhs, false)
    }
    pub fn checked_sub(self, rhs: Self) -> Result<Self, Cause> {
        self.combine(rhs, true)
    }

    fn product(self, rhs: Self, divide: bool) -> Result<Self, Cause> {
        let (a, b) = (self.num.unsigned_abs(), self.den as u128);
        let (c, d) = (rhs.num.unsigned_abs(), rhs.den as u128);
        let (c, d) = if divide { (d, c) } else { (c, d) };
        if d == 0 {
            return Err(Cause::Domain);
        }
        let (g, h) = (gcd(a, d), gcd(b, c));
        Self::fraction(
            (a / g).checked_mul(c / h).ok_or(Cause::Overflow)?,
            (b / h).checked_mul(d / g).ok_or(Cause::Overflow)?,
            (self.num < 0) != (rhs.num < 0),
        )
    }
    pub fn checked_mul(self, rhs: Self) -> Result<Self, Cause> {
        self.product(rhs, false)
    }
    pub fn checked_div(self, rhs: Self) -> Result<Self, Cause> {
        self.product(rhs, true)
    }
    pub fn checked_neg(self) -> Result<Self, Cause> {
        Ok(Self {
            num: self.num.checked_neg().ok_or(Cause::Overflow)?,
            den: self.den,
        })
    }
    pub fn checked_abs(self) -> Result<Self, Cause> {
        Ok(Self {
            num: self.num.checked_abs().ok_or(Cause::Overflow)?,
            den: self.den,
        })
    }

    /// Exact numeric comparison without any intermediate overflow.
    pub fn checked_cmp(self, rhs: Self) -> Result<Ordering, Cause> {
        Ok(self.numeric_cmp(rhs))
    }

    /// Infallible exact numeric order (continued-fraction comparison on `u128`).
    pub fn numeric_cmp(self, rhs: Self) -> Ordering {
        let (ls, rs) = (self.num.signum(), rhs.num.signum());
        if ls != rs {
            return ls.cmp(&rs);
        }
        let magnitude = cmp_fractions(
            self.num.unsigned_abs(),
            self.den as u128,
            rhs.num.unsigned_abs(),
            rhs.den as u128,
        );
        if ls < 0 {
            magnitude.reverse()
        } else {
            magnitude
        }
    }

    pub fn from_int(value: i128) -> Self {
        Self { num: value, den: 1 }
    }
    pub const fn is_zero(self) -> bool {
        self.num == 0
    }
    pub const fn is_positive(self) -> bool {
        self.num > 0
    }
    pub const fn is_negative(self) -> bool {
        self.num < 0
    }
    pub const fn is_integer(self) -> bool {
        self.den == 1
    }

    /// Exact power with a signed exponent; `0^k` for `k < 0` is a domain error.
    pub fn checked_pow(self, exp: i32) -> Result<Self, Cause> {
        let base = if exp < 0 {
            Self::one().checked_div(self)?
        } else {
            self
        };
        let mut result = Self::one();
        let mut square = base;
        let mut k = exp.unsigned_abs();
        while k > 0 {
            if k & 1 == 1 {
                result = result.checked_mul(square)?;
            }
            k >>= 1;
            if k > 0 {
                square = square.checked_mul(square)?;
            }
        }
        Ok(result)
    }

    /// Exact `ceil(log2(self))` for a strictly positive value.
    ///
    /// With `p/q` reduced, `k = bits(p) - bits(q)` satisfies `2^(k-1) < p/q < 2^(k+1)`;
    /// one shift on `u128` decides between `k` and `k + 1` without rounding.
    pub fn ceil_log2(self) -> Result<i32, Cause> {
        if self.num <= 0 {
            return Err(Cause::Domain);
        }
        let (p, q) = (self.num as u128, self.den as u128);
        let bits = |x: u128| 128 - x.leading_zeros() as i32;
        let k = bits(p) - bits(q);
        // bits(q) + k = bits(p) <= 127 and bits(p) - k = bits(q) <= 127: no shift overflow.
        let greater = if k >= 0 { p > q << k } else { p << (-k) > q };
        Ok(if greater { k + 1 } else { k })
    }

    /// `max(0, ceil(log2(self)))`, the offset variant that never lowers a bound.
    pub fn ceil_log2_nonneg(self) -> Result<i32, Cause> {
        Ok(self.ceil_log2()?.max(0))
    }

    /// Exact `floor(log2(self))` for a strictly positive value.
    pub fn floor_log2(self) -> Result<i32, Cause> {
        if self.num <= 0 {
            return Err(Cause::Domain);
        }
        let inverse = Self::fraction(self.den as u128, self.num as u128, false)?;
        Ok(-inverse.ceil_log2()?)
    }

    /// Exact power of two `2^k` when representable.
    pub fn pow2(k: i32) -> Result<Self, Cause> {
        if k.unsigned_abs() > 126 {
            return Err(Cause::Overflow);
        }
        if k >= 0 {
            Ok(Self::from_int(1i128 << k))
        } else {
            Ok(Self {
                num: 1,
                den: 1i128 << (-k),
            })
        }
    }

    /// `Some(k)` when the value is exactly `2^k`.
    pub fn exact_log2(self) -> Option<i32> {
        if self.num <= 0 {
            return None;
        }
        let (p, q) = (self.num as u128, self.den as u128);
        match (p.is_power_of_two(), q.is_power_of_two()) {
            (true, true) => Some(p.trailing_zeros() as i32 - q.trailing_zeros() as i32),
            _ => None,
        }
    }

    pub fn floor_int(self) -> Result<i128, Cause> {
        Ok(self.num.div_euclid(self.den))
    }
    pub fn ceil_int(self) -> Result<i128, Cause> {
        let floor = self.num.div_euclid(self.den);
        if self.num.rem_euclid(self.den) == 0 {
            Ok(floor)
        } else {
            floor.checked_add(1).ok_or(Cause::Overflow)
        }
    }
}

/// Unsigned 256-bit magnitude, only for exact fallbacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct U256 {
    hi: u128,
    lo: u128,
}

impl U256 {
    fn mul(a: u128, b: u128) -> U256 {
        const MASK: u128 = u64::MAX as u128;
        let (a1, a0, b1, b0) = (a >> 64, a & MASK, b >> 64, b & MASK);
        let (p00, p01, p10, p11) = (a0 * b0, a0 * b1, a1 * b0, a1 * b1);
        let mid = (p00 >> 64) + (p01 & MASK) + (p10 & MASK);
        U256 {
            hi: p11 + (p01 >> 64) + (p10 >> 64) + (mid >> 64),
            lo: (p00 & MASK) | (mid << 64),
        }
    }
    /// Callers guarantee no overflow (operands are below 2^255).
    fn add(self, o: U256) -> U256 {
        let (lo, carry) = self.lo.overflowing_add(o.lo);
        U256 {
            hi: self.hi + o.hi + carry as u128,
            lo,
        }
    }
    /// Callers guarantee `self >= o`.
    fn sub(self, o: U256) -> U256 {
        let (lo, borrow) = self.lo.overflowing_sub(o.lo);
        U256 {
            hi: self.hi - o.hi - borrow as u128,
            lo,
        }
    }
    fn bit(self, i: u32) -> u128 {
        if i >= 128 {
            (self.hi >> (i - 128)) & 1
        } else {
            (self.lo >> i) & 1
        }
    }
    /// Schoolbook binary division by a non-zero `u128`: (quotient, remainder).
    fn divrem(self, d: u128) -> (U256, u128) {
        let mut r: u128 = 0;
        let mut q = U256 { hi: 0, lo: 0 };
        for i in (0..256).rev() {
            let (t, c1) = r.overflowing_add(r);
            let (t, c2) = t.overflowing_add(self.bit(i));
            let ge = c1 || c2 || t >= d;
            r = if ge { t.wrapping_sub(d) } else { t };
            if ge {
                if i >= 128 {
                    q.hi |= 1 << (i - 128);
                } else {
                    q.lo |= 1 << i;
                }
            }
        }
        (q, r)
    }
    fn rem(self, d: u128) -> u128 {
        self.divrem(d).1
    }
    fn div(self, d: u128) -> Option<u128> {
        let (q, _) = self.divrem(d);
        (q.hi == 0).then_some(q.lo)
    }
}

/// Compare `a/b` with `c/d` for non-negative numerators and positive denominators.
fn cmp_fractions(mut a: u128, mut b: u128, mut c: u128, mut d: u128) -> Ordering {
    let mut flipped = false;
    loop {
        let (q1, q2) = (a / b, c / d);
        if q1 != q2 {
            let ord = q1.cmp(&q2);
            return if flipped { ord.reverse() } else { ord };
        }
        let (r1, r2) = (a % b, c % d);
        let ord = match (r1 == 0, r2 == 0) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => {
                // a/b - q = r1/b ; compare r1/b with r2/d  <=>  compare d/r2 with b/r1.
                (a, b, c, d) = (b, r1, d, r2);
                flipped = !flipped;
                continue;
            }
        };
        return if flipped { ord.reverse() } else { ord };
    }
}

impl std::fmt::Display for Rat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.den == 1 {
            write!(f, "{}", self.num)
        } else {
            write!(f, "{}/{}", self.num, self.den)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical_fractions() {
        assert_eq!(Rat::new(0, i128::MIN), Ok(Rat::zero()));
        assert_eq!(Rat::new(i128::MIN, i128::MIN), Ok(Rat::one()));
        assert_eq!(Rat::new(i128::MIN, -1), Err(Cause::Overflow));
        assert_eq!(Rat::new(1, 0), Err(Cause::Domain));
        let half = Rat::new(-2, -4).unwrap();
        assert_eq!(half.checked_add(half), Ok(Rat::one()));
        assert_eq!(
            serde_json::to_string(&half).unwrap(),
            r#"{"num":"1","den":"2"}"#
        );
        assert!(serde_json::from_str::<Rat>(r#"{"num":"1","den":"0"}"#).is_err());
    }
}
