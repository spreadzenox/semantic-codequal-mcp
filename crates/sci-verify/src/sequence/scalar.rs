//! Translate only total straight-line integer SSA. An opaque operator is
//! discharged only after proving the types of *all* operands and its law.
use super::*;
use crate::{
    reduce_witness, CmpOp, Expr, FallbackSolver, Param, ReduceContext, RefinementBackend,
    SatResult, Type, Z3Backend,
};
use sci_ir::Knowledge;

fn expression(f: &FunctionIr, laws: &LawSet, w: &WorldState) -> Option<Expr> {
    let [input] = f.params.as_slice() else {
        return None;
    };
    if f.blocks.len() > 128
        || f.cfg.iter().any(|e| {
            !matches!(
                e.kind,
                FlowKind::Normal | FlowKind::Exception | FlowKind::Return
            )
        })
    {
        return None;
    }
    let mut values = BTreeMap::from([(*input, Expr::var("x", Type::Int))]);
    let mut discharged = BTreeSet::new();
    let mut ret = None;
    let mut budget = 1024;
    let mut sizes = BTreeMap::from([(*input, 1)]);
    for i in instructions(f) {
        let op = i.opcode.as_str();
        let size = 1 + i
            .args
            .iter()
            .map(|arg| sizes.get(arg).copied().unwrap_or(0))
            .sum::<usize>();
        if size > budget {
            return None;
        }
        budget -= size;
        let v = match op {
            "mem.state" | "py.unbound" | "py.pass" => continue,
            "py.literal" => {
                let value = f.values.get(*i.results.first()? as usize)?;
                let Knowledge::Exact(id) = value.expr else {
                    return None;
                };
                let lit = f.expressions.get(id as usize)?.literal.as_ref()?;
                match lit.as_str() {
                    "true" => Expr::Bool(true),
                    "false" => Expr::Bool(false),
                    _ => Expr::Int(lit.replace('_', "").parse::<i64>().ok()?.into()),
                }
            }
            "py.bind_local" => values.get(i.args.first()?)?.clone(),
            "py.return" if ret.is_none() => {
                ret = Some(values.get(i.args.first()?)?.clone());
                continue;
            }
            _ => {
                if !laws.permits(&law::op(op), &BTreeSet::new()) {
                    return None;
                }
                let (_, args) = i.args.split_last()?;
                let operands = args
                    .iter()
                    .map(|a| values.get(a).cloned())
                    .collect::<Option<Vec<_>>>()?;
                discharged.insert(i.id);
                operator(op, &operands)?
            }
        };
        sizes.insert(*i.results.first()?, size);
        values.insert(*i.results.first()?, v);
    }
    if w.opaque_events
        .iter()
        .any(|e| !matches!(e,Memory::Opaque{site,..} if discharged.contains(site)))
    {
        return None;
    }
    ret
}

fn replay(f: &FunctionIr, laws: &LawSet) -> Option<Expr> {
    let w = analyze_world(f);
    let expr = expression(f, laws, &w)?;
    (expression(f, laws, &analyze_world(f))? == expr).then_some(expr)
}

pub(super) fn verify(
    a: &FunctionIr,
    b: &FunctionIr,
    laws: &LawSet,
    opts: &Options,
    deadline: Instant,
    integer: bool,
) -> VerifyOutcome {
    let (Some(left), Some(right)) = (replay(a, laws), replay(b, laws)) else {
        return unknown("unsupported scalar effect or type");
    };
    if left.ty() != right.ty() || !laws.permits(&law::op("py.operator.=="), &BTreeSet::new()) {
        return unknown("unsupported scalar comparison");
    }
    let params = [Param {
        name: "x".into(),
        ty: Type::Int,
    }];
    let formula = Expr::ne(left.clone(), right.clone());
    let z3 = if opts.force_fallback {
        None
    } else {
        Z3Backend::detect(opts.memory_mb)
    };
    let fallback = FallbackSolver::new();
    let backend: &dyn RefinementBackend = match &z3 {
        Some(s) => s,
        None => &fallback,
    };
    let name = backend.backend_id();
    match backend.check_sat(&formula, &params, deadline) {
        SatResult::Unsat if integer => equal(key(a, b, laws), name),
        SatResult::Unsat => match (trace(a), trace(b)) {
            (Some(x), Some(y)) if x == y => equal(key(a, b, laws), "loop-v3/ordered-ssa"),
            _ => unknown("integer proof does not cover untyped input"),
        },
        SatResult::Unknown { missing, timed_out } => VerifyOutcome::Unknown { missing, timed_out },
        SatResult::Sat(model) => {
            let ctx = ReduceContext {
                params: &params,
                domain: &Expr::Bool(true),
                left: &left,
                right: &right,
                left_defined: &Expr::Bool(true),
                right_defined: &Expr::Bool(true),
                guard_constants: &[],
            };
            let counterexample = reduce_witness(&model, &ctx, deadline);
            if counterexample.left.is_null()
                || counterexample.right.is_null()
                || counterexample.left == counterexample.right
            {
                return unknown("counterexample failed replay");
            }
            VerifyOutcome::Different {
                counterexample,
                backend: name.into(),
                conditional: false,
                assumptions: vec![],
                cache_key: key(a, b, laws),
            }
        }
    }
}

