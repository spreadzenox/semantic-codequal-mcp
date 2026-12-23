//! Six independent cost units and their sequence, branch and loop combinators.
use super::expr::{self, normalize};
use super::{Domain, Expr, SymbolId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Cause {
    Overflow,
    Domain,
    Budget,
    Unresolved(SymbolId),
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Bound {
    Upper(Expr),
    Conditional(Expr, Vec<String>),
    Unknown(Cause),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cost6 {
    pub cpu_ops: Bound,
    pub peak_ram_bytes: Bound,
    pub alloc_volume_bytes: Bound,
    pub db_roundtrips: Bound,
    pub http_roundtrips: Bound,
    pub sql_rows_scanned: Bound,
}

/// Names one of the six units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Unit6 {
    CpuOps,
    PeakRamBytes,
    AllocVolumeBytes,
    DbRoundtrips,
    HttpRoundtrips,
    SqlRowsScanned,
}

impl Unit6 {
    pub const ALL: [Unit6; 6] = [
        Unit6::CpuOps,
        Unit6::PeakRamBytes,
        Unit6::AllocVolumeBytes,
        Unit6::DbRoundtrips,
        Unit6::HttpRoundtrips,
        Unit6::SqlRowsScanned,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Unit6::CpuOps => "cpu_ops",
            Unit6::PeakRamBytes => "peak_ram_bytes",
            Unit6::AllocVolumeBytes => "alloc_volume_bytes",
            Unit6::DbRoundtrips => "db_roundtrips",
            Unit6::HttpRoundtrips => "http_roundtrips",
            Unit6::SqlRowsScanned => "sql_rows_scanned",
        }
    }
}

fn merge_conditions(a: &[String], b: &[String]) -> Vec<String> {
    a.iter()
        .chain(b)
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn make(expr: Result<Expr, Cause>, conditions: Vec<String>) -> Bound {
    match expr {
        Err(cause) => Bound::Unknown(cause),
        Ok(e) if conditions.is_empty() => Bound::Upper(e),
        Ok(e) => Bound::Conditional(e, conditions),
    }
}

impl Bound {
    pub fn zero() -> Bound {
        Bound::Upper(Expr::zero())
    }
    pub fn int(value: i128) -> Bound {
        Bound::Upper(Expr::int(value))
    }
    pub fn expr(&self) -> Option<&Expr> {
        match self {
            Bound::Upper(e) | Bound::Conditional(e, _) => Some(e),
            Bound::Unknown(_) => None,
        }
    }
    pub fn conditions(&self) -> &[String] {
        match self {
            Bound::Conditional(_, c) => c,
            _ => &[],
        }
    }
    pub fn cause(&self) -> Option<&Cause> {
        match self {
            Bound::Unknown(c) => Some(c),
            _ => None,
        }
    }
    pub fn is_unknown(&self) -> bool {
        matches!(self, Bound::Unknown(_))
    }
    /// Exactly zero under every condition.
    pub fn is_zero(&self) -> bool {
        self.expr().is_some_and(Expr::is_zero)
    }

    fn lift2(&self, other: &Bound, op: impl FnOnce(&Expr, &Expr) -> Result<Expr, Cause>) -> Bound {
        match (self, other) {
            (Bound::Unknown(c), _) | (_, Bound::Unknown(c)) => Bound::Unknown(c.clone()),
            _ => {
                let (a, b) = (self.expr().expect("known"), other.expr().expect("known"));
                make(
                    op(a, b),
                    merge_conditions(self.conditions(), other.conditions()),
                )
            }
        }
    }

    pub fn add(&self, other: &Bound, domain: &Domain) -> Bound {
        self.lift2(other, |a, b| expr::add(a, b, domain))
    }
    pub fn max(&self, other: &Bound, domain: &Domain) -> Bound {
        self.lift2(other, |a, b| expr::max(vec![a.clone(), b.clone()], domain))
    }
    /// Product; an exact zero absorbs even an unknown factor.
    pub fn mul(&self, other: &Bound, domain: &Domain) -> Bound {
        if self.is_zero() && self.conditions().is_empty() {
            return self.clone();
        }
        if other.is_zero() && other.conditions().is_empty() {
            return other.clone();
        }
        self.lift2(other, |a, b| expr::mul(a, b, domain))
    }
    pub fn with_condition(self, condition: impl Into<String>) -> Bound {
        let condition = condition.into();
        match self {
            Bound::Upper(e) => Bound::Conditional(e, vec![condition]),
            Bound::Conditional(e, c) => Bound::Conditional(e, merge_conditions(&c, &[condition])),
            unknown => unknown,
        }
    }
    pub fn normalized(&self, domain: &Domain) -> Bound {
        match self {
            Bound::Unknown(c) => Bound::Unknown(c.clone()),
            known => make(
                normalize(known.expr().expect("known").clone(), domain),
                known.conditions().to_vec(),
            ),
        }
    }
    /// Apply an expression rewrite (for example substitution) keeping conditions.
    pub fn map_expr(&self, f: impl FnOnce(&Expr) -> Result<Expr, Cause>) -> Bound {
        match self {
            Bound::Unknown(c) => Bound::Unknown(c.clone()),
            known => make(f(known.expr().expect("known")), known.conditions().to_vec()),
        }
    }
}

impl Cost6 {
    fn uniform(bound: Bound) -> Self {
        Self {
            cpu_ops: bound.clone(),
            peak_ram_bytes: bound.clone(),
            alloc_volume_bytes: bound.clone(),
            db_roundtrips: bound.clone(),
            http_roundtrips: bound.clone(),
            sql_rows_scanned: bound,
        }
    }
    pub fn zero() -> Self {
        Self::uniform(Bound::Upper(Expr::default()))
    }
    pub fn unknown(cause: Cause) -> Self {
        Self::uniform(Bound::Unknown(cause))
    }

    pub fn get(&self, unit: Unit6) -> &Bound {
        match unit {
            Unit6::CpuOps => &self.cpu_ops,
            Unit6::PeakRamBytes => &self.peak_ram_bytes,
            Unit6::AllocVolumeBytes => &self.alloc_volume_bytes,
            Unit6::DbRoundtrips => &self.db_roundtrips,
            Unit6::HttpRoundtrips => &self.http_roundtrips,
            Unit6::SqlRowsScanned => &self.sql_rows_scanned,
        }
    }
    pub fn get_mut(&mut self, unit: Unit6) -> &mut Bound {
        match unit {
            Unit6::CpuOps => &mut self.cpu_ops,
            Unit6::PeakRamBytes => &mut self.peak_ram_bytes,
            Unit6::AllocVolumeBytes => &mut self.alloc_volume_bytes,
            Unit6::DbRoundtrips => &mut self.db_roundtrips,
            Unit6::HttpRoundtrips => &mut self.http_roundtrips,
            Unit6::SqlRowsScanned => &mut self.sql_rows_scanned,
        }
    }
    pub fn map(&self, mut f: impl FnMut(Unit6, &Bound) -> Bound) -> Cost6 {
        let mut out = self.clone();
        for unit in Unit6::ALL {
            *out.get_mut(unit) = f(unit, self.get(unit));
        }
        out
    }
    fn zip(&self, other: &Cost6, mut f: impl FnMut(Unit6, &Bound, &Bound) -> Bound) -> Cost6 {
        self.map(|unit, a| f(unit, a, other.get(unit)))
    }

    /// Mark one unit unknown while preserving every other partial result.
    pub fn unknown_unit(mut self, unit: Unit6, cause: Cause) -> Cost6 {
        *self.get_mut(unit) = Bound::Unknown(cause);
        self
    }
    /// Units that still carry a (possibly conditional) bound.
    pub fn known_units(&self) -> Vec<Unit6> {
        Unit6::ALL
            .into_iter()
            .filter(|u| !self.get(*u).is_unknown())
            .collect()
    }
    pub fn is_fully_known(&self) -> bool {
        self.known_units().len() == 6
    }
    pub fn with_condition(&self, condition: &str) -> Cost6 {
        self.map(|_, b| b.clone().with_condition(condition))
    }

    /// Unit-wise sum, peaks included (independent simultaneous use).
    pub fn add_in(&self, other: &Cost6, domain: &Domain) -> Cost6 {
        self.zip(other, |_, a, b| a.add(b, domain))
    }

    /// `a` then `b`: additive except `peak = max(peak_a, live_a + peak_b)`.
    pub fn seq(a: &Cost6, b: &Cost6, live_a: &Bound) -> Cost6 {
        Self::seq_in(a, b, live_a, &Domain::default())
    }
    pub fn seq_in(a: &Cost6, b: &Cost6, live_a: &Bound, domain: &Domain) -> Cost6 {
        a.zip(b, |unit, x, y| match unit {
            Unit6::PeakRamBytes => x.max(&live_a.add(y, domain), domain),
            _ => x.add(y, domain),
        })
    }

    /// Exclusive branches: unit-wise maximum.
    pub fn branch_max(a: &Cost6, b: &Cost6) -> Cost6 {
        Self::branch_max_in(a, b, &Domain::default())
    }
    pub fn branch_max_in(a: &Cost6, b: &Cost6, domain: &Domain) -> Cost6 {
        a.zip(b, |_, x, y| x.max(y, domain))
    }

    /// Unit-wise product by a count (exact zeros absorb unknown counts).
    pub fn scale_in(&self, count: &Bound, domain: &Domain) -> Cost6 {
        self.map(|_, b| count.mul(b, domain))
    }

    /// `n` iterations of `body`: totals are `n * body`, and
    /// `peak = peak_body + max(0, n - 1) * retained_per_iter`. Without a retention bound,
    /// the whole per-iteration allocation volume is assumed retained.
    pub fn loop_bound(n: &Bound, body: &Cost6, retained_per_iter: Option<&Bound>) -> Cost6 {
        Self::loop_bound_in(n, body, retained_per_iter, &Domain::default())
    }
    pub fn loop_bound_in(
        n: &Bound,
        body: &Cost6,
        retained_per_iter: Option<&Bound>,
        domain: &Domain,
    ) -> Cost6 {
        let retained = retained_per_iter.unwrap_or(&body.alloc_volume_bytes);
        body.map(|unit, b| match unit {
            Unit6::PeakRamBytes => {
                if retained.is_zero() && retained.conditions().is_empty() {
                    return b.clone();
                }
                let extra = n.map_expr(|e| {
                    let minus_one = expr::sub(e, &Expr::one(), domain)?;
                    expr::max(vec![Expr::zero(), minus_one], domain)
                });
                b.add(&extra.mul(retained, domain), domain)
            }
            _ => n.mul(b, domain),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_units_initialized() {
        for (cost, expected) in [
            (Cost6::zero(), Bound::Upper(Expr::default())),
            (Cost6::unknown(Cause::Budget), Bound::Unknown(Cause::Budget)),
        ] {
            for unit in [
                cost.cpu_ops,
                cost.peak_ram_bytes,
                cost.alloc_volume_bytes,
                cost.db_roundtrips,
                cost.http_roundtrips,
                cost.sql_rows_scanned,
            ] {
                assert_eq!(unit, expected);
            }
        }
    }

    fn unit_cost(cpu: i128, peak: i128, alloc: i128) -> Cost6 {
        Cost6 {
            cpu_ops: Bound::int(cpu),
            peak_ram_bytes: Bound::int(peak),
            alloc_volume_bytes: Bound::int(alloc),
            ..Cost6::zero()
        }
    }

    #[test]
    fn seq_branch_loop() {
        let a = unit_cost(2, 10, 10);
        let b = unit_cost(3, 4, 4);
        let s = Cost6::seq(&a, &b, &Bound::int(8));
        assert_eq!(s.cpu_ops, Bound::int(5));
        assert_eq!(s.peak_ram_bytes, Bound::int(12));
        assert_eq!(s.alloc_volume_bytes, Bound::int(14));
        let m = Cost6::branch_max(&a, &b);
        assert_eq!(m.cpu_ops, Bound::int(3));
        assert_eq!(m.peak_ram_bytes, Bound::int(10));

        let dom = Domain::with_positive(["n"]);
        let n = Bound::Upper(Expr::size("n"));
        let l = Cost6::loop_bound_in(&n, &b, Some(&Bound::int(2)), &dom);
        assert_eq!(l.cpu_ops.expr().unwrap().to_string(), "3*n");
        assert_eq!(l.peak_ram_bytes.expr().unwrap().to_string(), "2 + 2*n");
        // Unknown retention falls back to the allocation volume.
        let l = Cost6::loop_bound_in(&n, &b, None, &dom);
        assert_eq!(l.peak_ram_bytes.expr().unwrap().to_string(), "4*n");
        // Unknown trip count keeps exact zero units.
        let l = Cost6::loop_bound(&Bound::Unknown(Cause::Unsupported), &b, None);
        assert_eq!(l.db_roundtrips, Bound::zero());
        assert!(l.cpu_ops.is_unknown());
        let partial = a.clone().unknown_unit(Unit6::CpuOps, Cause::Budget);
        assert_eq!(partial.known_units().len(), 5);
        assert_eq!(partial.peak_ram_bytes, Bound::int(10));
    }

    #[test]
    fn conditions_merge() {
        let dom = Domain::default();
        let a = Bound::int(1).with_condition("x");
        let b = Bound::int(2).with_condition("y");
        assert_eq!(
            a.add(&b, &dom),
            Bound::Conditional(Expr::int(3), vec!["x".into(), "y".into()])
        );
        assert_eq!(
            a.max(&Bound::Unknown(Cause::Domain), &dom),
            Bound::Unknown(Cause::Domain)
        );
    }
}
