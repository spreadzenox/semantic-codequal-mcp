use crate::*;
use serde::ser::{Serialize, SerializeStruct, Serializer};
use std::cmp::Ordering;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Knowledge<T> {
    Exact(T),
    Approx(T),
    Conditional(T, Vec<Assumption>),
    Unknown(UnknownOrigin),
}

impl<T: Serialize> Serialize for Knowledge<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut record = serializer.serialize_struct(
            "Knowledge",
            if matches!(self, Self::Conditional(..)) {
                3
            } else {
                2
            },
        )?;
        match self {
            Self::Exact(value) | Self::Approx(value) => {
                let kind = if matches!(self, Self::Exact(_)) {
                    "exact"
                } else {
                    "approx"
                };
                record.serialize_field("kind", kind)?;
                record.serialize_field("value", value)?;
            }
            Self::Conditional(value, assumptions) => {
                record.serialize_field("kind", "conditional")?;
                record.serialize_field("value", value)?;
                let mut ids: Vec<_> = assumptions.iter().map(|assumption| assumption.id).collect();
                ids.sort_unstable();
                record.serialize_field("assumptions", &ids)?;
            }
            Self::Unknown(origin) => {
                record.serialize_field("kind", "unknown")?;
                record.serialize_field("origin", &origin.id)?;
            }
        }
        record.end()
    }
}

