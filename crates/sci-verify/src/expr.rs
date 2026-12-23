//! Typed pure integer/boolean expressions shared by translation and solvers.

use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Type {
    Int,
    Bool,
}

impl Type {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Int => "int",
            Self::Bool => "bool",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CmpOp {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

impl CmpOp {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
            Self::Eq => "==",
            Self::Ne => "!=",
        }
    }

    pub fn invert(self) -> Self {
        match self {
            Self::Lt => Self::Ge,
            Self::Le => Self::Gt,
            Self::Gt => Self::Le,
            Self::Ge => Self::Lt,
            Self::Eq => Self::Ne,
            Self::Ne => Self::Eq,
        }
    }

    pub fn flip(self) -> Self {
        match self {
            Self::Lt => Self::Gt,
            Self::Le => Self::Ge,
            Self::Gt => Self::Lt,
            Self::Ge => Self::Le,
            Self::Eq => Self::Eq,
            Self::Ne => Self::Ne,
        }
    }
}

/// A typed scalar witness value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Val {
    Int(i128),
    Bool(bool),
}

impl Val {
    pub fn ty(self) -> Type {
        match self {
            Self::Int(_) => Type::Int,
            Self::Bool(_) => Type::Bool,
        }
    }

    pub fn to_json(self) -> Value {
        match self {
            Self::Int(value) => serde_json::Number::from_i128(value)
                .map(Value::Number)
                .unwrap_or_else(|| Value::String(value.to_string())),
            Self::Bool(value) => Value::Bool(value),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Expr {
    Bool(bool),
    Int(i128),
    Var(String, Type),
    Not(Box<Expr>),
    And(Vec<Expr>),
    Or(Vec<Expr>),
    Cmp(CmpOp, Box<Expr>, Box<Expr>),
    Add(Vec<Expr>),
    Sub(Box<Expr>, Box<Expr>),
    Mul(Box<Expr>, Box<Expr>),
    Neg(Box<Expr>),
    Div(Box<Expr>, Box<Expr>),
    Mod(Box<Expr>, Box<Expr>),
    Ite(Box<Expr>, Box<Expr>, Box<Expr>),
}

#[allow(clippy::should_implement_trait)]
impl Expr {
    pub fn ty(&self) -> Type {
        match self {
            Self::Bool(_) | Self::Not(_) | Self::And(_) | Self::Or(_) | Self::Cmp(..) => Type::Bool,
            Self::Int(_)
            | Self::Var(_, Type::Int)
            | Self::Add(_)
            | Self::Sub(..)
            | Self::Mul(..)
            | Self::Neg(_)
            | Self::Div(..)
            | Self::Mod(..) => Type::Int,
            Self::Var(_, Type::Bool) => Type::Bool,
            Self::Ite(_, then, _) => then.ty(),
        }
    }

    pub fn bool(value: bool) -> Self {
        Self::Bool(value)
    }

    pub fn int(value: i128) -> Self {
        Self::Int(value)
    }

    pub fn var(name: impl Into<String>, ty: Type) -> Self {
        Self::Var(name.into(), ty)
    }

    pub fn not(value: Expr) -> Self {
        simplify(&Self::Not(Box::new(value)))
    }

    pub fn and(values: Vec<Expr>) -> Self {
        simplify(&Self::And(values))
    }

    pub fn or(values: Vec<Expr>) -> Self {
        simplify(&Self::Or(values))
    }

    pub fn eq(left: Expr, right: Expr) -> Self {
        if left.ty() == Type::Bool {
            let a = left;
            let b = right;
            Self::or(vec![
                Self::and(vec![a.clone(), b.clone()]),
                Self::and(vec![Self::not(a), Self::not(b)]),
            ])
        } else {
            simplify(&Self::Cmp(CmpOp::Eq, Box::new(left), Box::new(right)))
        }
    }

    pub fn ne(left: Expr, right: Expr) -> Self {
        Self::not(Self::eq(left, right))
    }

    pub fn cmp(op: CmpOp, left: Expr, right: Expr) -> Self {
        match op {
            CmpOp::Eq => Self::eq(left, right),
            CmpOp::Ne => Self::ne(left, right),
            _ => simplify(&Self::Cmp(op, Box::new(left), Box::new(right))),
        }
    }

    pub fn add(values: Vec<Expr>) -> Self {
        simplify(&Self::Add(values))
    }

    pub fn sub(left: Expr, right: Expr) -> Self {
        simplify(&Self::Sub(Box::new(left), Box::new(right)))
    }

    pub fn mul(left: Expr, right: Expr) -> Self {
        simplify(&Self::Mul(Box::new(left), Box::new(right)))
    }

    pub fn neg(value: Expr) -> Self {
        simplify(&Self::Neg(Box::new(value)))
    }

    pub fn ite(condition: Expr, then: Expr, otherwise: Expr) -> Self {
        simplify(&Self::Ite(
            Box::new(condition),
            Box::new(then),
            Box::new(otherwise),
        ))
    }

    /// Definedness predicate: all divisions and modulo operations have nonzero
    /// divisors. Python division by zero is observable divergence.
    pub fn defined(&self) -> Expr {
        match self {
            Self::Bool(_) | Self::Int(_) | Self::Var(..) => Self::Bool(true),
            Self::Not(value) | Self::Neg(value) => value.defined(),
            Self::And(values) | Self::Or(values) | Self::Add(values) => {
                Expr::and(values.iter().map(Expr::defined).collect())
            }
            Self::Cmp(_, left, right) | Self::Sub(left, right) | Self::Mul(left, right) => {
                Expr::and(vec![left.defined(), right.defined()])
            }
            Self::Div(left, right) | Self::Mod(left, right) => Expr::and(vec![
                left.defined(),
                right.defined(),
                Expr::cmp(CmpOp::Ne, (**right).clone(), Expr::Int(0)),
            ]),
            Self::Ite(condition, then, otherwise) => Expr::and(vec![
                condition.defined(),
                Expr::or(vec![
                    Expr::and(vec![(**condition).clone(), then.defined()]),
                    Expr::and(vec![Expr::not((**condition).clone()), otherwise.defined()]),
                ]),
            ]),
        }
    }

    pub fn eval(&self, env: &BTreeMap<String, Val>) -> Option<Val> {
        match self {
            Self::Bool(value) => Some(Val::Bool(*value)),
            Self::Int(value) => Some(Val::Int(*value)),
            Self::Var(name, ty) => env
                .get(name)
                .and_then(|value| (value.ty() == *ty).then_some(*value)),
            Self::Not(value) => match value.eval(env)? {
                Val::Bool(flag) => Some(Val::Bool(!flag)),
                Val::Int(_) => None,
            },
            Self::And(values) => {
                for value in values {
                    match value.eval(env)? {
                        Val::Bool(false) => return Some(Val::Bool(false)),
                        Val::Bool(true) => {}
                        Val::Int(_) => return None,
                    }
                }
                Some(Val::Bool(true))
            }
            Self::Or(values) => {
                for value in values {
                    match value.eval(env)? {
                        Val::Bool(true) => return Some(Val::Bool(true)),
                        Val::Bool(false) => {}
                        Val::Int(_) => return None,
                    }
                }
                Some(Val::Bool(false))
            }
            Self::Cmp(op, left, right) => {
                let a = left.eval(env)?;
                let b = right.eval(env)?;
                let result = match (a, b) {
                    (Val::Int(x), Val::Int(y)) => compare(*op, x, y),
                    (Val::Bool(x), Val::Bool(y)) => match op {
                        CmpOp::Eq => x == y,
                        CmpOp::Ne => x != y,
                        _ => return None,
                    },
                    _ => return None,
                };
                Some(Val::Bool(result))
            }
            Self::Add(values) => {
                let mut total = 0i128;
                for value in values {
                    match value.eval(env)? {
                        Val::Int(number) => total = total.checked_add(number)?,
                        Val::Bool(_) => return None,
                    }
                }
                Some(Val::Int(total))
            }
            Self::Sub(left, right) => match (left.eval(env)?, right.eval(env)?) {
                (Val::Int(a), Val::Int(b)) => Some(Val::Int(a.checked_sub(b)?)),
                _ => None,
            },
            Self::Mul(left, right) => match (left.eval(env)?, right.eval(env)?) {
                (Val::Int(a), Val::Int(b)) => Some(Val::Int(a.checked_mul(b)?)),
                _ => None,
            },
            Self::Neg(value) => match value.eval(env)? {
                Val::Int(number) => Some(Val::Int(number.checked_neg()?)),
                Val::Bool(_) => None,
            },
            Self::Div(left, right) => match (left.eval(env)?, right.eval(env)?) {
                (Val::Int(a), Val::Int(b)) => Some(Val::Int(python_floor_div(a, b)?)),
                _ => None,
            },
            Self::Mod(left, right) => match (left.eval(env)?, right.eval(env)?) {
                (Val::Int(a), Val::Int(b)) => Some(Val::Int(python_mod(a, b)?)),
                _ => None,
            },
            Self::Ite(condition, then, otherwise) => match condition.eval(env)? {
                Val::Bool(true) => then.eval(env),
                Val::Bool(false) => otherwise.eval(env),
                Val::Int(_) => None,
            },
        }
    }

    pub fn to_smt(&self) -> String {
        match self {
            Self::Bool(true) => "true".into(),
            Self::Bool(false) => "false".into(),
            Self::Int(value) => smt_int(*value),
            Self::Var(name, _) => name.clone(),
            Self::Not(value) => format!("(not {})", value.to_smt()),
            Self::And(values) => {
                if values.is_empty() {
                    "true".into()
                } else {
                    format!(
                        "(and {})",
                        values
                            .iter()
                            .map(Expr::to_smt)
                            .collect::<Vec<_>>()
                            .join(" ")
                    )
                }
            }
            Self::Or(values) => {
                if values.is_empty() {
                    "false".into()
                } else {
                    format!(
                        "(or {})",
                        values
                            .iter()
                            .map(Expr::to_smt)
                            .collect::<Vec<_>>()
                            .join(" ")
                    )
                }
            }
            Self::Cmp(op, left, right) => {
                let a = left.to_smt();
                let b = right.to_smt();
                match op {
                    CmpOp::Eq => format!("(= {a} {b})"),
                    CmpOp::Ne => format!("(distinct {a} {b})"),
                    CmpOp::Lt => format!("(< {a} {b})"),
                    CmpOp::Le => format!("(<= {a} {b})"),
                    CmpOp::Gt => format!("(> {a} {b})"),
                    CmpOp::Ge => format!("(>= {a} {b})"),
                }
            }
            Self::Add(values) => {
                if values.is_empty() {
                    "0".into()
                } else if values.len() == 1 {
                    values[0].to_smt()
                } else {
                    format!(
                        "(+ {})",
                        values
                            .iter()
                            .map(Expr::to_smt)
                            .collect::<Vec<_>>()
                            .join(" ")
                    )
                }
            }
            Self::Sub(left, right) => format!("(- {} {})", left.to_smt(), right.to_smt()),
            Self::Mul(left, right) => format!("(* {} {})", left.to_smt(), right.to_smt()),
            Self::Neg(value) => format!("(- {})", value.to_smt()),
            Self::Div(left, right) => {
                let a = left.to_smt();
                let b = right.to_smt();
                format!(
                    "(ite (and (< {b} 0) (not (= (mod {a} {b}) 0))) (- (div {a} {b}) 1) (div {a} {b}))"
                )
            }
            Self::Mod(left, right) => {
                let a = left.to_smt();
                let b = right.to_smt();
                format!(
                    "(ite (and (< {b} 0) (not (= (mod {a} {b}) 0))) (+ (mod {a} {b}) {b}) (mod {a} {b}))"
                )
            }
            Self::Ite(condition, then, otherwise) => format!(
                "(ite {} {} {})",
                condition.to_smt(),
                then.to_smt(),
                otherwise.to_smt()
            ),
        }
    }

    pub fn to_json(&self) -> Value {
        // Counterexample values are scalars; expressions are not serialized.
        match self.eval(&BTreeMap::new()) {
            Some(value) => value.to_json(),
            None => json!(self.to_smt()),
        }
    }
}

pub fn compare(op: CmpOp, left: i128, right: i128) -> bool {
    match op {
        CmpOp::Lt => left < right,
        CmpOp::Le => left <= right,
        CmpOp::Gt => left > right,
        CmpOp::Ge => left >= right,
        CmpOp::Eq => left == right,
        CmpOp::Ne => left != right,
    }
}

pub fn python_floor_div(left: i128, right: i128) -> Option<i128> {
    if right == 0 {
        return None;
    }
    let quotient = left.checked_div(right)?;
    let remainder = left.checked_rem(right)?;
    if remainder != 0 && ((remainder < 0) != (right < 0)) {
        quotient.checked_sub(1)
    } else {
        Some(quotient)
    }
}

pub fn python_mod(left: i128, right: i128) -> Option<i128> {
    if right == 0 {
        return None;
    }
    let remainder = left.checked_rem(right)?;
    if remainder != 0 && ((remainder < 0) != (right < 0)) {
        remainder.checked_add(right)
    } else {
        Some(remainder)
    }
}

pub fn smt_int(value: i128) -> String {
    if value < 0 {
        format!("(- {})", value.unsigned_abs())
    } else {
        value.to_string()
    }
}

pub fn simplify(expr: &Expr) -> Expr {
    match expr {
        Expr::Bool(_) | Expr::Int(_) | Expr::Var(..) => expr.clone(),
        Expr::Not(value) => {
            let value = simplify(value);
            match value {
                Expr::Bool(flag) => Expr::Bool(!flag),
                Expr::Not(inner) => *inner,
                Expr::Cmp(op, left, right) => Expr::Cmp(op.invert(), left, right),
                other => Expr::Not(Box::new(other)),
            }
        }
        Expr::And(values) => {
            let mut flat = Vec::new();
            for value in values {
                match simplify(value) {
                    Expr::Bool(true) => {}
                    Expr::Bool(false) => return Expr::Bool(false),
                    Expr::And(inner) => flat.extend(inner),
                    other => flat.push(other),
                }
            }
            if flat.is_empty() {
                Expr::Bool(true)
            } else if flat.len() == 1 {
                flat.remove(0)
            } else {
                Expr::And(flat)
            }
        }
        Expr::Or(values) => {
            let mut flat = Vec::new();
            for value in values {
                match simplify(value) {
                    Expr::Bool(false) => {}
                    Expr::Bool(true) => return Expr::Bool(true),
                    Expr::Or(inner) => flat.extend(inner),
                    other => flat.push(other),
                }
            }
            if flat.is_empty() {
                Expr::Bool(false)
            } else if flat.len() == 1 {
                flat.remove(0)
            } else {
                Expr::Or(flat)
            }
        }
        Expr::Cmp(op, left, right) => {
            let left = simplify(left);
            let right = simplify(right);
            match (&left, &right) {
                (Expr::Int(a), Expr::Int(b)) => Expr::Bool(compare(*op, *a, *b)),
                (Expr::Bool(a), Expr::Bool(b)) if matches!(op, CmpOp::Eq | CmpOp::Ne) => {
                    Expr::Bool(if *op == CmpOp::Eq { a == b } else { a != b })
                }
                _ if left == right => match op {
                    CmpOp::Eq | CmpOp::Le | CmpOp::Ge => Expr::Bool(true),
                    CmpOp::Ne | CmpOp::Lt | CmpOp::Gt => Expr::Bool(false),
                },
                _ => Expr::Cmp(*op, Box::new(left), Box::new(right)),
            }
        }
        Expr::Add(values) => {
            let mut flat = Vec::new();
            let mut constant = 0i128;
            for value in values {
                match simplify(value) {
                    Expr::Int(number) => {
                        if let Some(sum) = constant.checked_add(number) {
                            constant = sum;
                        } else {
                            flat.push(Expr::Int(number));
                        }
                    }
                    Expr::Add(inner) => flat.extend(inner),
                    other => flat.push(other),
                }
            }
            if constant != 0 || flat.is_empty() {
                flat.push(Expr::Int(constant));
            }
            if flat.len() == 1 {
                flat.remove(0)
            } else {
                Expr::Add(flat)
            }
        }
        Expr::Sub(left, right) => {
            let left = simplify(left);
            let right = simplify(right);
            match (&left, &right) {
                (Expr::Int(a), Expr::Int(b)) => a
                    .checked_sub(*b)
                    .map(Expr::Int)
                    .unwrap_or_else(|| Expr::Sub(Box::new(left), Box::new(right))),
                _ => Expr::Sub(Box::new(left), Box::new(right)),
            }
        }
        Expr::Mul(left, right) => {
            let left = simplify(left);
            let right = simplify(right);
            match (&left, &right) {
                (Expr::Int(a), Expr::Int(b)) => a
                    .checked_mul(*b)
                    .map(Expr::Int)
                    .unwrap_or_else(|| Expr::Mul(Box::new(left), Box::new(right))),
                (Expr::Int(0), _) | (_, Expr::Int(0)) => Expr::Int(0),
                (Expr::Int(1), _) => right,
                (_, Expr::Int(1)) => left,
                _ => Expr::Mul(Box::new(left), Box::new(right)),
            }
        }
        Expr::Neg(value) => match simplify(value) {
            Expr::Int(number) => number
                .checked_neg()
                .map(Expr::Int)
                .unwrap_or(Expr::Neg(Box::new(Expr::Int(number)))),
            Expr::Neg(inner) => *inner,
            other => Expr::Neg(Box::new(other)),
        },
        Expr::Div(left, right) => {
            let left = simplify(left);
            let right = simplify(right);
            match (&left, &right) {
                (Expr::Int(a), Expr::Int(b)) => python_floor_div(*a, *b)
                    .map(Expr::Int)
                    .unwrap_or_else(|| Expr::Div(Box::new(left), Box::new(right))),
                _ => Expr::Div(Box::new(left), Box::new(right)),
            }
        }
        Expr::Mod(left, right) => {
            let left = simplify(left);
            let right = simplify(right);
            match (&left, &right) {
                (Expr::Int(a), Expr::Int(b)) => python_mod(*a, *b)
                    .map(Expr::Int)
                    .unwrap_or_else(|| Expr::Mod(Box::new(left), Box::new(right))),
                _ => Expr::Mod(Box::new(left), Box::new(right)),
            }
        }
        Expr::Ite(condition, then, otherwise) => {
            let condition = simplify(condition);
            let then = simplify(then);
            let otherwise = simplify(otherwise);
            match condition {
                Expr::Bool(true) => then,
                Expr::Bool(false) => otherwise,
                _ if then == otherwise => then,
                _ => Expr::Ite(Box::new(condition), Box::new(then), Box::new(otherwise)),
            }
        }
    }
}
