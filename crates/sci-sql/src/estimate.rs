use sci_cost::v3::{Cost6, ExternalCosts, SiteKey};
use std::collections::BTreeMap;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SqlExternalCosts(pub BTreeMap<SiteKey, Cost6>);

impl ExternalCosts for SqlExternalCosts {
    fn lookup(&self, site: &SiteKey) -> Option<Cost6> {
        self.0.get(site).cloned()
    }
}

use crate::{analyze, Access, Dialect, Op, Plan, Schema, SqlError, Table, TableId};
use sci_cost::v3::{Atom, Bound, Cause, Expr, Mono, Rat};

fn atom(a: Atom) -> Expr {
    Expr([(Mono([(a, 1)].into()), Rat::one())].into())
}
pub(crate) fn size(name: String) -> Bound {
    Bound::Upper(atom(Atom::Size(name)))
}
pub(crate) fn number(n: u64) -> Bound {
    if n == 0 {
        return Bound::Upper(Expr::default());
    }
    Bound::Upper(Expr(
        [(Mono::default(), Rat::new(n.into(), 1).unwrap())].into(),
    ))
}
fn binary(a: &Bound, b: &Bound, op: impl FnOnce(&Expr, &Expr) -> Result<Expr, Cause>) -> Bound {
    let mut conditions = vec![];
    let mut parts = vec![];
    for x in [a, b] {
        match x {
            Bound::Unknown(c) => return Bound::Unknown(c.clone()),
            Bound::Conditional(e, cs) => {
                conditions.extend_from_slice(cs);
                parts.push(e)
            }
            Bound::Upper(e) => parts.push(e),
        }
    }
    conditions.sort();
    conditions.dedup();
    match op(parts[0], parts[1]) {
        Ok(e) if e.0.len() > 4096 => Bound::Unknown(Cause::Budget),
        Ok(e) if conditions.is_empty() => Bound::Upper(e),
        Ok(e) => Bound::Conditional(e, conditions),
        Err(c) => Bound::Unknown(c),
    }
}
pub(crate) fn add(a: &Bound, b: &Bound) -> Bound {
    binary(a, b, |x, y| {
        let mut out = x.clone();
        for (m, r) in &y.0 {
            let v = out.0.entry(m.clone()).or_insert(Rat::zero());
            *v = v.checked_add(*r)?;
        }
        Ok(out)
    })
}
fn mul(a: &Bound, b: &Bound) -> Bound {
    binary(a, b, |x, y| {
        if x.0.len().saturating_mul(y.0.len()) > 4096 {
            return Err(Cause::Budget);
        }
        let mut out = Expr::default();
        for (m, r) in &x.0 {
            for (n, s) in &y.0 {
                let mut key = m.clone();
                for (atom, p) in &n.0 {
                    let v = key.0.entry(atom.clone()).or_default();
                    *v = v.checked_add(*p).ok_or(Cause::Overflow)?;
                }
                let v = out.0.entry(key).or_insert(Rat::zero());
                *v = v.checked_add(r.checked_mul(*s)?)?;
            }
        }
        Ok(out)
    })
}
fn max(a: &Bound, b: &Bound) -> Bound {
    if a == b || b == &number(0) {
        return a.clone();
    }
    if a == &number(0) {
        return b.clone();
    }
    binary(a, b, |x, y| {
        let mut es = vec![];
        for e in [x, y] {
            if let Some((Mono(m), r)) = e.0.first_key_value() {
                if e.0.len() == 1 && *r == Rat::one() && m.len() == 1 {
                    if let Some((Atom::Max(v), 1)) = m.first_key_value() {
                        es.extend_from_slice(v);
                        continue;
                    }
                }
            }
            es.push(e.clone())
        }
        es.sort();
        es.dedup();
        if es.len() > 4096 {
            return Err(Cause::Budget);
        }
        Ok(atom(Atom::Max(es)))
    })
}
fn log(n: &Bound) -> Bound {
    binary(&max(n, &number(2)), &number(0), |x, _| {
        Ok(atom(Atom::Log2(Box::new(x.clone()))))
    })
}
fn unknown() -> Bound {
    Bound::Unknown(Cause::Unsupported)
}
fn base() -> Cost6 {
    Cost6 {
        db_roundtrips: number(1),
        ..Cost6::zero()
    }
}
pub(crate) fn read(
    id: &TableId,
    t: &Table,
    access: Access,
    unique: bool,
    stop: Option<u64>,
) -> Plan {
    let rows = if access == Access::Unknown {
        unknown()
    } else if unique {
        number(1)
    } else if let Some(k) = stop {
        number(k)
    } else {
        t.rows.clone()
    };
    // An index entry can require a second visit to fetch the base row.
    let visits = match access {
        Access::Seek { .. } => add(&log(&t.rows), &mul(&number(2), &rows)),
        _ => rows.clone(),
    };
    let cost = Cost6 {
        cpu_ops: visits.clone(),
        sql_rows_scanned: visits,
        peak_ram_bytes: if access == Access::Unknown {
            unknown()
        } else {
            t.width.clone()
        },
        alloc_volume_bytes: mul(&rows, &t.width),
        ..base()
    };
    Plan {
        op: Op::Read(id.clone(), access),
        inputs: vec![],
        rows,
        cost,
    }
}

