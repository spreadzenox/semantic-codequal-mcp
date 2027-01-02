//! Types as the linker holds them.
use crate::link::{Id, Why};
use crate::unit::Name;
use sci_uast::Op;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    No(Why),
    Nil,
    /// `throw`, `return`: fits everywhere.
    Never,
    Any,
    /// A literal, before its place gives it a type.
    Lit(Op),
    List(Rc<Ty>),
    Dict(Rc<Ty>, Rc<Ty>),
    /// A type or a protocol, with its arguments.
    Obj(Id, Rc<[Ty]>),
    Var(Name),
    /// `Self` in protocol, or extension of a protocol, `.0`.
    Own(Id),
    /// `T.Element`
    Of(Rc<Ty>, Name),
    Opt(Rc<Ty>),
    Tuple(Rc<[(Name, Ty)]>),
    Fun(Rc<[Ty]>, Rc<Ty>),
    And(Rc<[Ty]>),
    /// The type itself, as in `A.b`.
    Meta(Rc<Ty>),
    Lambda(Id),
    /// `.a`, before its place says of what.
    Dot(Name),
    Module(Name),
    /// Something named in a library we have no description of.
    Lib(Name),
    LibObj(Name),
}

/// How well a value goes where it is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fits {
    No,
    Maybe,
    /// After a conversion: to a protocol, to a base, to an optional.
    Loose,
    Yes,
}

/// What names stand for.
#[derive(Clone, Debug, Default)]
pub struct Sub {
    pub own: Option<(Id, Ty)>,
    pub names: Vec<Name>,
    pub values: Vec<Ty>,
}

impl Sub {
    pub fn args(names: &[Name], values: &[Ty]) -> Self {
        let count = names.len().min(values.len());
        Self { own: None, names: names[..count].to_vec(), values: values[..count].to_vec() }
    }

    /// `Self` of the protocol `body` is `ty`.
    pub fn own(body: Id, ty: Ty) -> Self {
        Self { own: Some((body, ty)), names: Vec::new(), values: Vec::new() }
    }

    fn is_empty(&self) -> bool {
        self.own.is_none() && self.names.is_empty()
    }
}

pub fn no() -> Ty {
    Ty::No(Why::Parameter)
}

/// Is part of it not known?
pub fn vague(ty: &Ty) -> bool {
    match ty {
        Ty::No(_) => true,
        Ty::Obj(_, args) => args.iter().any(vague),
        Ty::List(of) | Ty::Opt(of) | Ty::Of(of, _) => vague(of),
        Ty::Dict(a, b) => vague(a) || vague(b),
        Ty::Tuple(parts) => parts.iter().any(|p| vague(&p.1)),
        _ => false,
    }
}

pub fn list(tys: &[Ty], name: &dyn Fn(Id) -> String) -> String {
    tys.iter().map(|t| t.show(name)).collect::<Vec<_>>().join(", ")
}

impl Ty {
    pub fn opt(of: Ty) -> Ty {
        match of {
            Ty::Opt(_) | Ty::No(_) | Ty::Nil | Ty::Never => of,
            of => Ty::Opt(of.into()),
        }
    }

    /// Without its `?`.
    pub fn without(self) -> Ty {
        match self {
            Ty::Opt(of) => (*of).clone(),
            other => other,
        }
    }

    pub fn is_void(&self) -> bool {
        matches!(self, Ty::Tuple(parts) if parts.is_empty())
    }

    /// Does it start from one of these names?
    pub fn rooted(&self, names: &[Name]) -> bool {
        match self {
            Ty::Var(name) => names.contains(name),
            Ty::Of(of, _) => of.rooted(names),
            _ => false,
        }
    }

    pub fn mentions(&self, part: &Ty) -> bool {
        if self == part {
            return true;
        }
        match self {
            Ty::List(of) | Ty::Opt(of) | Ty::Of(of, _) | Ty::Meta(of) => of.mentions(part),
            Ty::Dict(a, b) => a.mentions(part) || b.mentions(part),
            Ty::Obj(_, args) | Ty::And(args) => args.iter().any(|a| a.mentions(part)),
            Ty::Tuple(parts) => parts.iter().any(|p| p.1.mentions(part)),
            Ty::Fun(params, ret) => params.iter().any(|p| p.mentions(part)) || ret.mentions(part),
            _ => false,
        }
    }

