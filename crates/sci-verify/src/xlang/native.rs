//! Native per-profile evaluation (replay and refutation), with a small heap
//! for lists, Go slices and iterators.

use super::*;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum NVal {
    Int(i128),
    Num(f64),
    Bool(bool),
    /// Rust `usize`.
    U(i128),
    /// Heap list (Python list, JS array, Rust slice / `Vec`).
    List(usize),
    /// Go slice header: backing heap list and length.
    Slice(usize, usize),
    Iter(usize),
    Range {
        start: i128,
        stop: i128,
        step: i128,
        unsigned: bool,
    },
    /// JS iterator result / Go range state: `(index, element)` or done.
    Step(Option<(i128, Box<NVal>)>),
    Global,
    Builtin(Builtin),
    Push(usize),
    Zero,
    /// A materialized returned sequence.
    Arr(Vec<NVal>),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Stop {
    Abrupt(&'static str),
    Unsupported,
}

/// A native run: a value, or an abrupt / unsupported completion.
pub(super) type Outcome = Result<NVal, Stop>;

impl NVal {
    fn json(&self) -> Json {
        match self {
            Self::Int(v) | Self::U(v) => Val::Int(*v).to_json(),
            Self::Bool(v) => json!(v),
            Self::Num(v) if v.is_finite() && v.fract() == 0.0 && v.abs() <= 2f64.powi(53) => {
                json!(*v as i64)
            }
            Self::Num(v) => json!(format!("{v}")),
            Self::Arr(items) => Json::Array(items.iter().map(NVal::json).collect()),
            other => json!(format!("{other:?}")),
        }
    }
}

pub(super) fn native_outcome_json(outcome: &Outcome) -> Json {
    match outcome {
        Ok(value) => value.json(),
        Err(Stop::Abrupt(reason)) => json!({ "abrupt": reason }),
        Err(Stop::Unsupported) => json!({ "unsupported": true }),
    }
}

fn wrap64(value: i128) -> i128 {
    value as i64 as i128
}

fn to_int32(value: f64) -> i128 {
    if !value.is_finite() {
        return 0;
    }
    let truncated = value.trunc().rem_euclid(4_294_967_296.0);
    let unsigned = truncated as i128;
    if unsigned >= 1 << 31 {
        unsigned - (1 << 32)
    } else {
        unsigned
    }
}

enum It {
    Seq {
        list: usize,
        pos: usize,
        end: Option<usize>,
    },
    Range {
        cur: i128,
        stop: i128,
        step: i128,
        unsigned: bool,
    },
}

#[derive(Default)]
struct Heap {
    lists: Vec<Vec<NVal>>,
    iters: Vec<It>,
}

impl Heap {
    fn list(&mut self, items: Vec<NVal>) -> usize {
        self.lists.push(items);
        self.lists.len() - 1
    }

    fn advance(&mut self, it: usize) -> Result<Option<(i128, NVal)>, Stop> {
        match self.iters.get_mut(it).ok_or(Stop::Unsupported)? {
            It::Seq { list, pos, end } => {
                let items = &self.lists[*list];
                let limit = end.unwrap_or(items.len()).min(items.len());
                if *pos < limit {
                    let item = items[*pos].clone();
                    *pos += 1;
                    Ok(Some((*pos as i128 - 1, item)))
                } else {
                    Ok(None)
                }
            }
            It::Range {
                cur,
                stop,
                step,
                unsigned,
            } => {
                let live = (*step > 0 && *cur < *stop) || (*step < 0 && *cur > *stop);
                if !live {
                    return Ok(None);
                }
                let value = *cur;
                *cur += *step;
                Ok(Some((
                    value,
                    if *unsigned {
                        NVal::U(value)
                    } else {
                        NVal::Int(value)
                    },
                )))
            }
        }
    }
}

const STEP_BUDGET: usize = 400_000;
const U64: i128 = 1 << 64;

pub(super) struct Native<'a> {
    cfg: Cfg<'a>,
}

impl<'a> Native<'a> {
    pub(super) fn new(side: &'a Side) -> Self {
        Self {
            cfg: Cfg::new(side),
        }
    }

    fn sem(&self) -> Sem {
        self.cfg.side.sem
    }

    fn int(&self, value: i128) -> NVal {
        match self.sem() {
            Sem::Js => NVal::Num(value as f64),
            _ => NVal::Int(value),
        }
    }

    fn unsigned(&self, value: Option<i128>) -> Result<NVal, Stop> {
        let value = value.ok_or(Stop::Unsupported)?;
        if (0..U64).contains(&value) {
            Ok(NVal::U(value))
        } else if self.sem() == Sem::RustRelease {
            Ok(NVal::U(value.rem_euclid(U64)))
        } else {
            Err(Stop::Abrupt("overflow"))
        }
    }

    fn arith(&self, op: Bin, a: NVal, b: NVal) -> Result<NVal, Stop> {
        let sem = self.sem();
        if let (NVal::Num(x), NVal::Num(y)) = (&a, &b) {
            let (x, y) = (*x, *y);
            return Ok(match op {
                Bin::Add => NVal::Num(x + y),
                Bin::Sub => NVal::Num(x - y),
                Bin::Mul => NVal::Num(x * y),
                Bin::Slash => NVal::Num(x / y),
                Bin::Rem => NVal::Num(x % y),
                Bin::BitOr => NVal::Num((to_int32(x) | to_int32(y)) as f64),
                Bin::Quot => return Err(Stop::Unsupported),
                Bin::Cmp(c) => NVal::Bool(match c {
                    CmpOp::Lt => x < y,
                    CmpOp::Le => x <= y,
                    CmpOp::Gt => x > y,
                    CmpOp::Ge => x >= y,
                    CmpOp::Eq => x == y,
                    CmpOp::Ne => x != y,
                }),
            });
        }
        if let (NVal::Bool(x), NVal::Bool(y), Bin::Cmp(c @ (CmpOp::Eq | CmpOp::Ne))) = (&a, &b, op)
        {
            return Ok(NVal::Bool((x == y) == (c == CmpOp::Eq)));
        }
        // Rust usize: an integer literal operand is inferred as usize.
        if sem.rust() && (matches!(a, NVal::U(_)) || matches!(b, NVal::U(_))) {
            let as_u = |v: &NVal| match v {
                NVal::U(x) => Some(*x),
                NVal::Int(x) if *x >= 0 => Some(*x),
                _ => None,
            };
            let (Some(x), Some(y)) = (as_u(&a), as_u(&b)) else {
                return Err(Stop::Unsupported);
            };
            return match op {
                Bin::Add => self.unsigned(x.checked_add(y)),
                Bin::Sub => self.unsigned(x.checked_sub(y)),
                Bin::Mul => self.unsigned(x.checked_mul(y)),
                Bin::Quot | Bin::Rem if y == 0 => Err(Stop::Abrupt("division by zero")),
                Bin::Quot => Ok(NVal::U(x / y)),
                Bin::Rem => Ok(NVal::U(x % y)),
                Bin::Cmp(c) => Ok(NVal::Bool(crate::expr::compare(c, x, y))),
                Bin::Slash | Bin::BitOr => Err(Stop::Unsupported),
            };
        }
        let (NVal::Int(x), NVal::Int(y)) = (a, b) else {
            return Err(Stop::Unsupported);
        };
        let checked = |value: Option<i128>| -> Result<NVal, Stop> {
            let value = value.ok_or(Stop::Unsupported)?;
            match sem {
                Sem::Python => Ok(NVal::Int(value)),
                Sem::Go | Sem::RustRelease => Ok(NVal::Int(wrap64(value))),
                Sem::RustDebug if value < I64.0 || value > I64.1 => Err(Stop::Abrupt("overflow")),
                _ => Ok(NVal::Int(value)),
            }
        };
        match op {
            Bin::Add => checked(x.checked_add(y)),
            Bin::Sub => checked(x.checked_sub(y)),
            Bin::Mul => checked(x.checked_mul(y)),
            Bin::Quot | Bin::Rem => {
                if y == 0 {
                    return Err(Stop::Abrupt("division by zero"));
                }
                match sem {
                    Sem::Python => {
                        let value = if op == Bin::Quot {
                            crate::expr::python_floor_div(x, y)
                        } else {
                            crate::expr::python_mod(x, y)
                        };
                        value.map(NVal::Int).ok_or(Stop::Unsupported)
                    }
                    Sem::Go if x == I64.0 && y == -1 => {
                        Ok(NVal::Int(if op == Bin::Quot { x } else { 0 }))
                    }
                    Sem::RustDebug | Sem::RustRelease if x == I64.0 && y == -1 => {
                        Err(Stop::Abrupt("overflow"))
                    }
                    _ => Ok(NVal::Int(if op == Bin::Quot { x / y } else { x % y })),
                }
            }
            Bin::Slash | Bin::BitOr => Err(Stop::Unsupported),
            Bin::Cmp(c) => Ok(NVal::Bool(crate::expr::compare(c, x, y))),
        }
    }

    fn abs(&self, x: NVal) -> Result<NVal, Stop> {
        match x {
            NVal::Num(f) => Ok(NVal::Num(f.abs())),
            NVal::Int(i) if self.sem().rust() && i == I64.0 => {
                if self.sem() == Sem::RustRelease {
                    Ok(NVal::Int(i))
                } else {
                    Err(Stop::Abrupt("overflow"))
                }
            }
            NVal::Int(i) => Ok(NVal::Int(i.abs())),
            _ => Err(Stop::Unsupported),
        }
    }

    fn new_list(&self, heap: &mut Heap) -> NVal {
        let id = heap.list(Vec::new());
        if self.cfg.side.language == Language::Go {
            NVal::Slice(id, 0)
        } else {
            NVal::List(id)
        }
    }

    fn index(&self, heap: &Heap, seq: &NVal, index: &NVal) -> Result<NVal, Stop> {
        let (items, limit) = match seq {
            NVal::List(id) => (&heap.lists[*id], heap.lists[*id].len()),
            NVal::Slice(id, len) => (&heap.lists[*id], *len),
            _ => return Err(Stop::Unsupported),
        };
        let at = match (self.cfg.side.language, index) {
            (Language::Python, NVal::Int(i)) => {
                let i = if *i < 0 { *i + limit as i128 } else { *i };
                if i < 0 || i >= limit as i128 {
                    return Err(Stop::Abrupt("index out of range"));
                }
                i as usize
            }
            (Language::TypeScript | Language::JavaScript, NVal::Num(f)) => {
                if f.fract() != 0.0 || *f < 0.0 || *f >= limit as f64 {
                    // `undefined` is outside the fragment.
                    return Err(Stop::Unsupported);
                }
                *f as usize
            }
            (Language::Go | Language::Rust, NVal::Int(i) | NVal::U(i)) => {
                if *i < 0 || *i >= limit as i128 {
                    return Err(Stop::Abrupt("index out of range"));
                }
                *i as usize
            }
            _ => return Err(Stop::Unsupported),
        };
        items.get(at).cloned().ok_or(Stop::Unsupported)
    }

    fn call(&self, heap: &mut Heap, callee: NVal, args: Vec<NVal>) -> Result<Option<NVal>, Stop> {
        let language = self.cfg.side.language;
        let ints: Option<Vec<i128>> = args
            .iter()
            .map(|a| match a {
                NVal::Int(i) => Some(*i),
                _ => None,
            })
            .collect();
        Ok(Some(match (callee, args.as_slice()) {
            (NVal::Builtin(Builtin::Abs), [x]) => self.abs(x.clone())?,
            (NVal::Builtin(Builtin::Len), [NVal::List(id)]) => {
                NVal::Int(heap.lists[*id].len() as i128)
            }
            (NVal::Builtin(Builtin::Range), _) => {
                let (start, stop, step) = match ints.as_deref() {
                    Some([stop]) => (0, *stop, 1),
                    Some([start, stop]) => (*start, *stop, 1),
                    Some([start, stop, step]) => (*start, *stop, *step),
                    _ => return Err(Stop::Unsupported),
                };
                if step == 0 {
                    return Err(Stop::Abrupt("range step is zero"));
                }
                NVal::Range {
                    start,
                    stop,
                    step,
                    unsigned: false,
                }
            }
            (NVal::Builtin(Builtin::MathFloor), [NVal::Num(f)]) => NVal::Num(f.floor()),
            (NVal::Builtin(Builtin::MathTrunc), [NVal::Num(f)]) => NVal::Num(f.trunc()),
            (NVal::Builtin(Builtin::MathAbs), [x @ NVal::Num(_)]) => self.abs(x.clone())?,
            (NVal::Push(id), [x]) => {
                heap.lists[id].push(x.clone());
                if language == Language::Python {
                    return Ok(None);
                }
                NVal::Num(heap.lists[id].len() as f64)
            }
            _ => return Err(Stop::Unsupported),
        }))
    }

    fn step(
        &self,
        heap: &mut Heap,
        inst: &Instruction,
        incoming: Option<u32>,
        env: &mut BTreeMap<ValueId, NVal>,
    ) -> Result<(), Stop> {
        let side = self.cfg.side;
        let get = |env: &BTreeMap<ValueId, NVal>, v: Option<&ValueId>| {
            v.and_then(|v| env.get(v)).cloned().ok_or(Stop::Unsupported)
        };
        let args = value_args(inst);
        let kind = side.kind(inst);
        if matches!(
            kind,
            Kind::Copy | Kind::Literal | Kind::BoolLiteral(_) | Kind::Unary(_) | Kind::Binary(_)
        ) && !scalar_effects(inst)
        {
            return Err(Stop::Unsupported);
        }
        let first = inst.results.first().copied();
        let value = match kind {
            Kind::Nop | Kind::Branch | Kind::Return => return Ok(()),
            Kind::Unsupported(_) => return Err(Stop::Unsupported),
            Kind::Copy => match get(env, inst.args.first())? {
                NVal::Zero => {
                    let result = first.ok_or(Stop::Unsupported)?;
                    match side.declared.get(&result).map(String::as_str) {
                        Some("int" | "int64") => NVal::Int(0),
                        Some("[]int" | "[]int64") => self.new_list(heap),
                        _ => return Err(Stop::Unsupported),
                    }
                }
                value => value,
            },
            Kind::Zero => NVal::Zero,
            Kind::BoolLiteral(flag) => NVal::Bool(flag),
            Kind::Literal => {
                let result = first.ok_or(Stop::Unsupported)?;
                let text = self.cfg.literals.get(&result).ok_or(Stop::Unsupported)?;
                match text.as_str() {
                    "True" | "true" => NVal::Bool(true),
                    "False" | "false" => NVal::Bool(false),
                    _ => match parse_int(text, self.sem()) {
                        Some(v) => self.int(v),
                        None => return Ok(()),
                    },
                }
            }
            Kind::Phi => {
                let edge = incoming.ok_or(Stop::Unsupported)?;
                let input = inst
                    .phi_inputs
                    .iter()
                    .find(|p| p.cfg_edge == edge)
                    .ok_or(Stop::Unsupported)?;
                match env.get(&input.value) {
                    Some(value) => value.clone(),
                    None => return Ok(()),
                }
            }
            Kind::Unary(op) => {
                let x = get(env, args.first())?;
                match (op, x) {
                    (Un::Truth, x @ NVal::Bool(_)) => x,
                    (Un::Not, NVal::Bool(b)) => NVal::Bool(!b),
                    (Un::Neg, NVal::Num(f)) => NVal::Num(-f),
                    (Un::Neg, x @ NVal::Int(_)) => self.arith(Bin::Sub, NVal::Int(0), x)?,
                    _ => return Err(Stop::Unsupported),
                }
            }
            Kind::Binary(op) => {
                let [a, b] = args else {
                    return Err(Stop::Unsupported);
                };
                self.arith(op, get(env, Some(a))?, get(env, Some(b))?)?
            }
            Kind::IterStart => {
                let it = match get(env, inst.args.first())? {
                    NVal::List(list) => It::Seq {
                        list,
                        pos: 0,
                        // Rust borrows freeze the slice; Python and JS
                        // iterate the live list.
                        end: side.sem.rust().then(|| heap.lists[list].len()),
                    },
                    NVal::Slice(list, len) => It::Seq {
                        list,
                        pos: 0,
                        end: Some(len),
                    },
                    NVal::Range {
                        start,
                        stop,
                        step,
                        unsigned,
                    } => It::Range {
                        cur: start,
                        stop,
                        step,
                        unsigned,
                    },
                    NVal::Iter(it) => {
                        env.insert(first.ok_or(Stop::Unsupported)?, NVal::Iter(it));
                        return Ok(());
                    }
                    _ => return Err(Stop::Unsupported),
                };
                heap.iters.push(it);
                NVal::Iter(heap.iters.len() - 1)
            }
            Kind::View => match get(env, inst.args.first())? {
                list @ NVal::List(_) => list,
                _ => return Err(Stop::Unsupported),
            },
            Kind::IterNext => {
                let NVal::Iter(it) = get(env, inst.args.first())? else {
                    return Err(Stop::Unsupported);
                };
                let next = heap.advance(it)?;
                match side.language {
                    Language::Python => {
                        let [has, elem, _] = inst.results.as_slice() else {
                            return Err(Stop::Unsupported);
                        };
                        env.insert(*has, NVal::Bool(next.is_some()));
                        match next {
                            Some((_, value)) => env.insert(*elem, value),
                            None => env.remove(elem),
                        };
                        return Ok(());
                    }
                    Language::Rust => {
                        let [it2, has, elem, _] = inst.results.as_slice() else {
                            return Err(Stop::Unsupported);
                        };
                        env.insert(*it2, NVal::Iter(it));
                        env.insert(*has, NVal::Bool(next.is_some()));
                        match next {
                            Some((_, value)) => env.insert(*elem, value),
                            None => env.remove(elem),
                        };
                        return Ok(());
                    }
                    _ => NVal::Step(next.map(|(i, v)| (i, Box::new(v)))),
                }
            }
            Kind::IterAvailable => match get(env, inst.args.first())? {
                NVal::Step(next) => NVal::Bool(next.is_some()),
                _ => return Err(Stop::Unsupported),
            },
            Kind::IterValue => match get(env, inst.args.first())? {
                NVal::Step(Some((_, value))) => *value,
                _ => return Err(Stop::Unsupported),
            },
            Kind::IterKey => match get(env, inst.args.first())? {
                NVal::Step(Some((index, _))) => NVal::Int(index),
                _ => return Err(Stop::Unsupported),
            },
            Kind::Index => {
                let seq = get(env, inst.args.first())?;
                let index = get(env, inst.args.get(1))?;
                self.index(heap, &seq, &index)?
            }
            Kind::Len => match get(env, inst.args.first())? {
                NVal::Slice(_, len) => NVal::Int(len as i128),
                NVal::List(id) => NVal::Int(heap.lists[id].len() as i128),
                _ => return Err(Stop::Unsupported),
            },
            Kind::NewList => self.new_list(heap),
            Kind::Insert => {
                let NVal::List(id) = get(env, inst.args.first())? else {
                    return Err(Stop::Unsupported);
                };
                let value = get(env, inst.args.get(1))?;
                heap.lists[id].push(value);
                return Ok(());
            }
            Kind::GoAppend => {
                let NVal::Slice(id, len) = get(env, inst.args.first())? else {
                    return Err(Stop::Unsupported);
                };
                if heap.lists[id].len() != len {
                    // Appending to an aliased prefix overwrites shared
                    // backing storage: outside the modelled fragment.
                    return Err(Stop::Unsupported);
                }
                let value = get(env, inst.args.get(1))?;
                heap.lists[id].push(value);
                NVal::Slice(id, len + 1)
            }
            Kind::RsRange => {
                let (a, b) = (get(env, inst.args.first())?, get(env, inst.args.get(1))?);
                match (a, b) {
                    (NVal::Int(a) | NVal::U(a), NVal::U(b)) | (NVal::U(a), NVal::Int(b))
                        if a >= 0 && b >= 0 =>
                    {
                        NVal::Range {
                            start: a,
                            stop: b,
                            step: 1,
                            unsigned: true,
                        }
                    }
                    (NVal::Int(a), NVal::Int(b)) => NVal::Range {
                        start: a,
                        stop: b,
                        step: 1,
                        unsigned: false,
                    },
                    _ => return Err(Stop::Unsupported),
                }
            }
            Kind::Attr => {
                let name = inst
                    .args
                    .get(1)
                    .and_then(|v| side.symbol(*v))
                    .map(|(_, name)| name.as_str())
                    .ok_or(Stop::Unsupported)?;
                let python = side.language == Language::Python;
                match (get(env, inst.args.first())?, name) {
                    (NVal::List(id), "append") if python => NVal::Push(id),
                    (NVal::List(id), "push") if !python => NVal::Push(id),
                    (NVal::List(id), "length") if !python => NVal::Num(heap.lists[id].len() as f64),
                    (NVal::Global, "floor") => NVal::Builtin(Builtin::MathFloor),
                    (NVal::Global, "trunc") => NVal::Builtin(Builtin::MathTrunc),
                    (NVal::Global, "abs") => NVal::Builtin(Builtin::MathAbs),
                    _ => return Err(Stop::Unsupported),
                }
            }
            Kind::LoadBuiltin(builtin) => NVal::Builtin(builtin),
            Kind::Global => NVal::Global,
            Kind::Call => {
                let [callee, rest @ ..] = args else {
                    return Err(Stop::Unsupported);
                };
                let callee = get(env, Some(callee))?;
                let values = rest
                    .iter()
                    .map(|v| get(env, Some(v)))
                    .collect::<Result<Vec<_>, _>>()?;
                match self.call(heap, callee, values)? {
                    Some(value) => value,
                    None => return Ok(()),
                }
            }
            Kind::Method(name) => {
                let recv = get(env, inst.args.first())?;
                match (name, recv) {
                    ("push", NVal::List(id)) => {
                        let value = get(env, inst.args.get(1))?;
                        heap.lists[id].push(value);
                        let updated = *inst.results.get(1).ok_or(Stop::Unsupported)?;
                        env.insert(updated, NVal::List(id));
                        return Ok(());
                    }
                    ("len", NVal::List(id)) => NVal::U(heap.lists[id].len() as i128),
                    ("abs", x @ NVal::Int(_)) => self.abs(x)?,
                    _ => return Err(Stop::Unsupported),
                }
            }
        };
        env.insert(first.ok_or(Stop::Unsupported)?, value);
        Ok(())
    }

    fn materialize(heap: &Heap, value: NVal) -> Outcome {
        match value {
            NVal::List(id) => Ok(NVal::Arr(heap.lists[id].clone())),
            NVal::Slice(id, len) => Ok(NVal::Arr(
                heap.lists[id].get(..len).ok_or(Stop::Unsupported)?.to_vec(),
            )),
            value @ (NVal::Int(_) | NVal::Num(_) | NVal::Bool(_) | NVal::U(_)) => Ok(value),
            _ => Err(Stop::Unsupported),
        }
    }

    pub(super) fn run(&self, point: &[WVal]) -> Outcome {
        let side = self.cfg.side;
        let f = &side.function;
        let js = side.sem == Sem::Js;
        let mut heap = Heap::default();
        let mut env: BTreeMap<ValueId, NVal> = BTreeMap::new();
        for ((param, value), number) in f.params.iter().zip(point).zip(&side.numbers) {
            let scalar = |i: i128| {
                if *number || js {
                    NVal::Num(i as f64)
                } else {
                    NVal::Int(i)
                }
            };
            let native = match value {
                WVal::Bool(b) => NVal::Bool(*b),
                WVal::Int(i) => scalar(*i),
                WVal::Seq(items) => {
                    let id = heap.list(items.iter().map(|i| scalar(*i)).collect());
                    if side.language == Language::Go {
                        NVal::Slice(id, items.len())
                    } else {
                        NVal::List(id)
                    }
                }
            };
            env.insert(*param, native);
        }
        let mut block = f.entry;
        let mut incoming = None;
        // Quadratic in the input length (one nested loop at most is ever
        // needed to refute), so a non-terminating loop stops quickly.
        let elements: usize = point
            .iter()
            .map(|v| match v {
                WVal::Seq(items) => items.len(),
                _ => 0,
            })
            .sum();
        let size: usize = f.blocks.iter().map(|b| b.insts.len() + 1).sum();
        let mut budget = size
            .saturating_mul((elements + 2).pow(2))
            .saturating_add(1_000)
            .min(STEP_BUDGET);
        loop {
            let insts = &self.cfg.blocks.get(&block).ok_or(Stop::Unsupported)?.insts;
            budget = budget
                .checked_sub(insts.len() + 1)
                .ok_or(Stop::Unsupported)?;
            // Phis read the values at the end of the predecessor.
            let mut updates = Vec::new();
            for inst in insts.iter().filter(|i| i.opcode == "phi") {
                let edge = incoming.ok_or(Stop::Unsupported)?;
                let input = inst
                    .phi_inputs
                    .iter()
                    .find(|p| p.cfg_edge == edge)
                    .ok_or(Stop::Unsupported)?;
                let result = inst.results.first().ok_or(Stop::Unsupported)?;
                updates.push((*result, env.get(&input.value).cloned()));
            }
            for (result, value) in updates {
                match value {
                    Some(value) => env.insert(result, value),
                    None => env.remove(&result),
                };
            }
            for inst in insts.iter().filter(|i| i.opcode != "phi") {
                self.step(&mut heap, inst, incoming, &mut env)?;
            }
            match self.cfg.next(block).map_err(|_| Stop::Unsupported)? {
                Next::Return(value) => {
                    let value = env.get(&value).cloned().ok_or(Stop::Unsupported)?;
                    return Self::materialize(&heap, value);
                }
                Next::Goto(edge, to) => {
                    incoming = Some(edge);
                    block = to;
                }
                Next::Branch { cond, yes, no } => {
                    let (edge, to) = match env.get(&cond) {
                        Some(NVal::Bool(true)) => yes,
                        Some(NVal::Bool(false)) => no,
                        _ => return Err(Stop::Unsupported),
                    };
                    incoming = Some(edge);
                    block = to;
                }
            }
        }
    }
}

/// `Some(true)` for an observable divergence, `Some(false)` for agreement,
/// `None` when inconclusive (unsupported, or both sides abrupt).
pub(super) fn diverges(a: &Outcome, b: &Outcome) -> Option<bool> {
    let int_of = |v: &NVal| match v {
        NVal::Int(i) | NVal::U(i) => Some(*i),
        NVal::Num(f) if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e30 => Some(*f as i128),
        _ => None,
    };
    match (a, b) {
        (Err(Stop::Unsupported), _) | (_, Err(Stop::Unsupported)) => None,
        (Err(Stop::Abrupt(_)), Err(Stop::Abrupt(_))) => None,
        (Err(Stop::Abrupt(_)), Ok(_)) | (Ok(_), Err(Stop::Abrupt(_))) => Some(true),
        (Ok(NVal::Arr(x)), Ok(NVal::Arr(y))) => {
            if x.len() != y.len() {
                return Some(true);
            }
            let mut inconclusive = false;
            for (p, q) in x.iter().zip(y) {
                match diverges(&Ok(p.clone()), &Ok(q.clone())) {
                    Some(true) => return Some(true),
                    Some(false) => {}
                    None => inconclusive = true,
                }
            }
            (!inconclusive).then_some(false)
        }
        (Ok(NVal::Arr(_)), Ok(_)) | (Ok(_), Ok(NVal::Arr(_))) => Some(true),
        (Ok(NVal::Bool(x)), Ok(NVal::Bool(y))) => Some(x != y),
        (Ok(NVal::Bool(_)), Ok(_)) | (Ok(_), Ok(NVal::Bool(_))) => Some(true),
        (Ok(NVal::Num(x)), Ok(NVal::Num(y))) => Some(!(x == y || (x.is_nan() && y.is_nan()))),
        (Ok(x), Ok(y)) => match (int_of(x), int_of(y)) {
            (Some(i), Some(j)) => Some(i != j),
            _ => Some(true),
        },
    }
}
