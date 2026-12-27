//! Unification, and which impl of a trait holds for a type.
use super::hir::Num;
use super::sigs::Checker;
use super::ty::*;
use crate::link::Why;
use std::sync::Arc;

const DEEP: u32 = 7;
/// Associated types looked up for one function: 53,000 at most in ten real projects.
const LOOKUPS: u32 = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Any,
    Int,
    Float,
}

#[derive(Clone, Debug)]
enum Slot {
    Free(Kind),
    Is(Ty),
}

/// Why a trait holds.
#[derive(Clone, Debug)]
pub enum Choice {
    /// An impl and its arguments.
    Impl(u32, Args),
    /// Promised by a bound: the predicate.
    Bound(Args),
    /// The language says so.
    Builtin,
}

#[derive(Clone, Debug)]
pub enum Answer {
    Yes(Choice),
    Maybe,
    No,
}

pub enum Gave {
    This(Ty),
    /// Nothing more will be known: `T::Item`.
    Rigid,
    Later,
}

pub struct Solver<'c, 'p> {
    pub c: &'c Checker<'p>,
    slots: Vec<Slot>,
    log: Vec<(u32, Slot)>,
    /// Bindings made so far: pending goals are worth another look.
    bound: u32,
    settled: u32,
    pub pending: Vec<Pred>,
    /// What the function may assume.
    pub env: Vec<Pred>,
    deep: u32,
    /// Associated types being looked up: `Z::Wide: Shape<Wide = Z::Wide>` asks for itself.
    asked: Vec<(u32, Args)>,
    lookups: u32,
}

pub fn is_int(n: Num) -> bool {
    !matches!(n, Num::F16 | Num::F32 | Num::F64 | Num::F128)
}

const INTS: [Num; 12] = [
    Num::I32,
    Num::Usize,
    Num::U8,
    Num::U32,
    Num::U64,
    Num::I64,
    Num::I8,
    Num::I16,
    Num::I128,
    Num::Isize,
    Num::U16,
    Num::U128,
];

impl<'c, 'p> Solver<'c, 'p> {
    pub fn new(c: &'c Checker<'p>) -> Self {
        Self {
            c,
            slots: Vec::new(),
            log: Vec::new(),
            bound: 0,
            settled: 0,
            pending: Vec::new(),
            env: Vec::new(),
            deep: 0,
            asked: Vec::new(),
            lookups: 0,
        }
    }

    // Variables.

    pub fn var(&mut self, kind: Kind) -> Ty {
        self.slots.push(Slot::Free(kind));
        Ty::Var(self.slots.len() as u32 - 1)
    }

    pub fn fresh(&mut self) -> Ty {
        self.var(Kind::Any)
    }

    pub fn next(&self) -> u32 {
        self.slots.len() as u32
    }

    pub fn grow(&mut self, upto: u32) {
        while self.next() < upto {
            self.fresh();
        }
    }

    pub fn fresh_args(&mut self, constant: &[bool]) -> Vec<Ty> {
        constant
            .iter()
            .map(|c| {
                if *c {
                    Ty::Unknown(Why::Expression)
                } else {
                    self.fresh()
                }
            })
            .collect()
    }

    /// The type a variable stands for, its parts left as they are.
    pub fn shallow(&self, ty: &Ty) -> Ty {
        let mut ty = ty;
        while let Ty::Var(v) = ty {
            match &self.slots[*v as usize] {
                Slot::Is(t) => ty = t,
                Slot::Free(_) => break,
            }
        }
        ty.clone()
    }

    pub fn kind(&self, v: u32) -> Kind {
        match self.slots[v as usize] {
            Slot::Free(k) => k,
            Slot::Is(_) => Kind::Any,
        }
    }

    fn resolve(&self, ty: &Ty) -> Option<Ty> {
        match ty {
            Ty::Var(_) => {
                let t = self.shallow(ty);
                if t == *ty {
                    return None;
                }
                Some(self.resolve(&t).unwrap_or(t))
            }
            other => other.map(&mut |t| self.resolve(t)),
        }
    }