pub(crate) fn unary(input: Plan, op: Op, width: &Bound, cap: Option<u64>) -> Plan {
    let mut cost = input.cost.clone();
    let n = &input.rows;
    let work = match op {
        Op::Sort | Op::Group => {
            let bytes = mul(n, width);
            cost.peak_ram_bytes = add(&cost.peak_ram_bytes, &bytes);
            cost.alloc_volume_bytes = add(&cost.alloc_volume_bytes, &bytes);
            mul(n, &log(n))
        }
        Op::Limit => number(1),
        _ => n.clone(),
    };
    cost.cpu_ops = add(&cost.cpu_ops, &work);
    let rows = match cap {
        Some(0) => number(0),
        Some(1) if op == Op::Group => number(1),
        Some(k) if n != &number(1) && n != &number(0) => number(k),
        _ => n.clone(),
    };
    Plan {
        op,
        rows,
        cost,
        inputs: vec![input],
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Join {
    Inner,
    Left,
    Right,
    Full,
}
pub(crate) fn join(l: &Plan, r: &Plan, kind: Join, hash: bool, width: &Bound) -> Plan {
    let (a, b) = (&l.cost, &r.cost);
    let (x, y) = (&l.rows, &r.rows);
    let product = mul(x, y);
    let rows = match kind {
        Join::Inner => product.clone(),
        Join::Left => mul(x, &max(&number(1), y)),
        Join::Right => mul(y, &max(&number(1), x)),
        Join::Full => add(&product, &add(x, y)),
    };
    let passes = if hash {
        number(1)
    } else if matches!(kind, Join::Full | Join::Right) {
        add(x, &number(1))
    } else {
        x.clone()
    };
    let combine = |a: &Bound, b: &Bound| add(a, &mul(&passes, b));
    let build = if hash || matches!(kind, Join::Right | Join::Full) {
        mul(y, width)
    } else {
        number(0)
    };
    let work = if hash {
        add(&product, &add(x, y))
    } else {
        rows.clone()
    };
    let cost = Cost6 {
        cpu_ops: add(&combine(&a.cpu_ops, &b.cpu_ops), &work),
        sql_rows_scanned: combine(&a.sql_rows_scanned, &b.sql_rows_scanned),
        peak_ram_bytes: add(&add(&a.peak_ram_bytes, &b.peak_ram_bytes), &build),
        alloc_volume_bytes: add(
            &combine(&a.alloc_volume_bytes, &b.alloc_volume_bytes),
            &add(&mul(&rows, width), &build),
        ),
        ..base()
    };
    Plan {
        op: if hash { Op::HashJoin } else { Op::NestedLoop },
        rows,
        cost,
        inputs: vec![l.clone(), r.clone()],
    }
}

// A multi-input Filter represents the union of independently covered OR arms.
pub(crate) fn union(inputs: Vec<Plan>, width: &Bound) -> Plan {
    let mut cost = base();
    let mut rows = number(0);
    for p in &inputs {
        rows = add(&rows, &p.rows);
        cost.cpu_ops = add(&cost.cpu_ops, &p.cost.cpu_ops);
        cost.alloc_volume_bytes = add(&cost.alloc_volume_bytes, &p.cost.alloc_volume_bytes);
        cost.sql_rows_scanned = add(&cost.sql_rows_scanned, &p.cost.sql_rows_scanned);
        cost.peak_ram_bytes = max(&cost.peak_ram_bytes, &p.cost.peak_ram_bytes);
    }
    let bytes = mul(&rows, width);
    cost.cpu_ops = add(&cost.cpu_ops, &mul(&rows, &log(&rows)));
    cost.peak_ram_bytes = add(&cost.peak_ram_bytes, &bytes);
    cost.alloc_volume_bytes = add(&cost.alloc_volume_bytes, &bytes);
    Plan {
        op: Op::Filter,
        rows,
        cost,
        inputs,
    }
}

impl SqlExternalCosts {
    /// Register a fixed plan or a caller-supplied conservative cost.
    pub fn register_query(&mut self, site: SiteKey, cost: Cost6) {
        self.0.insert(site, cost);
    }
    pub fn analyze_site(
        &mut self,
        site: SiteKey,
        sql: &str,
        dialect: Dialect,
        schema: &Schema,
    ) -> Result<Vec<Plan>, SqlError> {
        self.register_query(site.clone(), Cost6::unknown(Cause::Unsupported));
        let plans = analyze(sql, dialect, schema)?;
        let mut cost = base();
        for p in &plans {
            cost.cpu_ops = max(&cost.cpu_ops, &p.cost.cpu_ops);
            cost.sql_rows_scanned = max(&cost.sql_rows_scanned, &p.cost.sql_rows_scanned);
            cost.peak_ram_bytes = max(&cost.peak_ram_bytes, &p.cost.peak_ram_bytes);
            cost.alloc_volume_bytes = max(&cost.alloc_volume_bytes, &p.cost.alloc_volume_bytes);
        }
        // DP prunes intermediate alternatives. Never certify the simulated optimum.
        if plans.iter().any(|p| p.read_count() > 1) {
            cost = Cost6 {
                db_roundtrips: number(1),
                http_roundtrips: number(0),
                ..Cost6::unknown(Cause::Unsupported)
            };
        }
        self.register_query(site, cost);
        Ok(plans)
    }
}
