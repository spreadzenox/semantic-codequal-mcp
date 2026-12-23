//! Deterministic counterexample reduction with a 16-attempt budget.

use crate::expr::{Expr, Type, Val};
use crate::smt::Param;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

pub const REDUCE_ATTEMPTS: usize = 16;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Counterexample {
    pub inputs: BTreeMap<String, serde_json::Value>,
    pub left: serde_json::Value,
    pub right: serde_json::Value,
    pub reduced: bool,
    pub minimal_proved: bool,
}

pub struct ReduceContext<'a> {
    pub params: &'a [Param],
    pub domain: &'a Expr,
    pub left: &'a Expr,
    pub right: &'a Expr,
    pub left_defined: &'a Expr,
    pub right_defined: &'a Expr,
    pub guard_constants: &'a [i128],
}

impl ReduceContext<'_> {
    pub fn divergent(&self, env: &BTreeMap<String, Val>) -> Option<(Option<Val>, Option<Val>)> {
        let domain_ok = matches!(self.domain.eval(env), Some(Val::Bool(true)));
        if !domain_ok {
            return None;
        }
        let left_defined = matches!(self.left_defined.eval(env), Some(Val::Bool(true)))
            && self.left.eval(env).is_some();
        let right_defined = matches!(self.right_defined.eval(env), Some(Val::Bool(true)))
            && self.right.eval(env).is_some();
        let left_value = if left_defined {
            self.left.eval(env)
        } else {
            None
        };
        let right_value = if right_defined {
            self.right.eval(env)
        } else {
            None
        };
        match (left_defined, right_defined) {
            (false, false) => None,
            (true, false) => Some((left_value, None)),
            (false, true) => Some((None, right_value)),
            (true, true) => {
                if left_value == right_value {
                    None
                } else {
                    Some((left_value, right_value))
                }
            }
        }
    }
}

fn int_candidates(initial: i128, constants: &[i128]) -> Vec<i128> {
    let mut seen = BTreeSet::new();
    let mut ordered = Vec::new();
    let mut push = |value: i128| {
        if seen.insert(value) {
            ordered.push(value);
        }
    };
    push(0);
    push(1);
    push(-1);
    let mut sorted = constants.to_vec();
    sorted.sort_by_key(|value| (value.unsigned_abs(), *value));
    for constant in sorted {
        push(constant);
        push(constant.saturating_sub(1));
        push(constant.saturating_add(1));
    }
    // Magnitude halving sequence towards zero.
    let mut current = initial;
    while current != 0 {
        current /= 2;
        push(current);
        push(-current);
    }
    push(initial);
    ordered
}

fn default_env(params: &[Param], source: &BTreeMap<String, Val>) -> BTreeMap<String, Val> {
    let mut env = BTreeMap::new();
    for param in params {
        let value = source.get(&param.name).copied().unwrap_or(match param.ty {
            Type::Int => Val::Int(0),
            Type::Bool => Val::Bool(false),
        });
        env.insert(param.name.clone(), value);
    }
    env
}

fn witness(
    ctx: &ReduceContext<'_>,
    env: &BTreeMap<String, Val>,
    reduced: bool,
    minimal_proved: bool,
) -> Counterexample {
    let (left, right) = ctx.divergent(env).unwrap_or((None, None));
    let inputs = ctx
        .params
        .iter()
        .map(|param| {
            let value = env.get(&param.name).copied().unwrap_or(match param.ty {
                Type::Int => Val::Int(0),
                Type::Bool => Val::Bool(false),
            });
            (param.name.clone(), value.to_json())
        })
        .collect();
    Counterexample {
        inputs,
        left: left.map(Val::to_json).unwrap_or(serde_json::Value::Null),
        right: right.map(Val::to_json).unwrap_or(serde_json::Value::Null),
        reduced,
        minimal_proved,
    }
}