    /// Every variable replaced by what is known of it.
    pub fn deep(&self, ty: &Ty) -> Ty {
        self.resolve(ty).unwrap_or_else(|| ty.clone())
    }

    pub fn deep_args(&self, a: &Args) -> Args {
        if a.is_empty() {
            return a.clone();
        }
        a.iter().map(|t| self.deep(t)).collect()
    }

    fn set(&mut self, v: u32, to: Slot) {
        let old = std::mem::replace(&mut self.slots[v as usize], to);
        self.log.push((v, old));
        self.bound += 1;
    }

    pub fn mark(&self) -> (usize, usize, u32) {
        (self.log.len(), self.pending.len(), self.bound)
    }

    pub fn undo(&mut self, to: (usize, usize, u32)) {
        while self.log.len() > to.0 {
            let (v, old) = self.log.pop().expect("longer than `to`");
            self.slots[v as usize] = old;
        }
        self.pending.truncate(to.1);
        self.bound = to.2;
    }

    fn occurs(&self, v: u32, ty: &Ty) -> bool {
        ty.any(&|t| match t {
            Ty::Var(o) => {
                *o == v || {
                    let t = self.shallow(t);
                    match t {
                        Ty::Var(o) => o == v,
                        other => self.occurs(v, &other),
                    }
                }
            }
            _ => false,
        })
    }

    // Unification.

    pub fn unify(&mut self, a: &Ty, b: &Ty) -> bool {
        if a == b {
            return true;
        }
        self.deep += 1;
        let ok = self.deep > 60 || self.same(a, b);
        self.deep -= 1;
        ok
    }

