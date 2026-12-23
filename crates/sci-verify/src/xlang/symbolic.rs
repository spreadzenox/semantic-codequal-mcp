//! Symbolic interpretation: exact model plus side-conditions and law demands,
//! with single-loop summarization into `Fold` / `List` shapes.

use super::*;

/// `init + Σ term(e)` over the elements `e` of sequence parameter `seq`.
#[derive(Clone, Debug)]
pub(super) struct FoldRet {
    pub seq: usize,
    pub init: Expr,
    pub term: Expr,
}

/// `[elem(e) for e in seq if pred(e)]`.
#[derive(Clone, Debug)]
pub(super) struct ListRet {
    pub seq: usize,
    pub pred: Expr,
    pub elem: Expr,
}

#[derive(Clone, Debug)]
pub(super) enum Ret {
    Scalar(Expr, Sort),
    Fold(FoldRet),
    List(ListRet),
}

pub(super) struct Model {
    pub ret: Ret,
    pub demands: BTreeSet<Demand>,
    /// Reasons the exact model does not describe a native operation.
    pub inexact: Vec<String>,
}

/// How a loop visits its sequence parameter.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Src {
    /// `for x in xs`.
    Each(usize),
    /// `for i in range(len(xs))` / `for i in 0..xs.len()`.
    Range(usize),
    /// `for (i = 0; i < len(xs); i++)`.
    Ind(usize),
}

impl Src {
    fn seq(&self) -> usize {
        match self {
            Self::Each(k) | Self::Range(k) | Self::Ind(k) => *k,
        }
    }
}

/// Abstract value of one IR value.
#[derive(Clone, Debug)]
enum SVal {
    S(Sym),
    /// Sequence parameter `k` (never mutated: no operation writes it).
    Seq(usize),
    Len(usize),
    RangeLen(usize),
    Iter(Src),
    Next(Src),
    Has(Src),
    /// Current loop index into sequence `k`: only usable as `xs[i]`.
    Index(usize),
    /// `i + 1` of the current loop index.
    IndNext(usize),
    /// Integer accumulator slot of the current loop plus its delta so far.
    Acc(usize, Option<Sym>),
    /// Final value of a summarized fold.
    Final(usize),
    /// List object (heap id) and, for Go slices, its version.
    List(usize, u32),
    ListLen(usize),
    /// JavaScript `a / b` awaiting `Math.floor` / `Math.trunc` / `| 0`.
    Ratio(Sym, Sym),
    Global,
    Builtin(Builtin),
    /// Bound `append` / `push` of list `id`.
    Push(usize),
    Zero,
}

#[derive(Clone, Default)]
struct Env {
    vals: BTreeMap<ValueId, SVal>,
    /// Insertions of the current iteration, per list.
    appends: BTreeMap<usize, Vec<Sym>>,
    /// Current version of each Go slice.
    versions: BTreeMap<usize, u32>,
}

struct Fold {
    seq: usize,
    init: Sym,
    term: Expr,
    range: Interval,
}

struct ListInfo {
    /// Go slice: `append` returns the extended slice.
    functional: bool,
    before_loop: bool,
    /// `(seq, pred, elem, elem range)` once the loop is summarized.
    summary: Option<(usize, Expr, Expr, Interval)>,
}

struct Pending {
    slot: usize,
    op: Bin,
    prior: Interval,
    t: Interval,
}

struct Loop {
    zero_init: BTreeSet<usize>,
    candidate: Option<usize>,
}

enum Slot {
    Inv(Option<SVal>),
    Int(Sym),
    List(usize),
    Iter(Src),
    Opaque,
}

enum Returned {
    Scalar(Sym),
    Fold(usize),
    List(usize),
    Count(usize),
}

type BodyPath = (Vec<Expr>, u32, Env);

struct Symbolic<'a> {
    cfg: Cfg<'a>,
    bounds: &'a [Interval],
    max_len: Option<u64>,
    demands: BTreeSet<Demand>,
    inexact: Vec<String>,
    paths: Vec<(Expr, Returned)>,
    looped: bool,
    in_body: bool,
    lp: Option<Loop>,
    folds: Vec<Fold>,
    lists: Vec<ListInfo>,
    pending: Vec<Pending>,
    /// Remainders observed only through `== 0` / `!= 0` (divisibility).
    zero_tests: BTreeSet<ValueId>,
}

fn bool_expr(expr: Expr) -> Sym {
    Sym {
        expr,
        sort: Sort::Bool,
        range: None,
    }
}

fn int_sym(expr: Expr, range: Interval) -> Sym {
    Sym {
        expr,
        sort: Sort::Int,
        range,
    }
}

/// Narrow the interval of every value that is exactly variable `v` when the
/// path takes (`taken`) or refutes a comparison of `v` with a constant.
/// Returns `false` when the narrowed interval is empty: no input of the
/// contract domain reaches that path.
fn refine(env: &mut Env, test: &Expr, taken: bool) -> bool {
    let (op, name, c, taken) = match test {
        Expr::Bool(value) => return *value == taken,
        Expr::Not(inner) => return refine(env, inner, !taken),
        // Every conjunct holds on the taken side of `a && b`, every
        // disjunct fails on the refuted side of `a || b`.
        Expr::And(parts) if taken => return parts.iter().all(|p| refine(env, p, true)),
        Expr::Or(parts) if !taken => return parts.iter().all(|p| refine(env, p, false)),
        Expr::Cmp(op, a, b) => match (a.as_ref(), b.as_ref()) {
            (Expr::Var(n, Type::Int), Expr::Int(c)) => (*op, n.clone(), *c, taken),
            (Expr::Int(c), Expr::Var(n, Type::Int)) => (op.flip(), n.clone(), *c, taken),
            _ => return true,
        },
        _ => return true,
    };
    let op = if taken { op } else { op.invert() };
    let mut feasible = true;
    for value in env.vals.values_mut() {
        let SVal::S(sym) = value else {
            continue;
        };
        if !matches!(&sym.expr, Expr::Var(n, _) if *n == name) {
            continue;
        }
        let Some((lo, hi)) = sym.range else {
            continue;
        };
        let (lo, hi) = match op {
            CmpOp::Lt => (lo, hi.min(c.saturating_sub(1))),
            CmpOp::Le => (lo, hi.min(c)),
            CmpOp::Gt => (lo.max(c.saturating_add(1)), hi),
            CmpOp::Ge => (lo.max(c), hi),
            CmpOp::Eq => (lo.max(c), hi.min(c)),
            CmpOp::Ne if lo == c && hi == c => (1, 0),
            CmpOp::Ne => (lo, hi),
        };
        feasible &= lo <= hi;
        sym.range = Some((lo, hi));
    }
    feasible
}

const COMMON: [&str; 4] = [
    "iterable-unmutated",
    "single-pass",
    "exceptions-propagate",
    "no-suspension",
];