/// All fields are length-delimited. Include the snapshot unit, anchor, role and occurrence.
pub fn symbol_id(domain: &str, parts: &[&[u8]]) -> SymbolId {
    let mut hasher = blake3::Hasher::new_derive_key("semantic-code-intel symbol id v1");
    for part in std::iter::once(domain.as_bytes()).chain(parts.iter().copied()) {
        hasher.update(&(part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    hasher.finalize().to_hex().to_string()
}

impl<T> Knowledge<T> {
    pub fn value(&self) -> Option<&T> {
        match self {
            Self::Exact(value) | Self::Approx(value) | Self::Conditional(value, _) => Some(value),
            Self::Unknown(_) => None,
        }
    }

    pub fn origin(&self) -> Option<&UnknownOrigin> {
        match self {
            Self::Unknown(origin) => Some(origin),
            _ => None,
        }
    }
}

/// The least representable envelope for two values, when the domain has one.
pub trait JoinDomain: Clone + Eq {
    fn envelope(&self, other: &Self) -> Option<Self>;
}

impl<T: JoinDomain> Knowledge<T> {
    /// Supply an origin at the join site. Register a resulting new origin in the
    /// function's unknown table before referencing it from another fact.
    pub fn join(&self, other: &Self, mut site: UnknownOrigin) -> Self {
        if self == other {
            return self.clone();
        }
        let conditions = |knowledge: &Self| match knowledge {
            Self::Conditional(_, assumptions) => assumptions.clone(),
            _ => vec![],
        };
        let mut left = conditions(self);
        let mut right = conditions(other);
        left.sort_by_key(|assumption| assumption.id);
        right.sort_by_key(|assumption| assumption.id);
        // A stronger existing guard is already satisfiable and is sufficient
        // for both alternatives. Unrelated guard sets need a solver.
        let common = if left.iter().all(|assumption| right.contains(assumption)) {
            Some(right)
        } else if right.iter().all(|assumption| left.contains(assumption)) {
            Some(left)
        } else {
            None
        };
        if let Some(common) = common {
            if let Some(value) = self
                .value()
                .zip(other.value())
                .and_then(|(a, b)| a.envelope(b))
            {
                if common.is_empty() {
                    return Self::Approx(value);
                }
                return Self::Conditional(value, common);
            }
        }
        site.kind = OriginKind::Join;
        for parent in [self.origin(), other.origin()].into_iter().flatten() {
            site.causes.push(parent.id.clone());
        }
        site.causes.sort_unstable();
        site.causes.dedup();
        Self::Unknown(site)
    }
}

impl JoinDomain for EffectMask {
    fn envelope(&self, other: &Self) -> Option<Self> {
        Some(self.join(other))
    }
}

impl JoinDomain for TypeSet {
    fn envelope(&self, other: &Self) -> Option<Self> {
        let mut types = Self::closed(self.atoms.iter().chain(&other.atoms));
        types.open = self.open || other.open;
        Some(types)
    }
}

impl JoinDomain for ValueRange {
    fn envelope(&self, other: &Self) -> Option<Self> {
        if self.repr != other.repr {
            return None;
        }
        let bound = |left: &Option<String>, right: &Option<String>, take_right| {
            let (left, right) = left.as_ref().zip(right.as_ref())?;
            let order = compare_decimal(left, right)?;
            Some(if order == take_right { right } else { left }.clone())
        };
        let (lower, upper) = match (self.finite, other.finite) {
            (false, _) => (other.lower.clone(), other.upper.clone()),
            (_, false) => (self.lower.clone(), self.upper.clone()),
            (true, true) => (
                bound(&self.lower, &other.lower, Ordering::Greater),
                bound(&self.upper, &other.upper, Ordering::Less),
            ),
        };
        Some(Self {
            repr: self.repr.clone(),
            lower,
            upper,
            finite: self.finite || other.finite,
            may_nan: self.may_nan || other.may_nan,
            may_neg_inf: self.may_neg_inf || other.may_neg_inf,
            may_pos_inf: self.may_pos_inf || other.may_pos_inf,
            may_neg_zero: self.may_neg_zero || other.may_neg_zero,
        })
    }
}

/// Compare exact decimal strings by decimal magnitude and then significant digits.
pub(crate) fn compare_decimal(left: &str, right: &str) -> Option<Ordering> {
    fn parts(text: &str) -> Option<(i8, i64, Vec<u8>)> {
        let (mantissa, exponent) = match text.split_once(['e', 'E']) {
            Some((head, tail)) => (head, tail.parse::<i64>().ok()?),
            None => (text, 0),
        };
        let negative = mantissa.starts_with('-');
        let mantissa = mantissa.strip_prefix(['-', '+']).unwrap_or(mantissa);
        let (whole, fractional) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let digits: Vec<_> = whole.bytes().chain(fractional.bytes()).collect();
        if digits.is_empty() || digits.iter().any(|byte| !byte.is_ascii_digit()) {
            return None;
        }
        let Some(first) = digits.iter().position(|byte| *byte != b'0') else {
            return Some((0, 0, vec![]));
        };
        let end = digits.iter().rposition(|byte| *byte != b'0')? + 1;
        let magnitude = exponent.checked_add(whole.len() as i64 - first as i64)?;
        Some((
            if negative { -1 } else { 1 },
            magnitude,
            digits[first..end].to_vec(),
        ))
    }

    let (a_sign, a_mag, a_digits) = parts(left)?;
    let (b_sign, b_mag, b_digits) = parts(right)?;
    let order = a_mag.cmp(&b_mag).then_with(|| a_digits.cmp(&b_digits));
    Some(
        a_sign
            .cmp(&b_sign)
            .then(if a_sign < 0 { order.reverse() } else { order }),
    )
}

impl JoinDomain for AliasKind {
    fn envelope(&self, other: &Self) -> Option<Self> {
        Some(if self == other { *self } else { Self::May })
    }
}

impl JoinDomain for Vec<CallTarget> {
    fn envelope(&self, other: &Self) -> Option<Self> {
        let mut targets: Vec<_> = self.iter().chain(other).cloned().collect();
        targets.sort_by(|a, b| {
            (&a.symbol, a.function, a.external_dep).cmp(&(&b.symbol, b.function, b.external_dep))
        });
        targets.dedup();
        Some(targets)
    }
}

impl JoinDomain for ExprId {
    fn envelope(&self, other: &Self) -> Option<Self> {
        (self == other).then_some(*self)
    }
}

impl JoinDomain for bool {
    fn envelope(&self, other: &Self) -> Option<Self> {
        (self == other).then_some(*self)
    }
}
