//! Types as the checker handles them.
use super::hir::Num;
use crate::link::Why;
use crate::unit::Name;
use std::sync::Arc;

pub type Args = Arc<[Ty]>;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    /// Nothing is known, and nothing will be.
    Unknown(Why),
    /// A type of a library that is not described.
    Outside(Name),
    Never,
    Str,
    Bool,
    Char,
    Num(Num),
    Data(u32, Args),
    Ref(bool, Arc<Ty>),
    Ptr(bool, Arc<Ty>),
    Slice(Arc<Ty>),
    Array(Arc<Ty>),
    Tuple(Args),
    /// The function itself, not a pointer to it.
    Fn(u32, Args),
    /// `Some`, `Point`: a variant used as a function.
    Make(u32, u32, Args),
    FnPtr(Args, Arc<Ty>),
    Closure(Arc<Closure>),
    /// Parameter of the item being read, by position; `Self` is the first of a trait.
    Param(u32),
    /// `<A as Trait>::Name` that nothing more is known of.
    Assoc(u32, Args),
    Dyn(Arc<Dyn>),
    /// `impl Trait` number `.1` returned by function `.0`.
    Opaque(u32, u32, Args),
    /// What an `async` block or function returns.
    Future(Arc<Ty>),
    Var(u32),
}

#[derive(Debug, PartialEq, Eq, Hash)]
pub struct Closure {
    /// Unit, function.
    pub decl: (u32, u32),
    pub params: Vec<Ty>,
    pub ret: Ty,
}

#[derive(Debug, PartialEq, Eq, Hash)]
pub struct Dyn {
    /// Trait and its arguments, `Self` left out.
    pub traits: Vec<(u32, Vec<Ty>)>,
    pub binds: Vec<(u32, Ty)>,
}

/// What is known or asked of a type.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Pred {
    /// Trait, its arguments with `Self` first.
    Is(u32, Args),
    /// `<A as Trait>::Name == T`
    Gives(u32, Args, Ty),
}

/// What impls and methods are filed under.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Head {
    Data(u32),
    Num(Num),
    Str,
    Bool,
    Char,
    Never,
    Ref,
    Ptr,
    Slice,
    Array,
    Tuple(u32),
    FnPtr,
    Dyn(u32),
}

pub fn unit() -> Ty {
    Ty::Tuple(Args::default())
}

pub fn args(of: Vec<Ty>) -> Args {
    if of.is_empty() {
        Args::default()
    } else {
        of.into()
    }
}

impl Ty {
    pub fn reference(self, mutable: bool) -> Self {
        Self::Ref(mutable, Arc::new(self))
    }

    pub fn head(&self) -> Option<Head> {
        Some(match self {
            Self::Data(id, _) => Head::Data(*id),
            Self::Num(n) => Head::Num(*n),
            Self::Str => Head::Str,
            Self::Bool => Head::Bool,
            Self::Char => Head::Char,
            Self::Never => Head::Never,
            Self::Ref(..) => Head::Ref,
            Self::Ptr(..) => Head::Ptr,
            Self::Slice(_) => Head::Slice,
            Self::Array(_) => Head::Array,
            Self::Tuple(many) => Head::Tuple(many.len() as u32),
            Self::FnPtr(..) => Head::FnPtr,
            Self::Dyn(d) => Head::Dyn(d.traits.first()?.0),
            _ => return None,
        })
    }