fn local(cell: &'static str, extra: &[&str]) -> Demand {
    Demand {
        family: cell,
        proved: COMMON
            .iter()
            .chain(extra)
            .map(|s| (*s).to_owned())
            .collect(),
        local: Some(cell),
    }
}

impl Symbolic<'_> {
    fn sem(&self) -> Sem {
        self.cfg.side.sem
    }

    fn get(env: &Env, value: ValueId) -> Result<SVal, String> {
        env.vals
            .get(&value)
            .cloned()
            .ok_or_else(|| "value outside the common fragment".to_owned())
    }

    fn int(env: &Env, value: ValueId) -> Result<Sym, String> {
        match Self::get(env, value)? {
            SVal::S(sym) if sym.sort == Sort::Int => Ok(sym),
            _ => Err("integer operand outside the common fragment".into()),
        }
    }

    fn literal(&self, value: ValueId) -> Result<Option<SVal>, String> {
        let text = self
            .cfg
            .literals
            .get(&value)
            .ok_or("literal without exact expression")?;
        match text.as_str() {
            "True" | "true" => return Ok(Some(SVal::S(bool_expr(Expr::Bool(true))))),
            "False" | "false" => return Ok(Some(SVal::S(bool_expr(Expr::Bool(false))))),
            _ => {}
        }
        // Strings, floats, null-like literals: no value in the fragment.
        Ok(parse_int(text, self.sem()).map(|v| SVal::S(int_sym(Expr::Int(v), Some((v, v))))))
    }

    fn element(&self, k: usize) -> Sym {
        int_sym(Expr::Var(format!("e{k}"), Type::Int), self.bounds[k])
    }

    fn elem_of(&self, src: &Src) -> Result<SVal, String> {
        match src {
            Src::Each(k) => Ok(SVal::S(self.element(*k))),
            Src::Range(k) => Ok(SVal::Index(*k)),
            Src::Ind(_) => Err("indexed loop has no iterator element".into()),
        }
    }

    fn header_only(&self) -> Result<(), String> {
        if self.lp.is_some() && !self.in_body {
            Ok(())
        } else {
            Err("iteration protocol outside a loop header".into())
        }
    }

    fn append(&mut self, env: &mut Env, id: usize, value: Sym) -> Result<(), String> {
        if !self.in_body || !self.lists[id].before_loop {
            return Err("insertion outside a single-pass loop body".into());
        }
        if value.sort != Sort::Int {
            return Err("non-integer element".into());
        }
        env.appends.entry(id).or_default().push(value);
        Ok(())
    }

    fn new_list(&mut self, env: &mut Env) -> Result<SVal, String> {
        if self.in_body {
            return Err("fresh list inside the loop body".into());
        }
        let id = self.lists.len();
        self.lists.push(ListInfo {
            functional: self.cfg.side.language == Language::Go,
            before_loop: !self.looped,
            summary: None,
        });
        env.versions.insert(id, 0);
        Ok(SVal::List(id, 0))
    }

    fn typed_zero(&mut self, value: ValueId, env: &mut Env) -> Result<SVal, String> {
        match self.cfg.side.declared.get(&value).map(String::as_str) {
            Some("int" | "int64") => Ok(SVal::S(int_sym(Expr::Int(0), Some((0, 0))))),
            Some("[]int" | "[]int64") => self.new_list(env),
            _ => Err("zero value outside the common fragment".into()),
        }
    }

    fn neg(&mut self, x: Sym) -> Sym {
        let sem = self.sem();
        let range = negate(x.range);
        let zero = Some((0, 0));
        if !exact(sem, Bin::Sub, zero, x.range, range) {
            self.inexact
                .push(format!("{} negation may overflow", sem_name(sem)));
        }
        self.demands.insert(Demand::pair(
            "entiers/op/neg",
            obligations(Bin::Sub, zero, x.range, range),
        ));
        int_sym(Expr::neg(x.expr), range)
    }

    fn abs(&mut self, x: Sym) -> Result<SVal, String> {
        if x.sort != Sort::Int {
            return Err("abs of a non-integer".into());
        }
        let negated = self.neg(x.clone());
        let range = match x.range {
            Some((lo, hi)) if lo >= 0 => Some((lo, hi)),
            Some((_, hi)) if hi <= 0 => negated.range,
            Some((lo, hi)) => lo.checked_neg().map(|n| (0, n.max(hi))),
            None => None,
        };
        let test = Expr::cmp(CmpOp::Ge, x.expr.clone(), Expr::Int(0));
        Ok(SVal::S(int_sym(
            Expr::ite(test, x.expr, negated.expr),
            range,
        )))
    }

    fn js_quotient(&mut self, a: Sym, b: Sym, int32: bool) -> Result<SVal, String> {
        if a.sort != Sort::Int || b.sort != Sort::Int {
            return Err("quotient of non-integers".into());
        }
        let r = interval(Bin::Quot, a.range, b.range);
        if !js_quotient_exact(a.range, b.range, int32) {
            self.inexact.push(
                "javascript quotient is not provably exact (needs 0 <= a <= 2^52, 1 <= b <= 2^52)"
                    .into(),
            );
        }
        self.demands.insert(Demand::pair(
            "division/op/quot",
            obligations(Bin::Quot, a.range, b.range, r),
        ));
        Ok(SVal::S(int_sym(
            Expr::Div(Box::new(a.expr), Box::new(b.expr)),
            r,
        )))
    }

    /// `a % b` observed only through `== 0` / `!= 0`. For integers `a`,
    /// `b != 0`, floor modulo (Python), truncated remainder (Go, Rust,
    /// JavaScript `%`) and the remainder of `|a| % |b|` are all zero exactly
    /// when `b` divides `a`, so every profile agrees on the test whatever the
    /// signs, provided each native `%` is exact: a nonzero divisor, operands
    /// in the native range, and no `int64::MIN % -1` (a Rust panic). Modelled
    /// as the floor `Mod`, which is zero under the same condition. The
    /// authorizations are each side's own `division/op/rem` cell on the
    /// actual operands and the cross-profile cell on `|a| % |b|`.
    fn rem_zero_test(&mut self, a: Sym, b: Sym) -> SVal {
        let sem = self.sem();
        let nonzero = b.range.is_some_and(|(lo, hi)| lo > 0 || hi < 0);
        let min_by_minus_one = sem.int64()
            && a.range.is_none_or(|(lo, _)| lo <= I64.0)
            && b.range.is_none_or(|(lo, hi)| lo <= -1 && -1 <= hi);
        if !(nonzero
            && native_range(sem, a.range)
            && native_range(sem, b.range)
            && !min_by_minus_one)
        {
            self.inexact.push(format!(
                "{} remainder of a divisibility test is not exact here",
                sem_name(sem)
            ));
        }
        let magnitude = |r: Interval| -> Interval {
            let (lo, hi) = r?;
            let low = if lo <= 0 && 0 <= hi {
                0
            } else {
                lo.checked_abs()?.min(hi.checked_abs()?)
            };
            Some((low, lo.checked_abs()?.max(hi.checked_abs()?)))
        };
        let (abs_a, abs_b) = (magnitude(a.range), magnitude(b.range));
        let abs_r = interval(Bin::Rem, abs_a, abs_b);
        let range = abs_r.map(|(_, m)| (-m, m));
        self.demands.insert(Demand {
            family: "division/op/rem",
            proved: obligations(Bin::Rem, a.range, b.range, range),
            local: Some("division/op/rem"),
        });
        self.demands.insert(Demand::pair(
            "division/op/rem",
            obligations(Bin::Rem, abs_a, abs_b, abs_r),
        ));
        SVal::S(int_sym(
            Expr::Mod(Box::new(a.expr), Box::new(b.expr)),
            range,
        ))
    }

    fn accumulate(
        &mut self,
        slot: usize,
        delta: Option<Sym>,
        op: Bin,
        t: Sym,
    ) -> Result<SVal, String> {
        if !self.in_body {
            return Err("accumulator update outside the loop body".into());
        }
        if t.sort != Sort::Int {
            return Err("accumulating a non-integer".into());
        }
        let prior = delta.as_ref().map_or(Some((0, 0)), |d| d.range);
        self.pending.push(Pending {
            slot,
            op,
            prior,
            t: t.range,
        });
        let next = match (delta, op) {
            (None, Bin::Add) => t,
            (None, _) => int_sym(Expr::neg(t.expr), negate(t.range)),
            (Some(d), Bin::Add) => int_sym(
                Expr::add(vec![d.expr, t.expr]),
                interval(Bin::Add, d.range, t.range),
            ),
            (Some(d), _) => int_sym(
                Expr::sub(d.expr, t.expr),
                interval(Bin::Sub, d.range, t.range),
            ),
        };
        Ok(SVal::Acc(slot, Some(next)))
    }

    fn scalar_binary(&mut self, op: Bin, x: Sym, y: Sym) -> Result<SVal, String> {
        let sem = self.sem();
        if let (Bin::Cmp(c @ (CmpOp::Eq | CmpOp::Ne)), Sort::Bool, Sort::Bool) =
            (op, x.sort, y.sort)
        {
            self.demands
                .insert(Demand::pair("egalite/op/self_eq", BTreeSet::new()));
            return Ok(SVal::S(bool_expr(Expr::cmp(c, x.expr, y.expr))));
        }
        if x.sort != Sort::Int || y.sort != Sort::Int {
            return Err("arithmetic or ordering on non-integers".into());
        }
        if matches!(op, Bin::Slash | Bin::BitOr) {
            return Err("IEEE-754 division or bitwise operation has no exact integer model".into());
        }
        let range = interval(op, x.range, y.range);
        if !exact(sem, op, x.range, y.range, range) {
            self.inexact
                .push(format!("{} {:?} is not exact here", sem_name(sem), op));
        }
        let proved = obligations(op, x.range, y.range, range);
        for family in families(op) {
            self.demands.insert(Demand::pair(family, proved.clone()));
        }
        Ok(SVal::S(match op {
            Bin::Add => int_sym(Expr::add(vec![x.expr, y.expr]), range),
            Bin::Sub => int_sym(Expr::sub(x.expr, y.expr), range),
            Bin::Mul => int_sym(Expr::mul(x.expr, y.expr), range),
            Bin::Quot => int_sym(Expr::Div(Box::new(x.expr), Box::new(y.expr)), range),
            Bin::Rem => int_sym(Expr::Mod(Box::new(x.expr), Box::new(y.expr)), range),
            Bin::Cmp(c) => bool_expr(Expr::cmp(c, x.expr, y.expr)),
            Bin::Slash | Bin::BitOr => unreachable!("rejected above"),
        }))
    }

    fn binary(&mut self, op: Bin, x: SVal, y: SVal) -> Result<SVal, String> {
        let is_one = |s: &Sym| s.expr == Expr::Int(1);
        match (op, x, y) {
            (Bin::Cmp(CmpOp::Lt), SVal::Acc(slot, None), SVal::Len(k))
            | (Bin::Cmp(CmpOp::Gt), SVal::Len(k), SVal::Acc(slot, None)) => {
                self.header_only()?;
                let lp = self.lp.as_mut().expect("checked");
                if !lp.zero_init.contains(&slot) || lp.candidate.is_some_and(|c| c != slot) {
                    return Err("loop index does not start at exactly 0".into());
                }
                lp.candidate = Some(slot);
                Ok(SVal::Has(Src::Ind(k)))
            }
            (Bin::Cmp(CmpOp::Lt), SVal::Index(i), SVal::Len(k))
            | (Bin::Cmp(CmpOp::Gt), SVal::Len(k), SVal::Index(i))
                if i == k =>
            {
                self.header_only()?;
                Ok(SVal::Has(Src::Ind(k)))
            }
            (Bin::Add, SVal::Acc(slot, d), SVal::S(t))
            | (Bin::Add, SVal::S(t), SVal::Acc(slot, d)) => self.accumulate(slot, d, Bin::Add, t),
            (Bin::Sub, SVal::Acc(slot, d), SVal::S(t)) => self.accumulate(slot, d, Bin::Sub, t),
            (Bin::Add, SVal::Index(k), SVal::S(one)) | (Bin::Add, SVal::S(one), SVal::Index(k))
                if is_one(&one) && self.in_body =>
            {
                Ok(SVal::IndNext(k))
            }
            (Bin::Slash, SVal::S(a), SVal::S(b)) if a.sort == Sort::Int && b.sort == Sort::Int => {
                Ok(SVal::Ratio(a, b))
            }
            (Bin::BitOr, SVal::Ratio(a, b), SVal::S(zero)) if zero.expr == Expr::Int(0) => {
                self.js_quotient(a, b, true)
            }
            (op, SVal::S(x), SVal::S(y)) => self.scalar_binary(op, x, y),
            _ => Err("operation outside the common fragment".into()),
        }
    }

    fn call(
        &mut self,
        callee: SVal,
        args: Vec<SVal>,
        env: &mut Env,
    ) -> Result<Option<SVal>, String> {
        let python = self.cfg.side.language == Language::Python;
        Ok(Some(match (callee, args.as_slice()) {
            (SVal::Builtin(Builtin::Len), [SVal::Seq(k)]) => {
                self.demands
                    .insert(local("loop-v3/op/py.call/builtins.len", &[]));
                SVal::Len(*k)
            }
            (SVal::Builtin(Builtin::Len), [SVal::List(id, _)]) => {
                self.demands
                    .insert(local("loop-v3/op/py.call/builtins.len", &[]));
                SVal::ListLen(*id)
            }
            (SVal::Builtin(Builtin::Range), [SVal::Len(k)]) => SVal::RangeLen(*k),
            (SVal::Builtin(Builtin::Range), [SVal::S(zero), SVal::Len(k)])
                if zero.expr == Expr::Int(0) =>
            {
                SVal::RangeLen(*k)
            }
            (SVal::Builtin(Builtin::Abs), [SVal::S(x)]) if python => {
                self.demands
                    .insert(local("loop-v3/op/py.call/builtins.abs", &[]));
                self.abs(x.clone())?
            }
            (SVal::Builtin(Builtin::MathAbs), [SVal::S(x)]) => self.abs(x.clone())?,
            (SVal::Builtin(Builtin::MathFloor | Builtin::MathTrunc), [SVal::Ratio(a, b)]) => {
                self.js_quotient(a.clone(), b.clone(), false)?
            }
            (SVal::Push(id), [SVal::S(x)]) => {
                self.append(env, id, x.clone())?;
                return Ok(None);
            }
            _ => return Err("call outside the common fragment".into()),
        }))
    }

    fn step(
        &mut self,
        inst: &Instruction,
        incoming: Option<u32>,
        env: &mut Env,
    ) -> Result<(), String> {
        let side = self.cfg.side;
        let kind = side.kind(inst);
        if matches!(
            kind,
            Kind::Copy | Kind::Literal | Kind::BoolLiteral(_) | Kind::Unary(_) | Kind::Binary(_)
        ) && !scalar_effects(inst)
        {
            return Err(format!("{} mutates or allocates", inst.opcode));
        }
        let first = inst.results.first().copied();
        let result = || first.ok_or_else(|| "operation without result".to_owned());
        let args = value_args(inst);
        let arg = |i: usize| {
            inst.args
                .get(i)
                .copied()
                .ok_or("missing operand".to_owned())
        };
        let value = match kind {
            Kind::Nop | Kind::Branch | Kind::Return => return Ok(()),
            Kind::Unsupported(op) => return Err(format!("unsupported operation {op}")),
            Kind::Copy => match Self::get(env, arg(0)?)? {
                SVal::Zero => self.typed_zero(result()?, env)?,
                value => value,
            },
            Kind::Zero => SVal::Zero,
            Kind::Literal => match self.literal(result()?)? {
                Some(value) => value,
                None => return Ok(()),
            },
            Kind::BoolLiteral(flag) => SVal::S(bool_expr(Expr::Bool(flag))),
            Kind::Phi => {
                let edge = incoming.ok_or("phi in entry block")?;
                let input = inst
                    .phi_inputs
                    .iter()
                    .find(|p| p.cfg_edge == edge)
                    .ok_or("phi without input for the taken edge")?;
                // Memory-state phis carry no value: leave them undefined, so
                // any use of one is refused by `get`.
                match env.vals.get(&input.value) {
                    Some(value) => value.clone(),
                    None => return Ok(()),
                }
            }
            Kind::Unary(op) => {
                let [x] = args else {
                    return Err("malformed unary operation".into());
                };
                match (op, Self::get(env, *x)?) {
                    (Un::Truth, SVal::S(x)) if x.sort == Sort::Bool => SVal::S(x),
                    (Un::Truth, SVal::Has(src)) => SVal::Has(src),
                    (Un::Not, SVal::S(x)) if x.sort == Sort::Bool => {
                        SVal::S(bool_expr(Expr::not(x.expr)))
                    }
                    (Un::Neg, SVal::S(x)) if x.sort == Sort::Int => SVal::S(self.neg(x)),
                    _ => return Err("truth or negation outside int/bool".into()),
                }
            }
            Kind::Binary(op) => {
                let [a, b] = args else {
                    return Err("malformed binary operation".into());
                };
                let (x, y) = (Self::get(env, *a)?, Self::get(env, *b)?);
                match (op, x, y) {
                    (Bin::Rem, SVal::S(x), SVal::S(y))
                        if x.sort == Sort::Int
                            && y.sort == Sort::Int
                            && first.is_some_and(|r| self.zero_tests.contains(&r)) =>
                    {
                        self.rem_zero_test(x, y)
                    }
                    (op, x, y) => self.binary(op, x, y)?,
                }
            }
            Kind::IterStart => {
                if self.in_body || self.looped {
                    return Err("nested or repeated iteration".into());
                }
                match Self::get(env, arg(0)?)? {
                    SVal::Seq(k) => SVal::Iter(Src::Each(k)),
                    SVal::RangeLen(k) => SVal::Iter(Src::Range(k)),
                    _ => return Err("iteration over a value outside the fragment".into()),
                }
            }
            Kind::View => match Self::get(env, arg(0)?)? {
                SVal::Seq(k) => SVal::Seq(k),
                _ => return Err("borrowed view of a non-sequence".into()),
            },
            Kind::IterNext => {
                self.header_only()?;
                let SVal::Iter(src) = Self::get(env, arg(0)?)? else {
                    return Err("next() of a non-iterator".into());
                };
                match side.language {
                    Language::Python => {
                        let [has, elem, _] = inst.results.as_slice() else {
                            return Err("malformed py.iter.next".into());
                        };
                        let element = self.elem_of(&src)?;
                        env.vals.insert(*has, SVal::Has(src));
                        env.vals.insert(*elem, element);
                        return Ok(());
                    }
                    Language::Rust => {
                        let [it, has, elem, _] = inst.results.as_slice() else {
                            return Err("malformed rs.iter.next".into());
                        };
                        let element = self.elem_of(&src)?;
                        env.vals.insert(*it, SVal::Iter(src.clone()));
                        env.vals.insert(*has, SVal::Has(src));
                        env.vals.insert(*elem, element);
                        return Ok(());
                    }
                    _ => SVal::Next(src),
                }
            }
            Kind::IterAvailable => match Self::get(env, arg(0)?)? {
                SVal::Next(src) => SVal::Has(src),
                _ => return Err("malformed iteration test".into()),
            },
            Kind::IterValue => match Self::get(env, arg(0)?)? {
                SVal::Next(src) => self.elem_of(&src)?,
                _ => return Err("malformed iteration value".into()),
            },
            Kind::IterKey => match Self::get(env, arg(0)?)? {
                SVal::Next(Src::Each(k)) => SVal::Index(k),
                _ => return Err("malformed iteration key".into()),
            },
            Kind::Index => match (Self::get(env, arg(0)?)?, Self::get(env, arg(1)?)?) {
                (SVal::Seq(k), SVal::Index(i)) if k == i && self.in_body => {
                    SVal::S(self.element(k))
                }
                _ => return Err("subscript outside the current loop index".into()),
            },
            Kind::Len => match Self::get(env, arg(0)?)? {
                SVal::Seq(k) => SVal::Len(k),
                SVal::List(id, v) if env.versions.get(&id) == Some(&v) && !self.in_body => {
                    SVal::ListLen(id)
                }
                _ => return Err("len() outside the fragment".into()),
            },
            Kind::NewList => self.new_list(env)?,
            Kind::Insert => {
                let (SVal::List(id, _), x) = (Self::get(env, arg(0)?)?, Self::int(env, arg(1)?)?)
                else {
                    return Err("insertion into a non-list".into());
                };
                self.append(env, id, x)?;
                return Ok(());
            }
            Kind::GoAppend => {
                let (SVal::List(id, v), x) = (Self::get(env, arg(0)?)?, Self::int(env, arg(1)?)?)
                else {
                    return Err("append to a non-slice".into());
                };
                if env.versions.get(&id) != Some(&v) {
                    return Err("append to a stale (aliased) slice".into());
                }
                self.append(env, id, x)?;
                env.versions.insert(id, v + 1);
                SVal::List(id, v + 1)
            }
            Kind::RsRange => match (Self::get(env, arg(0)?)?, Self::get(env, arg(1)?)?) {
                (SVal::S(zero), SVal::Len(k)) if zero.expr == Expr::Int(0) => SVal::RangeLen(k),
                _ => return Err("range outside 0..len".into()),
            },
            Kind::Attr => {
                let name = side
                    .symbol(arg(1)?)
                    .map(|(_, name)| name.clone())
                    .ok_or("attribute without a static name")?;
                let python = side.language == Language::Python;
                match (Self::get(env, arg(0)?)?, name.as_str()) {
                    (SVal::List(id, _), "append") if python => SVal::Push(id),
                    (SVal::List(id, _), "push") if !python => SVal::Push(id),
                    (SVal::List(id, _), "length") if !python && !self.in_body => SVal::ListLen(id),
                    (SVal::Seq(k), "length") if !python => SVal::Len(k),
                    (SVal::Global, "floor") => SVal::Builtin(Builtin::MathFloor),
                    (SVal::Global, "trunc") => SVal::Builtin(Builtin::MathTrunc),
                    (SVal::Global, "abs") => SVal::Builtin(Builtin::MathAbs),
                    _ => return Err(format!("attribute {name} outside the fragment")),
                }
            }
            Kind::LoadBuiltin(builtin) => SVal::Builtin(builtin),
            Kind::Global => SVal::Global,
            Kind::Call => {
                let [callee, rest @ ..] = args else {
                    return Err("malformed call".into());
                };
                let callee = Self::get(env, *callee)?;
                let values = rest
                    .iter()
                    .map(|v| Self::get(env, *v))
                    .collect::<Result<Vec<_>, _>>()?;
                match self.call(callee, values, env)? {
                    Some(value) => value,
                    None => return Ok(()),
                }
            }
            Kind::Method(name) => {
                let recv = Self::get(env, arg(0)?)?;
                match (name, recv) {
                    ("push", SVal::List(id, v)) => {
                        let x = Self::int(env, arg(1)?)?;
                        self.append(env, id, x)?;
                        let updated = *inst.results.get(1).ok_or("malformed push")?;
                        env.vals.insert(updated, SVal::List(id, v));
                        return Ok(());
                    }
                    ("len", SVal::Seq(k)) => SVal::Len(k),
                    ("abs", SVal::S(x)) => self.abs(x)?,
                    _ => return Err(format!("method {name} outside the fragment")),
                }
            }
        };
        env.vals.insert(result()?, value);
        Ok(())
    }

    fn exec_block(
        &mut self,
        block: BlockId,
        incoming: Option<u32>,
        env: &mut Env,
    ) -> Result<(), String> {
        let insts = &self.cfg.blocks.get(&block).ok_or("missing block")?.insts;
        // Phis read the values at the end of the predecessor: evaluate all
        // of them against the incoming environment first.
        let mut updates = Vec::new();
        for inst in insts.iter().filter(|i| i.opcode == "phi") {
            let mut scratch = env.clone();
            self.step(inst, incoming, &mut scratch)?;
            let result = *inst.results.first().ok_or("phi without result")?;
            match scratch.vals.remove(&result) {
                Some(value) => updates.push((result, Some(value))),
                None => updates.push((result, None)),
            }
        }
        for (result, value) in updates {
            match value {
                Some(value) => {
                    env.vals.insert(result, value);
                }
                None => {
                    env.vals.remove(&result);
                }
            }
        }
        for inst in insts.iter().filter(|i| i.opcode != "phi") {
            self.step(inst, incoming, env)?;
        }
        Ok(())
    }

    fn returned(&self, value: SVal, env: &Env) -> Result<Returned, String> {
        Ok(match value {
            SVal::S(sym) => Returned::Scalar(sym),
            SVal::Final(i) => Returned::Fold(i),
            SVal::List(id, v) => {
                if self.lists[id].functional && env.versions.get(&id) != Some(&v) {
                    return Err("returns a stale (aliased) slice".into());
                }
                Returned::List(id)
            }
            SVal::ListLen(id) => Returned::Count(id),
            _ => return Err("return value outside the common fragment".into()),
        })
    }

    fn run(
        &mut self,
        block: BlockId,
        incoming: Option<u32>,
        mut env: Env,
        condition: Vec<Expr>,
        visited: &mut Vec<BlockId>,
    ) -> Result<(), String> {
        if self.cfg.headers.contains(&block) {
            let edge = incoming.ok_or("loop at the function entry")?;
            let (exit_edge, exit, env) = self.summarize(block, edge, env)?;
            return self.run(exit, Some(exit_edge), env, condition, visited);
        }
        if visited.contains(&block) {
            return Err("irreducible control flow".into());
        }
        if self.paths.len() >= MAX_PATHS {
            return Err("too many paths".into());
        }
        self.exec_block(block, incoming, &mut env)?;
        visited.push(block);
        let outcome = match self.cfg.next(block)? {
            Next::Return(value) => {
                let ret = self.returned(Self::get(&env, value)?, &env)?;
                self.paths.push((Expr::and(condition), ret));
                Ok(())
            }
            Next::Goto(edge, to) => self.run(to, Some(edge), env, condition, visited),
            Next::Branch { cond, yes, no } => {
                let SVal::S(test) = Self::get(&env, cond)? else {
                    return Err("branch on a value outside the fragment".into());
                };
                if test.sort != Sort::Bool {
                    return Err("branch on a non-boolean".into());
                }
                let mut taken = condition.clone();
                taken.push(test.expr.clone());
                let mut yes_env = env.clone();
                if refine(&mut yes_env, &test.expr, true) {
                    self.run(yes.1, Some(yes.0), yes_env, taken, visited)?;
                }
                let mut other = condition;
                other.push(Expr::not(test.expr.clone()));
                if refine(&mut env, &test.expr, false) {
                    self.run(no.1, Some(no.0), env, other, visited)?;
                }
                Ok(())
            }
        };
        visited.pop();
        outcome
    }

    /// Execute the header and the straight-line blocks after it up to the
    /// loop test, which must be a recognized single-pass iteration.
    #[allow(clippy::type_complexity)]
    fn header_chain(
        &mut self,
        header: BlockId,
        mut env: Env,
    ) -> Result<(Src, Env, (u32, BlockId), (u32, BlockId)), String> {
        let mut block = header;
        let mut seen = vec![header];
        loop {
            let insts = &self.cfg.blocks.get(&block).ok_or("missing block")?.insts;
            if block != header && insts.iter().any(|i| i.opcode == "phi") {
                return Err("merge inside the loop test".into());
            }
            for inst in insts.iter().filter(|i| i.opcode != "phi") {
                self.step(inst, None, &mut env)?;
            }
            match self.cfg.next(block)? {
                Next::Goto(_, to) => {
                    if seen.contains(&to) {
                        return Err("loop without a test".into());
                    }
                    seen.push(to);
                    block = to;
                }
                Next::Branch { cond, yes, no } => {
                    return match env.vals.get(&cond) {
                        Some(SVal::Has(src)) => Ok((src.clone(), env, yes, no)),
                        _ => Err("loop test is not a recognized single forward pass".into()),
                    };
                }
                Next::Return(_) => return Err("return in the loop test".into()),
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn explore(
        &mut self,
        block: BlockId,
        incoming: u32,
        mut env: Env,
        condition: Vec<Expr>,
        visited: &mut Vec<BlockId>,
        (header, exit): (BlockId, BlockId),
        out: &mut Vec<BodyPath>,
    ) -> Result<(), String> {
        if block == header {
            out.push((condition, incoming, env));
            return Ok(());
        }
        if block == exit {
            return Err("early exit (break) from the loop".into());
        }
        if self.cfg.headers.contains(&block) || visited.contains(&block) {
            return Err("nested loop".into());
        }
        if out.len() >= MAX_PATHS {
            return Err("too many paths".into());
        }
        self.exec_block(block, Some(incoming), &mut env)?;
        visited.push(block);
        let outcome = match self.cfg.next(block)? {
            Next::Return(_) => Err("return inside the loop".into()),
            Next::Goto(edge, to) => {
                self.explore(to, edge, env, condition, visited, (header, exit), out)
            }
            Next::Branch { cond, yes, no } => {
                let SVal::S(test) = Self::get(&env, cond)? else {
                    return Err("branch on a value outside the fragment".into());
                };
                if test.sort != Sort::Bool {
                    return Err("branch on a non-boolean".into());
                }
                let mut taken = condition.clone();
                taken.push(test.expr.clone());
                let mut yes_env = env.clone();
                if refine(&mut yes_env, &test.expr, true) {
                    self.explore(yes.1, yes.0, yes_env, taken, visited, (header, exit), out)?;
                }
                let mut other = condition;
                other.push(Expr::not(test.expr.clone()));
                if refine(&mut env, &test.expr, false) {
                    self.explore(no.1, no.0, env, other, visited, (header, exit), out)?;
                }
                Ok(())
            }
        };
        visited.pop();
        outcome
    }

    fn summarize(
        &mut self,
        header: BlockId,
        entry_edge: u32,
        env: Env,
    ) -> Result<(u32, BlockId, Env), String> {
        if self.looped {
            return Err("more than one loop".into());
        }
        self.looped = true;
        let phis: Vec<Instruction> = self
            .cfg
            .blocks
            .get(&header)
            .ok_or("missing block")?
            .insts
            .iter()
            .filter(|i| i.opcode == "phi")
            .cloned()
            .collect();
        let mut slots = Vec::new();
        for phi in &phis {
            let r = *phi.results.first().ok_or("phi without result")?;
            let init_id = phi
                .phi_inputs
                .iter()
                .find(|p| p.cfg_edge == entry_edge)
                .ok_or("phi without entry input")?
                .value;
            let init = env.vals.get(&init_id).cloned();
            let invariant = phi
                .phi_inputs
                .iter()
                .all(|p| p.cfg_edge == entry_edge || p.value == r || p.value == init_id);
            slots.push(if invariant {
                Slot::Inv(init)
            } else {
                match init {
                    Some(SVal::S(s)) if s.sort == Sort::Int => Slot::Int(s),
                    Some(SVal::List(id, _)) => Slot::List(id),
                    Some(SVal::Iter(src)) => Slot::Iter(src),
                    Some(SVal::S(_)) | Some(SVal::Zero) | None => Slot::Opaque,
                    Some(_) => return Err("loop-carried state outside the fold fragment".into()),
                }
            });
        }
        let zero_init = slots
            .iter()
            .enumerate()
            .filter(|(_, s)| matches!(s, Slot::Int(sym) if sym.expr == Expr::Int(0)))
            .map(|(i, _)| i)
            .collect();
        self.lp = Some(Loop {
            zero_init,
            candidate: None,
        });
        let header_env = |induction: Option<(usize, usize)>| {
            let mut out = env.clone();
            for (i, (phi, slot)) in phis.iter().zip(&slots).enumerate() {
                let r = phi.results[0];
                let value = match slot {
                    Slot::Inv(value) => value.clone(),
                    Slot::Opaque => None,
                    Slot::Int(_) => Some(match induction {
                        Some((slot, k)) if slot == i => SVal::Index(k),
                        _ => SVal::Acc(i, None),
                    }),
                    Slot::List(id) => {
                        Some(SVal::List(*id, env.versions.get(id).copied().unwrap_or(0)))
                    }
                    Slot::Iter(src) => Some(SVal::Iter(src.clone())),
                };
                match value {
                    Some(value) => {
                        out.vals.insert(r, value);
                    }
                    None => {
                        out.vals.remove(&r);
                    }
                }
            }
            out
        };
        let (src, mut body_env, yes, no) = self.header_chain(header, header_env(None))?;
        let mut induction = None;
        if let Src::Ind(k) = src {
            let slot = self
                .lp
                .as_ref()
                .and_then(|lp| lp.candidate)
                .ok_or("loop index is not a fresh counter")?;
            let (again, env2, yes2, no2) =
                self.header_chain(header, header_env(Some((slot, k))))?;
            if again != src || yes2 != yes || no2 != no {
                return Err("unstable loop test".into());
            }
            body_env = env2;
            induction = Some(slot);
        }
        for (slot, phi) in slots.iter().zip(&phis) {
            if let Slot::Iter(it) = slot {
                if *it != src {
                    return Err(format!("phi {} carries another iterator", phi.id));
                }
            }
        }
        let seq = src.seq();
        self.in_body = true;
        let mut paths = Vec::new();
        let explored = self.explore(
            yes.1,
            yes.0,
            body_env,
            Vec::new(),
            &mut Vec::new(),
            (header, no.1),
            &mut paths,
        );
        self.in_body = false;
        explored?;
        if paths.is_empty() {
            return Err("loop body never returns to its header".into());
        }
        // Per-path loop-carried values.
        let mut deltas: BTreeMap<usize, Vec<(Expr, Option<Sym>)>> = BTreeMap::new();
        let mut appended: BTreeMap<usize, Vec<(Expr, Sym)>> = BTreeMap::new();
        for (condition, edge, penv) in &paths {
            let c = Expr::and(condition.clone());
            for (i, (phi, slot)) in phis.iter().zip(&slots).enumerate() {
                let input = phi
                    .phi_inputs
                    .iter()
                    .find(|p| p.cfg_edge == *edge)
                    .ok_or("phi without back-edge input")?
                    .value;
                let value = penv.vals.get(&input);
                match slot {
                    Slot::Int(_) if induction == Some(i) => {
                        if !matches!(value, Some(SVal::IndNext(k)) if *k == seq) {
                            return Err("loop index is not advanced by exactly one".into());
                        }
                    }
                    Slot::Int(_) => match value {
                        Some(SVal::Acc(j, d)) if *j == i => {
                            deltas.entry(i).or_default().push((c.clone(), d.clone()));
                        }
                        _ => return Err("accumulator is not a left fold of additions".into()),
                    },
                    Slot::List(id) => match value {
                        Some(SVal::List(j, v)) if j == id && penv.versions.get(id) == Some(v) => {}
                        _ => {
                            return Err("slice accumulator is not reassigned from its append".into())
                        }
                    },
                    Slot::Iter(src2) => {
                        if !matches!(value, Some(SVal::Iter(s)) if s == src2) {
                            return Err("iterator replaced inside the loop".into());
                        }
                    }
                    Slot::Inv(_) | Slot::Opaque => {}
                }
            }
            for (id, values) in &penv.appends {
                match values.as_slice() {
                    [] => {}
                    [x] => appended
                        .entry(*id)
                        .or_default()
                        .push((c.clone(), x.clone())),
                    _ => return Err("more than one insertion per iteration".into()),
                }
            }
        }
        for id in appended.keys() {
            if self.lists[*id].functional
                && !slots.iter().any(|s| matches!(s, Slot::List(j) if j == id))
            {
                return Err("appended slice is not carried by the loop".into());
            }
        }
        let sem = self.sem();
        let n = self.max_len;
        let mut out = env;
        for (i, (phi, slot)) in phis.iter().zip(&slots).enumerate() {
            let r = phi.results[0];
            match slot {
                Slot::Inv(Some(value)) => {
                    out.vals.insert(r, value.clone());
                }
                Slot::Inv(None) | Slot::Opaque | Slot::Iter(_) => {
                    out.vals.remove(&r);
                }
                Slot::Int(_) if induction == Some(i) => {
                    let limit = n.map_or(PHYSICAL_LEN, |n| n as i128);
                    let (a, one) = (Some((0, limit)), Some((1, 1)));
                    let r = interval(Bin::Add, a, one);
                    if !exact(sem, Bin::Add, a, one, r) {
                        self.inexact.push("loop index may overflow".into());
                    }
                    self.demands.insert(Demand::pair(
                        "entiers/op/add",
                        obligations(Bin::Add, a, one, r),
                    ));
                    out.vals.remove(&phi.results[0]);
                }
                Slot::Int(init) => {
                    let entries = deltas.remove(&i).unwrap_or_default();
                    let mut iter = entries.into_iter().rev();
                    let (mut term, mut range, mut moving) = match iter.next() {
                        Some((_, Some(d))) => (d.expr, d.range, true),
                        _ => (Expr::Int(0), Some((0, 0)), false),
                    };
                    for (c, d) in iter {
                        let (expr, r) = match d {
                            Some(d) => {
                                moving = true;
                                (d.expr, d.range)
                            }
                            None => (Expr::Int(0), Some((0, 0))),
                        };
                        term = Expr::ite(c, expr, term);
                        range = union(range, r);
                    }
                    if moving && n.is_none() {
                        self.inexact.push(
                            "integer fold over a sequence of unbounded length (set max_seq_len)"
                                .into(),
                        );
                    }
                    let acc = match (n, init.range, range) {
                        (Some(n), Some((i0, i1)), Some((t0, t1))) => (|| {
                            let n = n as i128;
                            Some((
                                i0.checked_add(n.checked_mul(t0.min(0))?)?,
                                i1.checked_add(n.checked_mul(t1.max(0))?)?,
                            ))
                        })(),
                        _ if !moving => init.range,
                        _ => None,
                    };
                    let pending: Vec<_> = self.pending.iter().filter(|p| p.slot == i).collect();
                    let mut demands = Vec::new();
                    let mut inexact = false;
                    for p in pending {
                        let a = interval(Bin::Add, acc, p.prior);
                        let r = interval(p.op, a, p.t);
                        inexact |= !exact(sem, p.op, a, p.t, r);
                        for family in families(p.op) {
                            demands.push(Demand::pair(family, obligations(p.op, a, p.t, r)));
                        }
                    }
                    if inexact {
                        self.inexact.push(format!(
                            "{} accumulator may leave the exact range over {} elements",
                            sem_name(sem),
                            n.map_or("unboundedly many".to_owned(), |n| n.to_string())
                        ));
                    }
                    self.demands.extend(demands);
                    self.folds.push(Fold {
                        seq,
                        init: init.clone(),
                        term,
                        range: acc,
                    });
                    out.vals.insert(r, SVal::Final(self.folds.len() - 1));
                }
                Slot::List(id) => {
                    let version = if self.lists[*id].functional {
                        1_000_000 + *id as u32
                    } else {
                        out.versions.get(id).copied().unwrap_or(0)
                    };
                    out.versions.insert(*id, version);
                    out.vals.insert(r, SVal::List(*id, version));
                }
            }
        }
        for (id, info) in self.lists.iter_mut().enumerate() {
            if !info.before_loop {
                continue;
            }
            let entries = appended.remove(&id).unwrap_or_default();
            let mut iter = entries.into_iter().rev();
            info.summary = Some(match iter.next() {
                None => (seq, Expr::Bool(false), Expr::Int(0), Some((0, 0))),
                Some((c, x)) => {
                    let mut pred = vec![c];
                    let (mut elem, mut range) = (x.expr, x.range);
                    for (c, x) in iter {
                        pred.push(c.clone());
                        elem = Expr::ite(c, x.expr, elem);
                        range = union(range, x.range);
                    }
                    (seq, Expr::or(pred), elem, range)
                }
            });
        }
        // Lists not carried by a slot keep their reference; Go versions of
        // carried slices were bumped above.
        self.lp = None;
        Ok((no.0, no.1, out))
    }
}

/// Results of `%` whose every use (through plain copies) is an `==` / `!=`
/// comparison with the integer literal `0`: their value is never observed
/// beyond divisibility.
fn zero_tested_remainders(cfg: &Cfg<'_>) -> BTreeSet<ValueId> {
    let side = cfg.side;
    let insts: Vec<(&Instruction, Kind)> = side
        .function
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .map(|inst| (inst, side.kind(inst)))
        .collect();
    let zero = |v: &ValueId| {
        cfg.literals
            .get(v)
            .and_then(|text| parse_int(text, side.sem))
            == Some(0)
    };
    let mut out = BTreeSet::new();
    for (inst, kind) in &insts {
        let (Kind::Binary(Bin::Rem), Some(result)) = (kind, inst.results.first()) else {
            continue;
        };
        let mut aliases = BTreeSet::from([*result]);
        let mut only_zero_tests = true;
        let mut grew = true;
        while grew && only_zero_tests {
            grew = false;
            for (user, kind) in &insts {
                let uses = user
                    .args
                    .iter()
                    .chain(user.phi_inputs.iter().map(|p| &p.value))
                    .any(|v| aliases.contains(v));
                if !uses {
                    continue;
                }
                match kind {
                    Kind::Copy if value_args(user).len() == 1 => {
                        if let Some(copy) = user.results.first() {
                            grew |= aliases.insert(*copy);
                        }
                    }
                    Kind::Binary(Bin::Cmp(CmpOp::Eq | CmpOp::Ne)) => {
                        let [p, q] = value_args(user) else {
                            only_zero_tests = false;
                            break;
                        };
                        let tested = (aliases.contains(p) && zero(q) && !aliases.contains(q))
                            || (aliases.contains(q) && zero(p) && !aliases.contains(p));
                        if !tested {
                            only_zero_tests = false;
                            break;
                        }
                    }
                    _ => {
                        only_zero_tests = false;
                        break;
                    }
                }
            }
        }
        if only_zero_tests {
            out.insert(*result);
        }
    }
    out
}

/// Summarize one side: a scalar expression (with its path conditions), or
/// one fold / list shape over a single loop.
pub(super) fn model(
    side: &Side,
    bounds: &[Interval],
    max_len: Option<u64>,
) -> Result<Model, String> {
    let cfg = Cfg::new(side);
    let zero_tests = zero_tested_remainders(&cfg);
    let mut symbolic = Symbolic {
        cfg,
        bounds,
        max_len,
        demands: BTreeSet::new(),
        inexact: Vec::new(),
        paths: Vec::new(),
        looped: false,
        in_body: false,
        lp: None,
        folds: Vec::new(),
        lists: Vec::new(),
        pending: Vec::new(),
        zero_tests,
    };
    let mut env = Env::default();
    for (index, (param, sort)) in side.function.params.iter().zip(&side.sorts).enumerate() {
        let name = format!("p{index}");
        env.vals.insert(
            *param,
            match sort {
                Sort::Int => SVal::S(int_sym(Expr::Var(name, Type::Int), bounds[index])),
                Sort::Bool => SVal::S(bool_expr(Expr::Var(name, Type::Bool))),
                Sort::Seq => SVal::Seq(index),
            },
        );
    }
    symbolic.run(side.function.entry, None, env, Vec::new(), &mut Vec::new())?;
    let sem = side.sem;
    let mut paths = std::mem::take(&mut symbolic.paths);
    let mut demands = std::mem::take(&mut symbolic.demands);
    let mut inexact = std::mem::take(&mut symbolic.inexact);
    let python = side.language == Language::Python;
    if symbolic.looped && python {
        demands.insert(local(
            "loop-v3/iter/native",
            &["loop-target-dead-after-exit"],
        ));
    }
    let mut equality = |range: Interval, what: &str, demands: &mut BTreeSet<Demand>| {
        demands.insert(Demand::pair(
            "egalite/op/big_eq",
            obligations(Bin::Cmp(CmpOp::Eq), range, range, range),
        ));
        if !native_range(sem, range) {
            inexact.push(format!("{what} may exceed the native range"));
        }
    };
    let scalar = paths.iter().all(|(_, r)| matches!(r, Returned::Scalar(_)));
    if !scalar {
        let [(_, ret)] = paths.as_mut_slice() else {
            return Err("sequence result on more than one path".into());
        };
        let count_range = Some((0, max_len.map_or(PHYSICAL_LEN, |n| n as i128)));
        let list_summary = |id: usize| symbolic.lists[id].summary.clone();
        let ret = match std::mem::replace(ret, Returned::Count(usize::MAX)) {
            Returned::Fold(i) => {
                let fold = &symbolic.folds[i];
                equality(fold.range, "returned fold", &mut demands);
                if python {
                    let mut extra = vec![
                        "accumulator-unaliased",
                        "exact-int-domain",
                        "same-start",
                        "no-inplace-mutation",
                    ];
                    if within(fold.range, I64.0, I64.1) {
                        extra.push("no-overflow");
                    }
                    demands.insert(local("loop-v3/seq/fold-add", &extra));
                }
                Ret::Fold(FoldRet {
                    seq: fold.seq,
                    init: fold.init.expr.clone(),
                    term: fold.term.clone(),
                })
            }
            Returned::Count(id) => {
                let (seq, pred, _, _) = list_summary(id).ok_or("count of a list never filled")?;
                equality(count_range, "returned count", &mut demands);
                if python {
                    demands.insert(local(
                        "loop-v3/seq/filter",
                        &[
                            "fresh-accumulator",
                            "accumulator-unaliased",
                            "one-insert-per-iteration",
                            "test-before-transform",
                        ],
                    ));
                }
                Ret::Fold(FoldRet {
                    seq,
                    init: Expr::Int(0),
                    term: Expr::ite(pred, Expr::Int(1), Expr::Int(0)),
                })
            }
            Returned::List(id) => {
                let (seq, pred, elem, range) =
                    list_summary(id).ok_or("list built outside the loop")?;
                equality(range, "returned element", &mut demands);
                if python {
                    let map = pred == Expr::Bool(true);
                    let mut extra = vec![
                        "fresh-accumulator",
                        "accumulator-unaliased",
                        "one-insert-per-iteration",
                    ];
                    if !map {
                        extra.push("test-before-transform");
                    }
                    demands.insert(local(
                        if map {
                            "loop-v3/seq/map"
                        } else {
                            "loop-v3/seq/filter"
                        },
                        &extra,
                    ));
                }
                Ret::List(ListRet { seq, pred, elem })
            }
            Returned::Scalar(_) => unreachable!("not all scalar"),
        };
        return Ok(Model {
            ret,
            demands,
            inexact,
        });
    }
    let (_, last) = paths.pop().ok_or("function never returns")?;
    let Returned::Scalar(last) = last else {
        unreachable!("all scalar")
    };
    let sort = last.sort;
    let mut range = last.range;
    let mut ret = last.expr;
    for (condition, sym) in paths.into_iter().rev() {
        let Returned::Scalar(sym) = sym else {
            unreachable!("all scalar")
        };
        if sym.sort != sort {
            return Err("paths return different sorts".into());
        }
        range = union(range, sym.range);
        ret = Expr::ite(condition, sym.expr, ret);
    }
    match sort {
        Sort::Int => equality(range, "returned integer", &mut demands),
        _ => {
            demands.insert(Demand::pair("egalite/op/self_eq", BTreeSet::new()));
        }
    }
    Ok(Model {
        ret: Ret::Scalar(ret, sort),
        demands,
        inexact,
    })
}
