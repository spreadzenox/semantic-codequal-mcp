use crate::TableId;
use sci_cost::v3::{Bound, Cost6};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Access {
    Scan,
    Seek { index: usize, prefix: usize },
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
    Read(TableId, Access),
    Filter,
    NestedLoop,
    HashJoin,
    Sort,
    Group,
    Limit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub op: Op,
    pub inputs: Vec<Plan>,
    pub rows: Bound,
    pub cost: Cost6,
}

use crate::{
    estimate::{self, Join},
    query::Relation,
    SqlError,
};

impl Plan {
    pub(crate) fn read_count(&self) -> usize {
        usize::from(matches!(self.op, Op::Read(..)))
            + self.inputs.iter().map(Self::read_count).sum::<usize>()
    }
}

#[derive(Clone)]
struct Candidate {
    plan: Plan,
    width: Bound,
    ordered: bool,
    // Ranking only. These nominal cardinalities never enter a reported bound.
    rows: u64,
    work: u64,
}
impl Candidate {
    fn ranking(&self) -> (u64, u64) {
        (self.work, self.rows)
    }
}

// A backwards B-tree walk flips every direction together.
fn ordered_by(index: &[String], order: &[String]) -> bool {
    index.starts_with(order)
        || (index.len() >= order.len()
            && index.iter().zip(order).all(|(a, b)| {
                a.strip_suffix(" DESC") == Some(b) || b.strip_suffix(" DESC") == Some(a)
            }))
}

fn paths(r: &Relation, mask: usize, stop: Option<u64>) -> Vec<Candidate> {
    let width = r.table.width.clone();
    let mut out = vec![];
    let mut push = |plan: Plan, ordered: bool, rows: u64, work: u64| {
        out.push(Candidate {
            plan,
            width: width.clone(),
            ordered,
            rows,
            work,
        });
    };
    if r.unknown {
        push(
            estimate::read(&r.id, &r.table, Access::Unknown, false, None),
            false,
            1000,
            1000,
        );
        return out;
    }
    let scan = estimate::read(
        &r.id,
        &r.table,
        Access::Scan,
        false,
        stop.filter(|_| r.order.is_empty()),
    );
    push(scan, false, 1000, 1000);
    let mut arms = vec![];
    for branch in &r.branches {
        let facts: Vec<_> = branch
            .iter()
            .filter(|f| f.needs & mask == f.needs)
            .collect();
        let mut best = None;
        for (index, i) in r.table.indexes.iter().enumerate() {
            if i.keys.is_empty() {
                continue;
            }
            if i.predicate.is_some()
                && !r.partial[index].as_ref().is_some_and(|required| {
                    required.iter().all(|p| facts.iter().any(|f| f.implies(p)))
                })
            {
                continue;
            }
            let mut eq = 0;
            let mut range = false;
            for k in &i.keys {
                let k = k.trim_end_matches(" DESC");
                if facts.iter().any(|f| f.key == k && f.op == "=") {
                    eq += 1
                } else {
                    range = facts
                        .iter()
                        .any(|f| f.key == k && matches!(f.op.as_str(), ">" | "<" | ">=" | "<="));
                    break;
                }
            }
            let prefix = eq + usize::from(range);
            let ordered = !r.order.is_empty()
                && (ordered_by(&i.keys, &r.order) || ordered_by(&i.keys[eq..], &r.order));
            if prefix == 0 && !ordered {
                continue;
            }
            let unique = i.unique && eq == i.keys.len();
            let rows = if unique {
                1
            } else if prefix == 0 {
                1000
            } else {
                100 / (prefix as u64)
            };
            let plan = estimate::read(
                &r.id,
                &r.table,
                Access::Seek { index, prefix },
                unique,
                stop.filter(|_| ordered || r.order.is_empty()),
            );
            if r.branches.len() == 1 {
                push(plan, ordered, rows, 10 + rows)
            } else if prefix > 0 && best.as_ref().is_none_or(|(n, _)| rows < *n) {
                best = Some((rows, plan))
            }
        }
        if let Some((_, p)) = best {
            arms.push(p)
        }
    }
    if arms.len() == r.branches.len() {
        push(estimate::union(arms, &width), false, 200, 300)
    }
    out
}