    fn all(&mut self, a: &[Ty], b: &[Ty]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| self.unify(a, b))
    }

    fn same(&mut self, a: &Ty, b: &Ty) -> bool {
        let (a, b) = (self.shallow(a), self.shallow(b));
        match (&a, &b) {
            (Ty::Unknown(_), _) | (_, Ty::Unknown(_)) => true,
            (Ty::Var(x), Ty::Var(y)) => {
                if x == y {
                    return true;
                }
                match (self.kind(*x), self.kind(*y)) {
                    (Kind::Any, _) => self.set(*x, Slot::Is(b)),
                    (_, Kind::Any) => self.set(*y, Slot::Is(a)),
                    (k, l) if k == l => self.set(*x, Slot::Is(b)),
                    _ => return false,
                }
                true
            }
            (Ty::Var(v), t) | (t, Ty::Var(v)) => {
                let fits = match (self.kind(*v), t) {
                    (Kind::Any, _) | (_, Ty::Outside(_)) => true,
                    (Kind::Int, Ty::Num(n)) => is_int(*n),
                    (Kind::Float, Ty::Num(n)) => !is_int(*n),
                    _ => false,
                };
                if !fits || self.occurs(*v, t) {
                    return false;
                }
                let t = t.clone();
                self.set(*v, Slot::Is(t));
                true
            }
            (Ty::Outside(_), _) | (_, Ty::Outside(_)) => true,
            (Ty::Assoc(i, x), Ty::Assoc(j, y)) if i == j => {
                let to = self.mark();
                if self.all(x, y) {
                    return true;
                }
                self.undo(to);
                false
            }
            (Ty::Assoc(..), t) | (t, Ty::Assoc(..)) => {
                let assoc = if matches!(a, Ty::Assoc(..)) { &a } else { &b };
                let clean = self.clean(assoc);
                !matches!(clean, Ty::Assoc(..)) && self.unify(&clean, t)
            }
            (Ty::Data(i, x), Ty::Data(j, y)) => i == j && self.all(x, y),
            (Ty::Ref(m, x), Ty::Ref(n, y)) => m == n && self.unify(x, y),
            (Ty::Ptr(m, x), Ty::Ptr(n, y)) => m == n && self.unify(x, y),
            (Ty::Slice(x), Ty::Slice(y))
            | (Ty::Array(x), Ty::Array(y))
            | (Ty::Future(x), Ty::Future(y)) => self.unify(x, y),
            (Ty::Tuple(x), Ty::Tuple(y)) => self.all(x, y),
            (Ty::Fn(i, x), Ty::Fn(j, y)) => i == j && self.all(x, y),
            (Ty::Make(i, v, x), Ty::Make(j, w, y)) => (i, v) == (j, w) && self.all(x, y),
            (Ty::Opaque(i, n, x), Ty::Opaque(j, m, y)) => (i, n) == (j, m) && self.all(x, y),
            (Ty::FnPtr(x, r), Ty::FnPtr(y, s)) => self.all(x, y) && self.unify(r, s),
            (Ty::Closure(x), Ty::Closure(y)) => {
                x.decl == y.decl && self.all(&x.params, &y.params) && self.unify(&x.ret, &y.ret)
            }
            (Ty::Dyn(x), Ty::Dyn(y)) => {
                x.traits.first().map(|t| t.0) == y.traits.first().map(|t| t.0) && {
                    for (p, q) in x.traits.iter().zip(&y.traits) {
                        if p.0 == q.0 && !self.all(&p.1, &q.1) {
                            return false;
                        }
                    }
                    for (id, t) in &x.binds {
                        if let Some(o) = y.binds.iter().find(|b| b.0 == *id) {
                            self.unify(t, &o.1);
                        }
                    }
                    true
                }
            }
            (a, b) => a == b,
        }
    }

    // Traits.

    /// What the bounds say of a type that is only known by them.
    fn bounds_of(&self, ty: &Ty) -> Vec<Pred> {
        let mut out: Vec<Pred> = match ty {
            Ty::Assoc(id, a) => {
                let promised = self.c.promises(*id);
                promised.iter().map(|p| p.subst(a)).collect()
            }
            Ty::Opaque(f, n, a) => {
                let sig = self.c.sig(*f);
                let list = sig.opaques.get(*n as usize);
                list.map(|l| l.iter().map(|p| p.subst(a)).collect())
                    .unwrap_or_default()
            }
            Ty::Dyn(d) => {
                let with = |more: &[Ty]| {
                    let mut all = vec![ty.clone()];
                    all.extend_from_slice(more);
                    args(all)
                };
                let mut out: Vec<Pred> =
                    d.traits.iter().map(|t| Pred::Is(t.0, with(&t.1))).collect();
                for (id, t) in &d.binds {
                    // The arguments of the trait that declares it.
                    let of = self.c.w.assocs[*id as usize].0;
                    let more = d.traits.iter().find(|t| t.0 == of);
                    let n = self.c.trait_params(of).names.len();
                    let mut all =
                        with(more.or(d.traits.first()).map_or(&[][..], |t| &t.1)).to_vec();
                    all.resize(n, Ty::Unknown(Why::Expression));
                    out.push(Pred::Gives(*id, args(all), t.clone()));
                }
                out
            }
            _ => return Vec::new(),
        };
        self.c.elaborate(&mut out);
        out
    }

    /// The trait bounds that say what `ty` can do.
    pub fn bounds(&self, ty: &Ty) -> Vec<(u32, Args)> {
        let known = self.env.iter().filter(|p| match p {
            Pred::Is(_, a) => a.first() == Some(ty),
            Pred::Gives(..) => false,
        });
        let more = self.bounds_of(ty);
        let mut out = Vec::new();
        for p in known.chain(&more) {
            if let Pred::Is(t, a) = p {
                if a.first() == Some(ty) && !out.contains(&(*t, a.clone())) {
                    out.push((*t, a.clone()));
                }
            }
        }
        out
    }

    /// The signature of something that can be called.
    pub fn callable(&mut self, ty: &Ty) -> Option<(Vec<Ty>, Ty)> {
        match ty {
            Ty::Fn(f, a) => {
                let sig = self.c.sig(*f);
                let inputs = sig.inputs.iter().map(|t| t.subst(a)).collect::<Vec<_>>();
                let output = sig.output.as_ref().map_or(unit(), |t| t.subst(a));
                let inputs = inputs.iter().map(|t| self.clean(t)).collect();
                Some((inputs, self.clean(&output)))
            }
            Ty::Make(d, v, a) => {
                let fields = self.c.field_types(*d);
                let inputs = fields.get(*v as usize)?.iter().map(|t| t.subst(a));
                let inputs = inputs.collect::<Vec<_>>();
                let inputs = inputs.iter().map(|t| self.clean(t)).collect();
                Some((inputs, Ty::Data(*d, a.clone())))
            }
            Ty::FnPtr(params, ret) => Some((params.to_vec(), (**ret).clone())),
            Ty::Closure(c) => Some((c.params.clone(), c.ret.clone())),
            _ => None,
        }
    }

    pub fn select(&mut self, t: u32, all: &Args) -> Answer {
        if self.deep > DEEP * 4 {
            return Answer::Maybe;
        }
        self.deep += 4;
        let out = self.selected(t, all);
        self.deep -= 4;
        out
    }

    fn selected(&mut self, t: u32, all: &Args) -> Answer {
        let known = &self.c.known;
        if known.free.contains(&t) {
            return Answer::Yes(Choice::Builtin);
        }
        let Some(first) = all.first() else {
            return Answer::Maybe;
        };
        let mut this = self.shallow(first);
        if let Ty::Assoc(..) = this {
            this = self.clean(&this);
        }
        match &this {
            Ty::Unknown(_) | Ty::Outside(_) => return Answer::Maybe,
            Ty::Var(v) if self.kind(*v) == Kind::Any => return Answer::Maybe,
            _ => {}
        }
        // Bounds first: they hide the impls.
        let mut found: Vec<Args> = Vec::new();
        for i in 0..self.env.len() {
            if let Pred::Is(p, a) = &self.env[i] {
                if *p == t {
                    let a = a.clone();
                    self.try_bound(&a, all, &mut found);
                }
            }
        }
        if matches!(this, Ty::Assoc(..) | Ty::Opaque(..) | Ty::Dyn(_)) {
            for p in self.bounds_of(&this) {
                if let Pred::Is(p, a) = p {
                    if p == t {
                        self.try_bound(&a, all, &mut found);
                    }
                }
            }
        }
        match found.len() {
            0 => {}
            1 => return Answer::Yes(Choice::Bound(found.remove(0))),
            _ => {
                let exact = found
                    .iter()
                    .find(|a| self.deep_args(a) == self.deep_args(all));
                return match exact {
                    Some(a) => Answer::Yes(Choice::Bound(a.clone())),
                    None => Answer::Maybe,
                };
            }
        }
        if known.fns.contains(&t) {
            if let Some((params, _)) = self.callable(&this) {
                let tuple = Ty::Tuple(args(params));
                let to = self.mark();
                let ok = all.get(1).is_none_or(|a| self.unify(a, &tuple));
                self.undo(to);
                return if ok {
                    Answer::Yes(Choice::Builtin)
                } else {
                    Answer::No
                };
            }
        }
        if known.fn_ptr == Some(t) {
            return match this {
                Ty::FnPtr(..) => Answer::Yes(Choice::Builtin),
                _ => Answer::No,
            };
        }
        let declared = |id: Option<u32>| id.map(|i| self.c.w.assocs[i as usize].0);
        if let Ty::Future(_) = this {
            if declared(known.future) == Some(t) || declared(known.into_future) == Some(t) {
                return Answer::Yes(Choice::Builtin);
            }
        }
        if known.copied.contains(&t) {
            match &this {
                Ty::Tuple(many) if many.len() != 1 => return Answer::Yes(Choice::Builtin),
                Ty::Closure(_) | Ty::Fn(..) | Ty::Make(..) | Ty::Array(_) => {
                    return Answer::Yes(Choice::Builtin)
                }
                _ => {}
            }
        }
        self.impls(t, all, &this)
    }

    fn try_bound(&mut self, a: &Args, all: &Args, found: &mut Vec<Args>) {
        let to = self.mark();
        if self.all(a, all) && !found.contains(a) {
            found.push(a.clone());
        }
        self.undo(to);
    }

    fn impls(&mut self, t: u32, all: &Args, this: &Ty) -> Answer {
        let c = self.c;
        let mut lists: Vec<&[u32]> = Vec::new();
        let number = match this {
            Ty::Var(v) => Some(self.kind(*v)),
            _ => None,
        };
        match number {
            Some(Kind::Int) => {
                for n in INTS {
                    lists.extend(c.index.of.get(&(t, Head::Num(n))).map(|v| &v[..]));
                }
            }
            Some(_) => {
                for n in [Num::F64, Num::F32] {
                    lists.extend(c.index.of.get(&(t, Head::Num(n))).map(|v| &v[..]));
                }
            }
            None => {
                if let Some(h) = this.head() {
                    lists.extend(c.index.of.get(&(t, h)).map(|v| &v[..]));
                }
            }
        }
        lists.extend(c.index.any.get(&t).map(|v| &v[..]));
        let (mut found, mut maybe): (Vec<(u32, Args, bool)>, bool) = (Vec::new(), false);
        for i in lists.into_iter().flatten() {
            let to = self.mark();
            if let Some((a, sure)) = self.fits(*i, all) {
                found.push((*i, a, sure));
                maybe |= !sure;
            }
            self.undo(to);
            if found.len() > 1 && number.is_none() && found.len() > 8 {
                break;
            }
        }
        match found.len() {
            0 => {
                // Only the crate of the type or that of an argument of the trait
                // could say more.
                let vague = all[1..].iter().any(|t| {
                    self.deep(t)
                        .any(&|t| matches!(t, Ty::Unknown(_) | Ty::Outside(_)))
                });
                if vague || self.lost(this) {
                    Answer::Maybe
                } else {
                    Answer::No
                }
            }
            1 => {
                let (i, a, _) = found.remove(0);
                Answer::Yes(Choice::Impl(i, a))
            }
            _ => {
                // One that surely holds, where the others only might: the
                // rules of coherence leave no room for both.
                let mut sure = found.iter().filter(|f| f.2);
                match (maybe, sure.next(), sure.next()) {
                    (true, Some(one), None)
                        if !all.iter().any(|t| {
                            self.deep(t)
                                .any(&|t| matches!(t, Ty::Var(_) | Ty::Unknown(_) | Ty::Outside(_)))
                        }) =>
                    {
                        Answer::Yes(Choice::Impl(one.0, one.1.clone()))
                    }
                    _ => Answer::Maybe,
                }
            }
        }
    }

    /// Does impl `i` apply? Its arguments, and whether all its conditions hold.
    fn fits(&mut self, i: u32, all: &Args) -> Option<(Args, bool)> {
        let head = self.c.head(i);
        let (_, of) = head.of.as_ref()?;
        let with = self.fresh_args(&head.params.constant);
        for (want, have) in of.iter().zip(all.iter()) {
            if !self.unify(&want.subst(&with), have) {
                return None;
            }
        }
        let hir = self.c.w.impls[i as usize].hir;
        for (g, t) in hir.iter().flat_map(|h| &h.generics.params).zip(&with) {
            let whole = matches!(self.shallow(t), Ty::Dyn(_) | Ty::Str | Ty::Slice(_));
            if g.sized && !g.constant && whole {
                return None;
            }
        }
        let mut sure = true;
        if self.deep < DEEP * 4 {
            for p in &head.params.preds {
                match p {
                    Pred::Is(t, a) => match self.select(*t, &subst_all(a, &with)) {
                        // An impl for one kind of type may rest on a hidden
                        // trait; one for every type says nothing then.
                        Answer::No
                            if !self.c.index.bare.contains(t)
                                || matches!(head.target, Some(Ty::Param(_))) =>
                        {
                            return None
                        }
                        Answer::No | Answer::Maybe => sure = false,
                        Answer::Yes(_) => {}
                    },
                    Pred::Gives(id, a, ty) => {
                        let a = subst_all(a, &with);
                        match self.project(*id, &a) {
                            Gave::This(t) => {
                                if !self.unify(&t, &ty.subst(&with)) {
                                    return None;
                                }
                            }
                            _ => sure = false,
                        }
                    }
                }
            }
        } else {
            sure = false;
        }
        Some((args(with), sure))
    }

    /// Accept the choice: what it says of variables becomes true.
    pub fn confirm(&mut self, t: u32, all: &Args, choice: &Choice) {
        match choice {
            Choice::Bound(a) => {
                self.all(a, all);
            }
            Choice::Impl(i, with) => {
                let head = self.c.head(*i);
                if let Some((_, of)) = &head.of {
                    for (want, have) in of.iter().zip(all.iter()) {
                        self.unify(&want.subst(with), have);
                    }
                }
                self.require(&head.params.preds, with);
            }
            Choice::Builtin => {
                if self.c.known.fns.contains(&t) {
                    let this = self.shallow(&all[0]);
                    if let (Some((params, _)), Some(a)) = (self.callable(&this), all.get(1)) {
                        self.unify(a, &Ty::Tuple(args(params)));
                    }
                }
            }
        }
    }

    pub fn require(&mut self, preds: &[Pred], with: &[Ty]) {
        for p in preds {
            if let Pred::Is(t, _) = p {
                if self.c.known.free.contains(t) {
                    continue;
                }
            }
            let clean = |s: &mut Self, a: &Args| -> Args { a.iter().map(|t| s.clean(t)).collect() };
            let goal = match p.subst(with) {
                Pred::Is(t, a) => Pred::Is(t, clean(self, &a)),
                Pred::Gives(id, a, t) => Pred::Gives(id, clean(self, &a), self.clean(&t)),
            };
            self.pending.push(goal);
            self.bound += 1;
        }
    }

    /// `<args[0] as Trait>::assoc`
    pub fn project(&mut self, assoc: u32, all: &Args) -> Gave {
        let question = (assoc, self.deep_args(all));
        if self.asked.contains(&question) {
            return Gave::Rigid;
        }
        self.lookups += 1;
        if self.lookups > LOOKUPS {
            return Gave::This(Ty::Unknown(Why::Deep));
        }
        self.asked.push(question);
        let out = self.projected(assoc, all);
        self.asked.pop();
        out
    }

    fn projected(&mut self, assoc: u32, all: &Args) -> Gave {
        let t = self.c.w.assocs[assoc as usize].0;
        let this = self.shallow(&all[0]);
        let this = if let Ty::Assoc(..) = this {
            self.clean(&this)
        } else {
            this
        };
        // What bounds give, before anything else.
        let mut from: Vec<Pred> = Vec::new();
        from.extend(
            self.env
                .iter()
                .filter(|p| matches!(p, Pred::Gives(id, ..) if *id == assoc))
                .cloned(),
        );
        if matches!(this, Ty::Assoc(..) | Ty::Opaque(..) | Ty::Dyn(_)) {
            let more = self.bounds_of(&this);
            from.extend(
                more.into_iter()
                    .filter(|p| matches!(p, Pred::Gives(id, ..) if *id == assoc)),
            );
        }
        for p in from {
            let Pred::Gives(_, a, ty) = p else {
                continue;
            };
            let to = self.mark();
            if self.all(&a, all) {
                return Gave::This(ty);
            }
            self.undo(to);
        }
        let known = &self.c.known;
        if let Ty::Future(t) = &this {
            if Some(assoc) == known.future || Some(assoc) == known.into_future {
                return Gave::This((**t).clone());
            }
        }
        if Some(assoc) == known.output {
            if let Some((params, ret)) = self.callable(&this) {
                if let Some(a) = all.get(1) {
                    self.unify(a, &Ty::Tuple(args(params)));
                }
                return Gave::This(ret);
            }
        }
        match self.select(t, all) {
            Answer::Yes(choice) => {
                self.confirm(t, all, &choice);
                match choice {
                    Choice::Impl(i, with) => {
                        let head = self.c.head(i);
                        match head.types.iter().find(|a| a.0 == assoc) {
                            Some((_, ty)) => Gave::This(ty.subst(&with)),
                            None => Gave::This(Ty::Unknown(Why::Member)),
                        }
                    }
                    Choice::Bound(_) => Gave::Rigid,
                    Choice::Builtin => Gave::This(Ty::Unknown(Why::Expression)),
                }
            }
            Answer::Maybe => match this {
                Ty::Unknown(w) => Gave::This(Ty::Unknown(w)),
                Ty::Outside(_) => Gave::This(Ty::Unknown(Why::LibraryResult)),
                _ => Gave::Later,
            },
            Answer::No => match this {
                Ty::Param(_) | Ty::Assoc(..) => Gave::Rigid,
                _ => Gave::This(Ty::Unknown(Why::Member)),
            },
        }
    }

    /// Associated types replaced by what they are, or by a variable to find.
    pub fn clean(&mut self, ty: &Ty) -> Ty {
        self.cleaned(ty, 0).unwrap_or_else(|| ty.clone())
    }

    fn cleaned(&mut self, ty: &Ty, deep: u32) -> Option<Ty> {
        if let Ty::Assoc(id, a) = ty {
            if deep > 12 {
                return Some(Ty::Unknown(Why::Deep));
            }
            let inner: Args = a
                .iter()
                .map(|t| self.cleaned(t, deep + 1).unwrap_or_else(|| t.clone()))
                .collect();
            return match self.project(*id, &inner) {
                Gave::This(t) => Some(self.cleaned(&t, deep + 1).unwrap_or(t)),
                Gave::Rigid => (inner != *a).then_some(Ty::Assoc(*id, inner)),
                Gave::Later => {
                    let v = self.fresh();
                    self.pending.push(Pred::Gives(*id, inner, v.clone()));
                    self.bound += 1;
                    Some(v)
                }
            };
        }
        if !ty.any(&|t| matches!(t, Ty::Assoc(..))) {
            return None;
        }
        ty.map(&mut |t| self.cleaned(t, deep))
    }

    /// Nothing known, or a reference to that.
    pub fn lost(&self, ty: &Ty) -> bool {
        match self.shallow(ty) {
            Ty::Unknown(_) | Ty::Outside(_) => true,
            Ty::Ref(_, t) => self.lost(&t),
            _ => false,
        }
    }

    fn is_open(&self, ty: &Ty) -> bool {
        matches!(self.shallow(ty), Ty::Var(v) if self.kind(v) == Kind::Any)
    }

    /// Look again at what was asked, now that more is known.
    pub fn settle(&mut self) {
        let mut rounds = 0;
        while self.settled != self.bound && !self.pending.is_empty() && rounds < 24 {
            self.settled = self.bound;
            rounds += 1;
            let goals = std::mem::take(&mut self.pending);
            let mut kept = Vec::with_capacity(goals.len());
            for goal in goals {
                let done = match &goal {
                    Pred::Is(t, a) => {
                        if self.is_open(&a[0]) {
                            false
                        } else {
                            match self.select(*t, a) {
                                Answer::Yes(choice) => {
                                    self.confirm(*t, a, &choice);
                                    true
                                }
                                Answer::Maybe => {
                                    matches!(self.shallow(&a[0]), Ty::Unknown(_) | Ty::Outside(_))
                                }
                                Answer::No => true,
                            }
                        }
                    }
                    Pred::Gives(id, a, ty) => {
                        if self.is_open(&a[0]) {
                            false
                        } else {
                            match self.project(*id, a) {
                                Gave::This(t) => {
                                    let t = self.clean(&t);
                                    self.unify(&t, ty);
                                    true
                                }
                                Gave::Rigid => {
                                    self.unify(ty, &Ty::Assoc(*id, a.clone()));
                                    true
                                }
                                Gave::Later => false,
                            }
                        }
                    }
                };
                if !done {
                    kept.push(goal);
                }
            }
            kept.append(&mut self.pending);
            self.pending = kept;
        }
        self.settled = self.bound;
    }

    /// Numbers nobody said more about.
    pub fn default_numbers(&mut self) {
        for v in 0..self.slots.len() as u32 {
            match self.slots[v as usize] {
                Slot::Free(Kind::Int) => self.set(v, Slot::Is(Ty::Num(Num::I32))),
                Slot::Free(Kind::Float) => self.set(v, Slot::Is(Ty::Num(Num::F64))),
                _ => {}
            }
        }
    }

    pub fn array(of: Ty) -> Ty {
        Ty::Array(Arc::new(of))
    }
}
