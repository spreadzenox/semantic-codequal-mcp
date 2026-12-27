//! One function on inputs that are given, not invented: how the interpreter
//! itself is checked against the real languages.
use crate::value::{Obj, Res, Stop, V};
use crate::{params, setup, Budget, Given, Side};
use crate::interp::M;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(String),
    List(Vec<Value>),
    Map(Vec<(Value, Value)>),
    /// A value with no plain form, as text.
    Other(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Returned(Value),
    /// Name of the exception.
    Raised(String),
    Stopped(String),
}

/// Run `f` on `args`; the functions of its file run too.
pub fn run(f: Side<'_>, args: &[Value], budget: &Budget) -> Outcome {
    let run = || {
        let given: Vec<Given> = (0..params(f.0, f.1).len()).map(Given::By).collect();
        let mut s = setup(f, f, &given, None, true, budget);
        s.m.recursive = true;
        for _ in 0..200 {
            s.m.run = Default::default();
            match once(&mut s.m, f, args) {
                Ok(v) => return Outcome::Returned(v),
                Err(Stop::Restart) => {}
                Err(Stop::Raise(r)) => return Outcome::Raised(r.ty.to_string()),
                Err(Stop::Limit(what)) => return Outcome::Stopped(what.into()),
                Err(Stop::Unsupported(what)) => return Outcome::Stopped(what),
                Err(Stop::Jump(_)) => return Outcome::Returned(Value::Null),
            }
        }
        Outcome::Stopped("types that never settle".into())
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or_else(|_| Outcome::Stopped("internal error".into()))
}

fn once(m: &mut M<'_>, f: Side<'_>, args: &[Value]) -> Res<Value> {
    let mut values = Vec::new();
    for (i, p) in params(f.0, f.1).into_iter().enumerate() {
        values.push((p, match args.get(i) {
            Some(v) => Some(into(m, v)?),
            None => None,
        }));
    }
    let out = m.start(0, values)?;
    from(m, &out, 0)
}

fn into(m: &mut M<'_>, v: &Value) -> Res<V> {
    Ok(match v {
        Value::Null | Value::Other(_) => V::Null,
        Value::Bool(b) => V::Bool(*b),
        Value::Int(i) => V::Int(*i),
        Value::Float(f) => V::Float(*f),
        Value::Str(s) => V::str(s),
        Value::List(items) => {
            let items = items.iter().map(|v| into(m, v)).collect::<Res<_>>()?;
            m.alloc(Obj::List(items))?
        }
        Value::Map(items) => {
            let items = items.iter().map(|(k, v)| Ok((into(m, k)?, into(m, v)?))).collect::<Res<_>>()?;
            m.alloc(Obj::Map(items, None))?
        }
    })
}

fn from(m: &mut M<'_>, v: &V, depth: u32) -> Res<Value> {
    if depth > 40 {
        return Err(Stop::Limit("depth of a value"));
    }
    let v = m.look(v)?;
    Ok(match &v {
        V::Undef | V::Null => Value::Null,
        V::Bool(b) => Value::Bool(*b),
        V::Int(i) => Value::Int(*i),
        V::Float(f) => Value::Float(*f),
        V::Str(s) => Value::Str(s.to_string()),
        V::Ref(id) => match m.obj(*id).clone() {
            Obj::List(items) | Obj::Tuple(items) | Obj::Set(items) => {
                Value::List(items.iter().map(|v| from(m, v, depth + 1)).collect::<Res<_>>()?)
            }
            Obj::Map(items, _) => {
                Value::Map(items.iter().map(|(k, v)| Ok((from(m, k, depth + 1)?, from(m, v, depth + 1)?))).collect::<Res<_>>()?)
            }
            _ => Value::Other(m.repr(&v, 0)?),
        },
        _ => Value::Other(m.repr(&v, 0)?),
    })
}
