//! Asymptotic order on independent sizes (each at least 2) and per-unit Pareto comparison.
use super::expr::{normalize, MAX_TERMS};
use super::{Atom, Bound, Cause, Cost6, Domain, Expr, Mono, SymbolId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Per size: (power of the size, power of its logarithm). Absent means (0, 0).
#[derive(Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Shape(pub BTreeMap<SymbolId, (i32, i32)>);

pub fn dominates(a: &Shape, b: &Shape) -> bool {
    a.0.keys()
        .chain(b.0.keys())
        .all(|k| a.0.get(k).unwrap_or(&(0, 0)) >= b.0.get(k).unwrap_or(&(0, 0)))
}

pub fn aggravations(reference: &[Shape], new: &[Shape]) -> Vec<Shape> {
    let mut maxima = BTreeSet::new();
    for shape in new {
        if dominates(&Shape::default(), shape)
            || reference.iter().chain(&maxima).any(|s| dominates(s, shape))
        {
            continue;
        }
        maxima.retain(|s| !dominates(shape, s));
        maxima.insert(shape.clone());
    }
    maxima.into_iter().collect()
}

impl Shape {
    fn product(&self, other: &Shape) -> Result<Shape, Cause> {
        let mut out = self.0.clone();
        for (k, (p, l)) in &other.0 {
            let e = out.entry(k.clone()).or_insert((0, 0));
            e.0 = e.0.checked_add(*p).ok_or(Cause::Overflow)?;
            e.1 = e.1.checked_add(*l).ok_or(Cause::Overflow)?;
        }
        out.retain(|_, v| *v != (0, 0));
        Ok(Shape(out))
    }
    fn power(&self, k: i32) -> Result<Shape, Cause> {
        let mut out = BTreeMap::new();
        for (s, (p, l)) in &self.0 {
            out.insert(
                s.clone(),
                (
                    p.checked_mul(k).ok_or(Cause::Overflow)?,
                    l.checked_mul(k).ok_or(Cause::Overflow)?,
                ),
            );
        }
        out.retain(|_, v| *v != (0, 0));
        Ok(Shape(out))
    }
    fn strictly_dominates(&self, other: &Shape) -> bool {
        self != other && dominates(self, other)
    }
}

/// Keep only the maximal (non-dominated) vectors, sorted.
pub fn frontier(shapes: impl IntoIterator<Item = Shape>) -> Vec<Shape> {
    let all: BTreeSet<Shape> = shapes.into_iter().collect();
    all.iter()
        .filter(|s| !all.iter().any(|o| o.strictly_dominates(s)))
        .cloned()
        .collect()
}

/// Asymptotic frontier of a bound on independent sizes `>= 2`.
///
/// Positive `max` arms expand into alternatives. Negative terms are accepted only when
/// a positive term strictly dominates them; anything else (non-separable forms such as
/// `1/max(a, b)`, logarithms of non-polynomial arguments, uncertain signs) is refused.
/// The zero expression has the empty frontier.
pub fn shapes_of_expr(expr: &Expr, domain: &Domain) -> Result<Vec<Shape>, Cause> {
    expr_shapes(&normalize(expr.clone(), domain)?, 0)
}

fn mono_shapes(mono: &Mono, depth: usize) -> Result<Vec<Shape>, Cause> {
    let mut alts = vec![Shape::default()];
    for (atom, k) in &mono.0 {
        let atom_alts = atom_shapes(atom, depth + 1)?;
        if *k < 0 && atom_alts.len() > 1 {
            // 1/max(a, b) is a minimum: not separable into alternatives.
            return Err(Cause::Unsupported);
        }
        let mut next = Vec::new();
        for a in &alts {
            for b in &atom_alts {
                next.push(a.product(&b.power(*k)?)?);
                if next.len() > MAX_TERMS {
                    return Err(Cause::Budget);
                }
            }
        }
        alts = frontier(next);
    }
    Ok(alts)
}

fn expr_shapes(expr: &Expr, depth: usize) -> Result<Vec<Shape>, Cause> {
    if depth > super::expr::MAX_DEPTH {
        return Err(Cause::Budget);
    }
    let mut positive = Vec::new();
    let mut negative = Vec::new();
    for (mono, c) in &expr.0 {
        let alts = mono_shapes(mono, depth)?;
        if c.is_positive() {
            positive.extend(alts);
        } else {
            negative.extend(alts);
        }
    }
    for shape in &negative {
        if !positive.iter().any(|p| p.strictly_dominates(shape)) {
            return Err(Cause::Unsupported);
        }
    }
    Ok(frontier(positive))
}

fn atom_shapes(atom: &Atom, depth: usize) -> Result<Vec<Shape>, Cause> {
    match atom {
        Atom::Size(s) => Ok(vec![Shape(BTreeMap::from([(s.clone(), (1, 0))]))]),
        Atom::Max(args) => {
            let mut alts = Vec::new();
            for a in args {
                let shapes = expr_shapes(a, depth)?;
                if shapes.is_empty() {
                    // A zero arm never leads; it is dominated by any positive arm.
                    continue;
                }
                alts.extend(shapes);
            }
            if alts.is_empty() {
                return Err(Cause::Domain);
            }
            Ok(frontier(alts))
        }
        Atom::Log2(x) => {
            let inner = expr_shapes(x, depth)?;
            if inner.is_empty() {
                return Err(Cause::Domain);
            }
            // log2 of a polynomial in independent sizes grows like the sum (hence max)
            // of the logarithms of its leading sizes.
            let mut vars = BTreeSet::new();
            for shape in &inner {
                for (s, (p, _)) in &shape.0 {
                    // log of a log or of a decreasing factor is not modelled.
                    if *p <= 0 {
                        return Err(Cause::Unsupported);
                    }
                    vars.insert(s.clone());
                }
            }
            if vars.is_empty() {
                return Ok(vec![Shape::default()]);
            }
            Ok(vars
                .into_iter()
                .map(|s| Shape(BTreeMap::from([(s, (0, 1))])))
                .collect())
        }
    }
}

/// Outcome for one unit. `Aggravated` requires a proven strict increase of order: every
/// old maximal vector is strictly dominated by the new frontier and nothing new is lower.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnitComparison {
    Unchanged,
    Improved,
    Aggravated(Vec<Shape>),
    Unknown(Cause),
}