    /// The same type, its parts changed by `f`; `None` when nothing changed.
    pub fn map(&self, f: &mut dyn FnMut(&Self) -> Option<Self>) -> Option<Self> {
        fn all(many: &Args, f: &mut dyn FnMut(&Ty) -> Option<Ty>) -> Option<Args> {
            let mut out: Option<Vec<Ty>> = None;
            for (i, t) in many.iter().enumerate() {
                let new = f(t);
                if let Some(out) = &mut out {
                    out.push(new.unwrap_or_else(|| t.clone()));
                } else if let Some(new) = new {
                    let mut fresh = many[..i].to_vec();
                    fresh.push(new);
                    out = Some(fresh);
                }
            }
            out.map(Into::into)
        }
        Some(match self {
            Self::Data(id, a) => Self::Data(*id, all(a, f)?),
            Self::Ref(m, t) => Self::Ref(*m, f(t)?.into()),
            Self::Ptr(m, t) => Self::Ptr(*m, f(t)?.into()),
            Self::Slice(t) => Self::Slice(f(t)?.into()),
            Self::Array(t) => Self::Array(f(t)?.into()),
            Self::Future(t) => Self::Future(f(t)?.into()),
            Self::Tuple(a) => Self::Tuple(all(a, f)?),
            Self::Fn(id, a) => Self::Fn(*id, all(a, f)?),
            Self::Make(id, v, a) => Self::Make(*id, *v, all(a, f)?),
            Self::Assoc(id, a) => Self::Assoc(*id, all(a, f)?),
            Self::Opaque(id, n, a) => Self::Opaque(*id, *n, all(a, f)?),
            Self::FnPtr(a, r) => match (all(a, f), f(r)) {
                (None, None) => return None,
                (a2, r2) => Self::FnPtr(
                    a2.unwrap_or_else(|| a.clone()),
                    r2.map_or_else(|| r.clone(), Arc::new),
                ),
            },
            Self::Closure(c) => {
                let mut changed = false;
                let mut one = |t: &Self| match f(t) {
                    Some(new) => {
                        changed = true;
                        new
                    }
                    None => t.clone(),
                };
                let params = c.params.iter().map(&mut one).collect();
                let ret = one(&c.ret);
                if !changed {
                    return None;
                }
                Self::Closure(Arc::new(Closure {
                    decl: c.decl,
                    params,
                    ret,
                }))
            }
            Self::Dyn(d) => {
                let mut changed = false;
                let mut one = |t: &Self| match f(t) {
                    Some(new) => {
                        changed = true;
                        new
                    }
                    None => t.clone(),
                };
                let traits = d
                    .traits
                    .iter()
                    .map(|(t, a)| (*t, a.iter().map(&mut one).collect()))
                    .collect();
                let binds = d.binds.iter().map(|(a, t)| (*a, one(t))).collect();
                if !changed {
                    return None;
                }
                Self::Dyn(Arc::new(Dyn { traits, binds }))
            }
            _ => return None,
        })
    }

    fn put(&self, with: &[Self]) -> Option<Self> {
        match self {
            Self::Param(i) => Some(
                with.get(*i as usize)
                    .cloned()
                    .unwrap_or(Self::Unknown(Why::Deep)),
            ),
            other => other.map(&mut |t| t.put(with)),
        }
    }

    /// Parameters replaced by `with`.
    pub fn subst(&self, with: &[Self]) -> Self {
        self.put(with).unwrap_or_else(|| self.clone())
    }

    /// Does `f` hold for a part of it?
    pub fn any(&self, f: &dyn Fn(&Self) -> bool) -> bool {
        f(self)
            || match self {
                Self::Data(_, a)
                | Self::Tuple(a)
                | Self::Fn(_, a)
                | Self::Make(_, _, a)
                | Self::Assoc(_, a)
                | Self::Opaque(_, _, a) => a.iter().any(|t| t.any(f)),
                Self::Ref(_, t)
                | Self::Ptr(_, t)
                | Self::Slice(t)
                | Self::Array(t)
                | Self::Future(t) => t.any(f),
                Self::FnPtr(a, r) => a.iter().any(|t| t.any(f)) || r.any(f),
                Self::Closure(c) => c.params.iter().any(|t| t.any(f)) || c.ret.any(f),
                Self::Dyn(d) => {
                    d.traits.iter().any(|t| t.1.iter().any(|t| t.any(f)))
                        || d.binds.iter().any(|b| b.1.any(f))
                }
                _ => false,
            }
    }
}

pub fn subst_all(many: &Args, with: &[Ty]) -> Args {
    if many.is_empty() {
        return many.clone();
    }
    many.iter().map(|t| t.subst(with)).collect()
}

impl Pred {
    pub fn subst(&self, with: &[Ty]) -> Self {
        match self {
            Self::Is(t, a) => Self::Is(*t, subst_all(a, with)),
            Self::Gives(n, a, t) => Self::Gives(*n, subst_all(a, with), t.subst(with)),
        }
    }
}