fn extend(
    left: Option<&Candidate>,
    mask: usize,
    r: &Relation,
    stop: Option<u64>,
) -> Vec<Candidate> {
    let Some(l) = left else {
        return paths(r, 0, stop);
    };
    let mut out = vec![];
    for hash in [false, true] {
        if hash
            && !r.branches.iter().all(|arm| {
                arm.iter().any(|f| {
                    f.op == "="
                        && f.needs & mask != 0
                        && r.branches.iter().all(|other| other.contains(f))
                })
            })
        {
            continue;
        }
        for right in paths(r, if hash { 0 } else { mask }, None) {
            let width = estimate::add(&l.width, &right.width);
            let plan = estimate::join(&l.plan, &right.plan, r.kind, hash, &width);
            let extra = if hash {
                right
                    .work
                    .saturating_add(l.rows)
                    .saturating_add(right.rows)
                    .saturating_add(l.rows.saturating_mul(right.rows))
            } else {
                l.rows.saturating_mul(right.work)
            };
            out.push(Candidate {
                plan,
                width,
                ordered: false,
                rows: l.rows.saturating_mul(right.rows),
                work: l.work.saturating_add(extra),
            })
        }
    }
    out
}

pub(crate) struct Finish {
    pub filter: bool,
    pub unique: bool,
    pub group: bool,
    pub scalar: bool,
    pub sort: bool,
    pub limit: bool,
    pub cap: Option<u64>,
    pub offset: bool,
}
impl Finish {
    fn apply(&self, c: Candidate) -> Plan {
        let mut p = c.plan;

        if self.filter {
            p = estimate::unary(p, Op::Filter, &c.width, self.unique.then_some(1))
        }
        if self.group {
            p = estimate::unary(p, Op::Group, &c.width, self.scalar.then_some(1))
        }
        if self.sort && (!c.ordered || self.group) {
            p = estimate::unary(p, Op::Sort, &c.width, None)
        }
        if self.limit {
            p = estimate::unary(p, Op::Limit, &c.width, self.cap)
        }
        p
    }
}

// Left-deep subset DP, preserving syntactic order whenever a null-extending
// join is present. Retain all final alternatives for diagnostics.
pub(crate) fn enumerate(rels: &[Relation], mut finish: Finish) -> Result<Vec<Plan>, SqlError> {
    let n = rels.len();
    if n == 0 {
        return Err(SqlError::Unsupported);
    }
    if n > 24 {
        return Err(SqlError::Budget);
    }
    let stop = finish.cap.filter(|_| {
        n == 1
            && !finish.filter
            && !finish.group
            && !finish.offset
            && (!finish.sort || !rels[0].order.is_empty())
    });
    let fixed = rels.iter().any(|r| r.kind != Join::Inner);
    let full = (1usize << n) - 1;
    let mut final_paths = vec![];
    if n <= 8 {
        let mut dp: Vec<Option<Candidate>> = vec![None; full + 1];
        for mask in 1..=full {
            if fixed && mask & (mask + 1) != 0 {
                continue;
            }
            for (i, r) in rels.iter().enumerate() {
                let bit = 1 << i;
                if mask & bit == 0 || fixed && bit * 2 != mask + 1 {
                    continue;
                }
                let prev = mask ^ bit;
                for c in extend(dp[prev].as_ref(), prev, r, stop) {
                    if mask == full {
                        final_paths.push(c)
                    } else if dp[mask]
                        .as_ref()
                        .is_none_or(|old| c.ranking() < old.ranking())
                    {
                        dp[mask] = Some(c)
                    }
                }
            }
        }
    } else {
        let mut mask = 0;
        let mut current = None;
        while mask != full {
            let mut next = vec![];
            for (i, r) in rels.iter().enumerate() {
                if mask & (1 << i) != 0 {
                    continue;
                }
                for c in extend(current.as_ref(), mask, r, None) {
                    next.push((i, c))
                }
                if fixed {
                    break;
                }
            }
            let (i, c) = next
                .into_iter()
                .min_by_key(|(_, c)| c.ranking())
                .ok_or(SqlError::Unsupported)?;
            current = Some(c);
            mask |= 1 << i;
        }
        final_paths.extend(current)
    }
    // A unique equality limits the output of the residual filter even
    // when the optimizer elects to scan the entire table.
    finish.unique = n == 1
        && final_paths.iter().any(|c| {
            matches!(c.plan.op, Op::Read(_, Access::Seek { .. }))
                && c.plan.rows == estimate::number(1)
        });
    final_paths.sort_by_key(|c| (finish.sort && !c.ordered, c.ranking()));
    Ok(final_paths.into_iter().map(|c| finish.apply(c)).collect())
}