fn operator(op: &str, operands: &[Expr]) -> Option<Expr> {
    Some(match operands {
        [a] if op == "py.not_operator" && a.ty() == Type::Bool => Expr::not(a.clone()),
        [a] if op == "py.operator.-" && a.ty() == Type::Int => Expr::neg(a.clone()),
        [a, b] if a.ty() == Type::Int && b.ty() == Type::Int => {
            let (a, b) = (a.clone(), b.clone());
            match op {
                "py.operator.+" => Expr::add(vec![a, b]),
                "py.operator.-" => Expr::sub(a, b),
                "py.operator.*" => Expr::mul(a, b),
                _ => {
                    let cmp = [
                        CmpOp::Lt,
                        CmpOp::Le,
                        CmpOp::Gt,
                        CmpOp::Ge,
                        CmpOp::Eq,
                        CmpOp::Ne,
                    ]
                    .into_iter()
                    .find(|c| Some(c.as_str()) == op.strip_prefix("py.operator."))?;
                    Expr::cmp(cmp, a, b)
                }
            }
        }
        _ => return None,
    })
}

// Translate one binder under the explicit integer-sequence contract.
// Nested filters keep that binder. No second map is admitted here.
fn term(l: &Lift, id: u32, budget: &mut usize) -> Option<Expr> {
    *budget = budget.checked_sub(1)?;
    match l.arena.nodes.get(id as usize)? {
        TermNode::Bound { index: 0, ty } if !ty.open && ty.atoms == ["builtins.int"] => {
            Some(Expr::var("x", Type::Int))
        }
        TermNode::Literal { value, .. } => Some(Expr::Int(value.parse::<i64>().ok()?.into())),
        TermNode::PureOp { opcode, args, .. } => {
            let operands = args
                .iter()
                .map(|&id| term(l, id, budget))
                .collect::<Option<Vec<_>>>()?;
            operator(opcode, &operands)
        }
        _ => None,
    }
}

pub(super) fn same_steps(a: &Lift, b: &Lift, deadline: Instant) -> bool {
    let (mut x, mut y) = (&a.term, &b.term);
    let params = [Param {
        name: "x".into(),
        ty: Type::Int,
    }];
    let mut mapped = false;
    loop {
        match (x, y) {
            (Seq::Input(_), Seq::Input(_)) => return true,
            (Seq::FoldAdd(_, s), Seq::FoldAdd(_, t))
            | (Seq::Any(s), Seq::Any(t))
            | (Seq::All(s), Seq::All(t)) => {
                (x, y) = (s, t);
            }
            (Seq::Filter(i, s), Seq::Filter(j, t)) | (Seq::Map(i, s), Seq::Map(j, t)) => {
                if matches!(x, Seq::Map(..)) {
                    if mapped {
                        return false;
                    }
                    mapped = true;
                }
                let (Some(lhs), Some(rhs)) = (term(a, *i, &mut 128), term(b, *j, &mut 128)) else {
                    return false;
                };
                if lhs.ty() != rhs.ty()
                    || FallbackSolver::new().check_sat(&Expr::ne(lhs, rhs), &params, deadline)
                        != SatResult::Unsat
                {
                    return false;
                }
                (x, y) = (s, t);
            }
            _ => return false,
        }
    }
}

// Before simplification, number operations by evaluation order. Only
// nonescaping local copies are transparent. This preserves even the order
// of possibly failing operations and all floating-point rounding points.
#[derive(PartialEq)]
struct Step<'a> {
    opcode: &'a str,
    operands: Vec<usize>,
    literal: Option<&'a str>,
}

fn trace(f: &FunctionIr) -> Option<Vec<Step<'_>>> {
    let mut values = BTreeMap::from([(f.params[0], 0)]);
    let mut steps = Vec::new();
    for i in instructions(f) {
        let opcode = i.opcode.as_str();
        let mut literal = None;
        let args = match opcode {
            "mem.state" | "py.unbound" | "py.pass" => continue,
            "py.literal" => {
                let Knowledge::Exact(id) = f.values.get(*i.results.first()? as usize)?.expr else {
                    return None;
                };
                literal = Some(f.expressions.get(id as usize)?.literal.as_deref()?);
                &i.args[..]
            }
            "py.bind_local" => {
                values.insert(*i.results.first()?, *values.get(i.args.first()?)?);
                continue;
            }
            "py.return" => &i.args[..],
            _ => i.args.split_last()?.1,
        };
        let operands = args
            .iter()
            .map(|arg| values.get(arg).copied())
            .collect::<Option<Vec<_>>>()?;
        steps.push(Step {
            opcode,
            operands,
            literal,
        });
        if let Some(v) = i.results.first() {
            values.insert(*v, steps.len());
        }
    }
    Some(steps)
}