/// Overall reading of a six-unit comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict6 {
    Unchanged,
    Improved,
    Aggravated,
    /// At least one unit improved while another aggravated: published, never netted.
    Tradeoff,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostComparison6 {
    pub cpu_ops: UnitComparison,
    pub peak_ram_bytes: UnitComparison,
    pub alloc_volume_bytes: UnitComparison,
    pub db_roundtrips: UnitComparison,
    pub http_roundtrips: UnitComparison,
    pub sql_rows_scanned: UnitComparison,
    /// Units whose new frontier has vectors no old vector dominates, without a proof of
    /// strict increase (for instance `r` versus `c`): candidates, never blockers.
    pub candidates: BTreeMap<String, Vec<Shape>>,
}

/// Compare two bounds of the same unit on a common domain.
pub fn compare_bounds(old: &Bound, new: &Bound, domain: &Domain) -> UnitComparison {
    compare_bounds_inner(old, new, domain).0
}

fn compare_bounds_inner(old: &Bound, new: &Bound, domain: &Domain) -> (UnitComparison, Vec<Shape>) {
    let (old, new) = match (old, new) {
        (Bound::Unknown(c), _) | (_, Bound::Unknown(c)) => {
            return (UnitComparison::Unknown(c.clone()), Vec::new())
        }
        (Bound::Upper(a), Bound::Upper(b)) => (a, b),
        (Bound::Conditional(a, ca), Bound::Conditional(b, cb)) => {
            let sa: BTreeSet<_> = ca.iter().collect();
            let sb: BTreeSet<_> = cb.iter().collect();
            if sa != sb {
                return (UnitComparison::Unknown(Cause::Domain), Vec::new());
            }
            (a, b)
        }
        _ => return (UnitComparison::Unknown(Cause::Domain), Vec::new()),
    };
    let (old_s, new_s) = match (shapes_of_expr(old, domain), shapes_of_expr(new, domain)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(c), _) | (_, Err(c)) => return (UnitComparison::Unknown(c), Vec::new()),
    };
    let worse = aggravations(&old_s, &new_s);
    let better = aggravations(&new_s, &old_s);
    match (worse.is_empty(), better.is_empty()) {
        // Same frontier up to constants: constant factors never count.
        (true, true) => (UnitComparison::Unchanged, Vec::new()),
        (true, false) => (UnitComparison::Improved, Vec::new()),
        (false, true) => {
            // Strict increase: every old maximum is strictly below some new maximum.
            let proven = old_s
                .iter()
                .all(|o| new_s.iter().any(|n| n.strictly_dominates(o)));
            if proven {
                (UnitComparison::Aggravated(worse), Vec::new())
            } else {
                (UnitComparison::Unknown(Cause::Unsupported), worse)
            }
        }
        (false, false) => (UnitComparison::Unknown(Cause::Unsupported), worse),
    }
}