/// Reduce an initial divergent model. Candidates are tried in the documented
/// order within at most 16 evaluations and the remaining wall-clock budget.
pub fn reduce_witness(
    initial: &BTreeMap<String, Val>,
    ctx: &ReduceContext<'_>,
    deadline: Instant,
) -> Counterexample {
    let mut current = default_env(ctx.params, initial);
    let initial_valid = ctx.divergent(&current).is_some();
    if !initial_valid || ctx.params.is_empty() {
        return witness(ctx, &current, false, ctx.params.is_empty());
    }
    let mut attempts = 0usize;
    let mut reduced = false;
    let single = ctx.params.len() == 1;
    let mut tested: BTreeSet<i128> = BTreeSet::new();
    for param in ctx.params {
        if attempts >= REDUCE_ATTEMPTS || Instant::now() >= deadline {
            break;
        }
        let initial_value = current.get(&param.name).copied().unwrap_or(match param.ty {
            Type::Int => Val::Int(0),
            Type::Bool => Val::Bool(false),
        });
        match param.ty {
            Type::Bool => {
                let candidates = [false, true];
                for candidate in candidates {
                    if attempts >= REDUCE_ATTEMPTS || Instant::now() >= deadline {
                        break;
                    }
                    let candidate_val = Val::Bool(candidate);
                    if candidate_val == initial_value && tested.contains(&0) {
                        continue;
                    }
                    attempts += 1;
                    let mut candidate_env = current.clone();
                    candidate_env.insert(param.name.clone(), candidate_val);
                    if ctx.divergent(&candidate_env).is_some() {
                        current = candidate_env;
                        reduced = true;
                        break;
                    }
                }
            }
            Type::Int => {
                let Val::Int(start) = initial_value else {
                    continue;
                };
                let candidates = int_candidates(start, ctx.guard_constants);
                let mut best_abs = start.unsigned_abs();
                for candidate in candidates {
                    if attempts >= REDUCE_ATTEMPTS || Instant::now() >= deadline {
                        break;
                    }
                    if !single {
                        let mut candidate_env = current.clone();
                        candidate_env.insert(param.name.clone(), Val::Int(candidate));
                        attempts += 1;
                        if ctx.divergent(&candidate_env).is_some() {
                            current = candidate_env;
                            reduced = true;
                            break;
                        }
                        continue;
                    }
                    if candidate.unsigned_abs() > best_abs {
                        continue;
                    }
                    let mut candidate_env = current.clone();
                    candidate_env.insert(param.name.clone(), Val::Int(candidate));
                    attempts += 1;
                    tested.insert(candidate);
                    if ctx.divergent(&candidate_env).is_some() {
                        if candidate.unsigned_abs() <= best_abs {
                            best_abs = candidate.unsigned_abs();
                            current = candidate_env;
                        }
                        reduced = true;
                    }
                }
            }
        }
    }
    let mut minimal_proved = false;
    if single {
        let param = &ctx.params[0];
        if param.ty == Type::Bool {
            minimal_proved = true;
        } else if let Some(Val::Int(value)) = current.get(&param.name).copied() {
            if value.abs() <= 1 {
                minimal_proved = true;
            } else {
                let mut all_smaller_tested = true;
                let mut smaller_best: Option<i128> = None;
                for candidate in (-(value.abs() - 1))..=(value.abs() - 1) {
                    if tested.contains(&candidate) {
                        continue;
                    }
                    if attempts >= REDUCE_ATTEMPTS || Instant::now() >= deadline {
                        all_smaller_tested = false;
                        break;
                    }
                    attempts += 1;
                    tested.insert(candidate);
                    let mut candidate_env = current.clone();
                    candidate_env.insert(param.name.clone(), Val::Int(candidate));
                    if ctx.divergent(&candidate_env).is_some() {
                        let better = smaller_best.is_none_or(|best: i128| {
                            (candidate.unsigned_abs(), candidate) < (best.unsigned_abs(), best)
                        });
                        if better {
                            smaller_best = Some(candidate);
                        }
                    }
                }
                if let Some(best) = smaller_best {
                    current.insert(param.name.clone(), Val::Int(best));
                    reduced = true;
                    minimal_proved = best.abs() <= 1;
                } else {
                    minimal_proved = all_smaller_tested;
                }
            }
        }
    }
    if !reduced && initial_valid {
        // The initial model is still a valid witness; keep the reduced false
        // flag only when no candidate (including the original) was accepted.
        reduced = false;
    }
    witness(ctx, &current, reduced, minimal_proved)
}