    /// What stands in `have` where `part` stands in `self`.
    pub fn matched(&self, part: &Ty, have: &Ty) -> Option<Ty> {
        if self == part {
            return (!matches!(have, Ty::No(_))).then(|| have.clone());
        }
        match (self, have) {
            (Ty::Opt(a), Ty::Opt(b)) | (Ty::Meta(a), Ty::Meta(b)) => a.matched(part, b),
            (Ty::Obj(a, x), Ty::Obj(b, y)) if a == b => x.iter().zip(y.iter()).find_map(|(x, y)| x.matched(part, y)),
            (Ty::Tuple(a), Ty::Tuple(b)) => a.iter().zip(b.iter()).find_map(|(a, b)| a.1.matched(part, &b.1)),
            (Ty::Fun(a, x), Ty::Fun(b, y)) => a.iter().zip(b.iter()).find_map(|(a, b)| a.matched(part, b)).or_else(|| x.matched(part, y)),
            _ => None,
        }
    }

    /// Replaces names; `of` says what `A.Element` is once `A` is known.
    pub fn put(&self, sub: &Sub, of: &dyn Fn(&Ty, &Name) -> Ty) -> Ty {
        if sub.is_empty() {
            return self.clone();
        }
        let one = |t: &Ty| t.put(sub, of);
        let all = |l: &[Ty]| l.iter().map(one).collect::<Rc<[Ty]>>();
        match self {
            Ty::Var(name) => match sub.names.iter().position(|n| n == name) {
                Some(i) => sub.values[i].clone(),
                None => self.clone(),
            },
            // The extensions of a protocol speak of the same `Self`.
            Ty::Own(body) => match &sub.own {
                Some((own, ty)) if own == body => ty.clone(),
                _ => self.clone(),
            },
            Ty::Of(inner, name) => {
                let inner_now = one(inner);
                if inner_now == **inner { self.clone() } else { of(&inner_now, name) }
            }
            Ty::Obj(id, args) if !args.is_empty() => Ty::Obj(*id, all(args)),
            Ty::And(parts) => Ty::And(all(parts)),
            Ty::List(of) => Ty::List(one(of).into()),
            Ty::Dict(a, b) => Ty::Dict(one(a).into(), one(b).into()),
            Ty::Opt(of) => Ty::opt(one(of)),
            Ty::Meta(of) => Ty::Meta(one(of).into()),
            Ty::Tuple(parts) => Ty::Tuple(parts.iter().map(|(n, t)| (n.clone(), one(t))).collect()),
            Ty::Fun(params, ret) => Ty::Fun(all(params), one(ret).into()),
            other => other.clone(),
        }
    }

    /// In words.
    pub fn show(&self, name: &dyn Fn(Id) -> String) -> String {
        match self {
            Ty::Obj(id, args) if args.is_empty() => name(*id),
            Ty::Obj(id, args) => format!("{}<{}>", name(*id), list(args, name)),
            Ty::Var(own) => own.to_string(),
            Ty::Own(id) => format!("Self@{}", name(*id)),
            Ty::Of(of, member) => format!("{}.{member}", of.show(name)),
            Ty::Opt(of) => format!("{}?", of.show(name)),
            Ty::List(of) => format!("[{}]", of.show(name)),
            Ty::Meta(of) => format!("type {}", of.show(name)),
            Ty::And(parts) => list(parts, name).replace(", ", " & "),
            Ty::Tuple(parts) => format!("({})", parts.iter().map(|p| format!("{} {}", p.0, p.1.show(name))).collect::<Vec<_>>().join(", ")),
            Ty::Fun(params, ret) => format!("({}) -> {}", list(params, name), ret.show(name)),
            _ => format!("{self:?}"),
        }
    }
}