impl CostComparison6 {
    /// Each unit independently, on one common domain: no compensation between units.
    pub fn compare(old: &Cost6, new: &Cost6, domain: &Domain) -> Self {
        let mut candidates = BTreeMap::new();
        let mut unit = |name: &str, a: &Bound, b: &Bound| {
            let (cmp, cand) = compare_bounds_inner(a, b, domain);
            if !cand.is_empty() {
                candidates.insert(name.to_string(), cand);
            }
            cmp
        };
        let cpu_ops = unit("cpu_ops", &old.cpu_ops, &new.cpu_ops);
        let peak_ram_bytes = unit("peak_ram_bytes", &old.peak_ram_bytes, &new.peak_ram_bytes);
        let alloc_volume_bytes = unit(
            "alloc_volume_bytes",
            &old.alloc_volume_bytes,
            &new.alloc_volume_bytes,
        );
        let db_roundtrips = unit("db_roundtrips", &old.db_roundtrips, &new.db_roundtrips);
        let http_roundtrips = unit(
            "http_roundtrips",
            &old.http_roundtrips,
            &new.http_roundtrips,
        );
        let sql_rows_scanned = unit(
            "sql_rows_scanned",
            &old.sql_rows_scanned,
            &new.sql_rows_scanned,
        );
        Self {
            cpu_ops,
            peak_ram_bytes,
            alloc_volume_bytes,
            db_roundtrips,
            http_roundtrips,
            sql_rows_scanned,
            candidates,
        }
    }

    pub fn units(&self) -> [(&'static str, &UnitComparison); 6] {
        [
            ("cpu_ops", &self.cpu_ops),
            ("peak_ram_bytes", &self.peak_ram_bytes),
            ("alloc_volume_bytes", &self.alloc_volume_bytes),
            ("db_roundtrips", &self.db_roundtrips),
            ("http_roundtrips", &self.http_roundtrips),
            ("sql_rows_scanned", &self.sql_rows_scanned),
        ]
    }

    pub fn aggravated_units(&self) -> Vec<&'static str> {
        self.units()
            .into_iter()
            .filter(|(_, u)| matches!(u, UnitComparison::Aggravated(_)))
            .map(|(n, _)| n)
            .collect()
    }

    pub fn improved_units(&self) -> Vec<&'static str> {
        self.units()
            .into_iter()
            .filter(|(_, u)| matches!(u, UnitComparison::Improved))
            .map(|(n, _)| n)
            .collect()
    }

    /// Opposite movements on different units (e.g. less CPU, more RAM).
    pub fn has_tradeoff(&self) -> bool {
        !self.aggravated_units().is_empty() && !self.improved_units().is_empty()
    }

    /// A regression blocks only with a proven strict increase on some unit; an
    /// improvement elsewhere never compensates it.
    pub fn blocks(&self) -> bool {
        !self.aggravated_units().is_empty()
    }

    pub fn verdict(&self) -> Verdict6 {
        let units = self.units();
        if self.has_tradeoff() {
            Verdict6::Tradeoff
        } else if self.blocks() {
            Verdict6::Aggravated
        } else if units
            .iter()
            .any(|(_, u)| matches!(u, UnitComparison::Unknown(_)))
        {
            Verdict6::Unknown
        } else if !self.improved_units().is_empty() {
            Verdict6::Improved
        } else {
            Verdict6::Unchanged
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v3::expr::{mul, n_log2_n, scale};
    use crate::v3::Rat;

    fn shape(pairs: &[(&str, (i32, i32))]) -> Shape {
        Shape(pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect())
    }

    #[test]
    fn shapes_and_order() {
        let dom = Domain::default();
        let n = Expr::size("n");
        let n2 = mul(&n, &n, &dom).unwrap();
        let nlogn = n_log2_n(&n, &dom).unwrap();
        let s2 = shapes_of_expr(&n2, &dom).unwrap();
        let sl = shapes_of_expr(&nlogn, &dom).unwrap();
        assert_eq!(s2, vec![shape(&[("n", (2, 0))])]);
        assert_eq!(sl, vec![shape(&[("n", (1, 1))])]);
        assert!(dominates(&s2[0], &sl[0]) && !dominates(&sl[0], &s2[0]));
        let r = shape(&[("r", (1, 0))]);
        let c = shape(&[("c", (1, 0))]);
        assert!(!dominates(&r, &c) && !dominates(&c, &r));
        let three_n2 = scale(&n2, Rat::from_int(3), &dom).unwrap();
        assert_eq!(
            compare_bounds(&Bound::Upper(n2.clone()), &Bound::Upper(three_n2), &dom),
            UnitComparison::Unchanged
        );
        assert_eq!(
            compare_bounds(
                &Bound::Upper(nlogn.clone()),
                &Bound::Upper(n2.clone()),
                &dom
            ),
            UnitComparison::Aggravated(vec![shape(&[("n", (2, 0))])])
        );
        assert_eq!(
            compare_bounds(&Bound::Upper(n2), &Bound::Upper(nlogn), &dom),
            UnitComparison::Improved
        );
    }
}
