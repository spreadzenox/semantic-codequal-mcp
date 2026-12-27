//! The types inside one function, and what each call reaches.
use super::hir::{BinOp, Body, Expr, ExprId, Lit, Num, Pat, PatId, Path, Stmt, Written, NO};
use super::sigs::{plain, variant_hir, Checker, Lower, Member};
use super::solve::{is_int, Answer, Choice, Gave, Kind, Solver};
use super::ty::*;
use super::world::*;
use crate::link::Why;
use crate::unit::Name;
use std::sync::Arc;

/// What a call reaches, before its types are all known.
#[derive(Clone, Debug)]
pub enum Reach {
    /// Function and its type arguments.
    Fn(u32, Args),
    Make(u32, u32),
    /// Unit and function of a closure.
    Closure(u32, u32),
    Macro(u32),
    Outside(Name),
    Unknown(Why),
}

pub struct Found {
    pub site: u32,
    pub reach: Reach,
    /// The receiver is not known, one trait in scope has this method.
    pub likely: bool,
}

/// A method called on a type that is not known yet.
struct Later {
    site: u32,
    on: Ty,
    name: Name,
    given: Vec<Ty>,
    args: Vec<Ty>,
    out: Ty,
    module: u32,
}

struct Loop {
    label: Option<Name>,
    out: Ty,
    /// `loop` and labelled blocks give what `break` carries.
    valued: bool,
    broken: bool,
    /// A labelled block: only `break 'label` leaves it.
    block: bool,
}

struct Pick {
    f: u32,
    args: Args,
    /// The receiver as the method takes it.
    this: Ty,
}

pub struct Infer<'c, 'p> {
    pub s: Solver<'c, 'p>,
    c: &'c Checker<'p>,
    unit: u32,
    body: &'p Body,
    lower: Lower<'c, 'p>,
    locals: Vec<Ty>,
    returns: Vec<Ty>,
    loops: Vec<Loop>,
    pub found: Vec<Found>,
    later: Vec<Later>,
    /// Methods asked of variables whose type stays unknown.
    asked_of: Vec<(Holder, Name, u32)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Holder {
    Local(u32),
    Var(u32),
}

/// What macros of libraries give, by name.
fn macro_gives(name: &str) -> Option<&'static str> {
    Some(match name {
        "format" => "alloc.string.String",
        "println" | "eprintln" | "print" | "eprint" | "trace" | "debug" | "info" | "warn"
        | "error" | "log" | "assert" | "assert_eq" | "assert_ne" | "debug_assert"
        | "debug_assert_eq" | "debug_assert_ne" | "event" | "assert_matches" => "()",
        "panic" | "todo" | "unimplemented" | "unreachable" | "bail" | "compile_error" => "!",
        "stringify" | "concat" | "env" | "file" | "module_path" | "include_str" => "&str",
        "option_env" => "Option<&str>",
        "line" | "column" => "u32",
        "cfg" | "matches" => "bool",
        "include_bytes" => "&[u8]",
        "format_args" => "core.fmt.Arguments",
        "anyhow" | "format_err" => "anyhow.Error",
        "eyre" => "eyre.Report",
        "json" => "serde_json.Value",
        "quote" | "quote_spanned" => "proc_macro2.TokenStream",
        "span" | "info_span" | "debug_span" | "trace_span" | "warn_span" | "error_span" => {
            "tracing.Span"
        }
        _ => return None,
    })
}

impl<'c, 'p> Infer<'c, 'p> {
    pub fn new(c: &'c Checker<'p>, unit: u32, body: &'p Body, lower: Lower<'c, 'p>) -> Self {
        Self {
            s: Solver::new(c),
            c,
            unit,
            body,
            lower,
            locals: Vec::new(),
            returns: Vec::new(),
            loops: Vec::new(),
            found: Vec::new(),
            later: Vec::new(),
            asked_of: Vec::new(),
        }
    }

    /// The body of function `f`.
    pub fn function(&mut self, f: u32) {
        let sig = self.c.sig(f);
        self.assume(&sig.params.preds);
        let output = match &sig.output {
            Some(Ty::Future(t)) if self.c.w.fns[f as usize].hir.is_async => (**t).clone(),
            Some(t) => t.clone(),
            None => Ty::Unknown(Why::Deep),
        };
        // Inside, `impl Trait` is whatever is returned.
        let output = self.open(&output);
        self.start();
        for (i, p) in self.body.params.iter().enumerate() {
            let ty = sig.inputs.get(i).cloned();
            let ty = ty.unwrap_or(Ty::Unknown(Why::Parameter));
            let ty = self.s.clean(&ty);
            self.bind(*p, &ty, None);
        }
        self.returns.push(output.clone());
        let ty = self.expr(self.body.root, Some(&output));
        self.coerce(&ty, &output);
        self.finish();
    }

    fn open(&mut self, ty: &Ty) -> Ty {
        fn go(s: &mut Solver<'_, '_>, ty: &Ty) -> Option<Ty> {
            if let Ty::Opaque(f, n, a) = ty {
                let v = s.fresh();
                let sig = s.c.sig(*f);
                // The bounds are goals about the hidden type.
                let preds = sig.opaques.get(*n as usize).cloned().unwrap_or_default();
                for p in preds {
                    let hide = |t: &Ty| -> Ty {
                        fn put(t: &Ty, from: &Ty, to: &Ty) -> Option<Ty> {
                            if t == from {
                                return Some(to.clone());
                            }
                            t.map(&mut |t| put(t, from, to))
                        }
                        let t = t.subst(a);
                        put(&t, ty, &v).unwrap_or(t)
                    };
                    let p = match &p {
                        Pred::Is(t, a) => Pred::Is(*t, a.iter().map(hide).collect()),
                        Pred::Gives(id, a, t) => {
                            Pred::Gives(*id, a.iter().map(hide).collect(), hide(t))
                        }
                    };
                    s.require(&[p], &[]);
                }
                return Some(v);
            }
            ty.map(&mut |t| go(s, t))
        }
        let ty = go(&mut self.s, ty).unwrap_or_else(|| ty.clone());
        self.s.clean(&ty)
    }

    /// The value of a constant.
    pub fn constant(&mut self, ty: &Ty) {
        self.start();
        self.returns.push(Ty::Unknown(Why::Expression));
        let ty = self.s.clean(ty);
        let got = self.expr(self.body.root, Some(&ty));
        self.coerce(&got, &ty);
        self.finish();
    }

    pub fn assume(&mut self, preds: &[Pred]) {
        let mut env = preds.to_vec();
        self.c.elaborate(&mut env);
        self.s.env = env;
        // `T::Item == u8` may be written about the item of another bound.
        let env = self.s.env.clone();
        self.s.env = env
            .iter()
            .map(|p| match p {
                Pred::Is(t, a) => Pred::Is(*t, a.iter().map(|t| self.s.clean(t)).collect()),
                Pred::Gives(..) => p.clone(),
            })
            .collect();
    }

    fn start(&mut self) {
        for _ in 0..self.body.locals {
            let v = self.s.fresh();
            self.locals.push(v);
        }
    }

    fn finish(&mut self) {
        self.s.settle();
        self.catch_up();
        self.s.default_numbers();
        self.s.settle();
        self.catch_up();
        for l in std::mem::take(&mut self.later) {
            let on = self.s.shallow(&l.on);
            let why = match on {
                Ty::Unknown(w) => w,
                _ => Why::Expression,
            };
            if let Ty::Var(v) = on {
                self.asked_of.push((Holder::Var(v), l.name.clone(), l.site));
            }
            self.guess(l.site, &l.name, l.module, why);
        }
        self.recognise();
    }

    /// A variable nobody gave a type to, but whose methods, taken together,
    /// belong to one type of the project only.
    fn recognise(&mut self) {
        let mut asked = std::mem::take(&mut self.asked_of);
        while let Some((holder, ..)) = asked.first().cloned() {
            let (mine, rest): (Vec<_>, Vec<_>) = asked.into_iter().partition(|a| a.0 == holder);
            asked = rest;
            let mut names: Vec<&Name> = mine.iter().map(|m| &m.1).collect();
            names.sort_unstable();
            names.dedup();
            let index = &self.c.index;
            let Some(first) = names.first().filter(|_| names.len() > 1) else {
                continue;
            };
            let mut heads = index.owners.get(*first).into_iter().flatten().filter(|h| {
                let own = &index.own[*h];
                let ours = matches!(h, Head::Data(d) if {
                    let unit = self.c.w.datas[*d as usize].unit;
                    !self.c.w.units[unit as usize].library
                });
                ours && names.iter().all(|n| own.contains_key(*n))
            });
            let (Some(head), None) = (heads.next(), heads.next()) else {
                continue;
            };
            for (_, name, site) in &mine {
                if let [(_, Member::Fn(f))] = index.own[head][name].as_slice() {
                    let n = self.c.sig(*f).params.names.len();
                    self.found.push(Found {
                        site: *site,
                        reach: Reach::Fn(*f, vec![Ty::Unknown(Why::Expression); n].into()),
                        likely: true,
                    });
                }
            }
        }
    }

    /// Methods whose receiver has become known.
    fn catch_up(&mut self) -> bool {
        let mut any = false;
        loop {
            let ready = self.later.iter().position(|l| !self.open_ended(&l.on));
            let Some(at) = ready else {
                return any;
            };
            any = true;
            let l = self.later.remove(at);
            let module = std::mem::replace(&mut self.lower.module, l.module);
            let on = self.s.shallow(&l.on);
            let out = self.method_on(l.site, &on, &l.name, &l.given);
            if let Some((inputs, out)) = out {
                for (have, want) in l.args.iter().zip(inputs.iter()) {
                    self.coerce(have, want);
                }
                self.s.unify(&out, &l.out);
            }
            self.lower.module = module;
            self.s.settle();
        }
    }

    /// Nothing is known of what `ty` is, or of what it refers to.
    fn open_ended(&self, ty: &Ty) -> bool {
        match self.s.shallow(ty) {
            Ty::Var(v) => self.s.kind(v) == Kind::Any,
            Ty::Ref(_, t) => self.open_ended(&t),
            _ => false,
        }
    }

    /// `known`, through references.
    fn reached(&mut self, ty: &Ty) -> Ty {
        match self.known(ty) {
            Ty::Ref(m, t) => self.reached(&t).reference(m),
            t => t,
        }
    }

    fn known(&mut self, ty: &Ty) -> Ty {
        let t = self.s.shallow(ty);
        if !matches!(t, Ty::Var(v) if self.s.kind(v) == Kind::Any) {
            return t;
        }
        self.s.settle();
        let t = self.s.shallow(ty);
        if matches!(t, Ty::Var(v) if self.s.kind(v) == Kind::Any) && self.catch_up() {
            return self.s.shallow(ty);
        }
        t
    }

    fn written(&mut self, w: &Written) -> Ty {
        self.lower.hole = Some(self.s.next());
        let ty = self.lower.ty(w);
        let upto = self.lower.hole.take().unwrap_or(0);
        self.s.grow(upto);
        self.s.clean(&ty)
    }

    fn data_of(&self, d: Option<u32>, of: Vec<Ty>) -> Ty {
        let Some(d) = d else {
            return Ty::Unknown(Why::LibraryResult);
        };
        let params = self.c.data_params(d);
        let mut all = of;
        for default in params.defaults.iter().skip(all.len()) {
            let next = default
                .as_ref()
                .map_or(Ty::Unknown(Why::Expression), |t| t.subst(&all));
            all.push(next);
        }
        Ty::Data(d, args(all))
    }

    /// A type of a library by its path.
    fn library(&mut self, path: &str) -> Ty {
        match path {
            "()" => unit(),
            "!" => Ty::Never,
            "&str" => Ty::Str.reference(false),
            "Option<&str>" => self.data_of(self.c.known.option, vec![Ty::Str.reference(false)]),
            "&[u8]" => Ty::Slice(Ty::Num(Num::U8).into()).reference(false),
            "u32" | "bool" => plain(path),
            _ => match self.c.w.known(path) {
                Some(Def::Data(d)) => self.data_of(Some(d), Vec::new()),
                _ => Ty::Outside(path.into()),
            },
        }
    }

    // Coercions.

    /// A value of type `from` where `to` is asked.
    fn coerce(&mut self, from: &Ty, to: &Ty) {
        let (from, to) = (self.s.shallow(from), self.s.shallow(to));
        match (&from, &to) {
            (Ty::Never, _) => {}
            (Ty::Ref(_, a), Ty::Ref(_, b)) => {
                let (x, y) = (self.s.shallow(a), self.s.shallow(b));
                if matches!(y, Ty::Var(_)) || matches!(x, Ty::Var(_)) {
                    self.s.unify(&x, &y);
                    return;
                }
                self.reborrow(&x, &y);
            }
            (Ty::Ref(_, a), Ty::Ptr(_, b)) => self.reborrow(a, b),
            (Ty::Data(d, x), Ty::Data(e, y)) if d == e => {
                // `Box<T>` to `Box<dyn Trait>`
                let (Some(a), Some(b)) = (x.first(), y.first()) else {
                    return;
                };
                let (a, b) = (self.s.shallow(a), self.s.shallow(b));
                match (&a, &b) {
                    (Ty::Dyn(_), Ty::Dyn(_)) => {
                        self.s.unify(&from, &to);
                    }
                    (Ty::Var(_), Ty::Dyn(_)) => {}
                    (Ty::Closure(_), Ty::Dyn(d)) => self.closure_as(&a, d),
                    (_, Ty::Dyn(_)) => {}
                    (Ty::Array(p), Ty::Slice(q)) => {
                        self.s.unify(p, q);
                    }
                    _ => {
                        self.s.unify(&from, &to);
                    }
                }
            }
            (Ty::Fn(..) | Ty::Make(..) | Ty::Closure(_), Ty::FnPtr(params, ret)) => {
                if let Some((have, out)) = self.s.callable(&from) {
                    for (h, w) in have.iter().zip(params.iter()) {
                        self.s.unify(h, w);
                    }
                    self.s.unify(&out, ret);
                }
            }
            _ => {
                self.s.unify(&from, &to);
            }
        }
    }

    fn closure_as(&mut self, closure: &Ty, as_: &Dyn) {
        let Some((params, ret)) = self.s.callable(closure) else {
            return;
        };
        if let Some((t, more)) = as_.traits.first() {
            if self.c.known.fns.contains(t) {
                if let Some(a) = more.first() {
                    self.s.unify(a, &Ty::Tuple(args(params)));
                }
                if let Some((_, out)) = as_.binds.first() {
                    self.s.unify(&ret, out);
                }
            }
        }
    }

    /// `&from` where `&to` is asked: through `Deref` when they differ.
    fn reborrow(&mut self, from: &Ty, to: &Ty) {
        let to = self.s.shallow(to);
        let mut at = self.s.shallow(from);
        for _ in 0..8 {
            match (&at, &to) {
                (Ty::Array(a), Ty::Slice(b)) => {
                    self.s.unify(a, b);
                    return;
                }
                (Ty::Dyn(_), Ty::Dyn(_)) => break,
                (Ty::Closure(_), Ty::Dyn(d)) => {
                    let d = d.clone();
                    return self.closure_as(&at.clone(), &d);
                }
                (_, Ty::Dyn(_)) => return,
                _ => {}
            }
            let same = match (at.head(), to.head()) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            };
            if same {
                break;
            }
            match self.derefed(&at) {
                Some(next) => at = next,
                None => return,
            }
        }
        self.s.unify(&at, &to);
    }

    /// `*ty`
    fn derefed(&mut self, ty: &Ty) -> Option<Ty> {
        match self.known(ty) {
            Ty::Ref(_, t) | Ty::Ptr(_, t) => Some(self.known(&t)),
            Ty::Unknown(_)
            | Ty::Outside(_)
            | Ty::Var(_)
            | Ty::Num(_)
            | Ty::Str
            | Ty::Slice(_)
            | Ty::Array(_)
            | Ty::Tuple(_)
            | Ty::Bool
            | Ty::Char => None,
            t @ Ty::Data(d, _) => {
                let (deref, target) = self.c.known.deref?;
                if !self.c.index.of.contains_key(&(deref, Head::Data(d))) {
                    return None;
                }
                self.gives(target, vec![t])
            }
            t => {
                let (deref, target) = self.c.known.deref?;
                if !self.s.bounds(&t).iter().any(|b| b.0 == deref) {
                    return None;
                }
                self.gives(target, vec![t])
            }
        }
    }

    /// `<of[0] as Trait<of[1..]>>::assoc`, if it is known now.
    fn gives(&mut self, assoc: u32, of: Vec<Ty>) -> Option<Ty> {
        let a = args(of);
        match self.s.project(assoc, &a) {
            Gave::This(t) => {
                let t = self.s.clean(&t);
                Some(self.s.shallow(&t))
            }
            Gave::Rigid => Some(Ty::Assoc(assoc, a)),
            Gave::Later => None,
        }
    }

    /// The same, found later if it must be.
    fn asked(&mut self, assoc: Option<u32>, of: Vec<Ty>) -> Ty {
        let Some(assoc) = assoc else {
            return Ty::Unknown(Why::LibraryResult);
        };
        let v = Ty::Assoc(assoc, args(of));
        self.s.clean(&v)
    }

    // Patterns.

    /// `by` is how the value is borrowed, when it is matched through a reference.
    fn bind(&mut self, p: PatId, ty: &Ty, by: Option<bool>) {
        let body = self.body;
        let pat = &body.pats[p as usize];
        let (mut ty, mut by) = (self.s.shallow(ty), by);
        if !matches!(pat, Pat::Any | Pat::Bind(..) | Pat::Ref(_) | Pat::Or(_)) {
            ty = self.known(&ty);
            while let Ty::Ref(m, inner) = &ty {
                if matches!(pat, Pat::Value(e) if matches!(body.exprs[*e as usize], Expr::Lit(Lit::Str | Lit::ByteStr)))
                {
                    break;
                }
                by = Some(by.unwrap_or(true) && *m);
                let inner = (**inner).clone();
                ty = self.known(&inner);
            }
        }
        match pat {
            Pat::Any => {}
            Pat::Bind(l, by_ref, sub) => {
                let local = self.locals[*l as usize].clone();
                let held = match (by, by_ref) {
                    (Some(m), _) => ty.clone().reference(m),
                    (None, true) => ty.clone().reference(false),
                    _ => ty.clone(),
                };
                self.s.unify(&local, &held);
                if let Some(s) = sub {
                    self.bind(*s, &ty, by);
                }
            }
            Pat::Or(many) => {
                for p in many {
                    self.bind(*p, &ty, by);
                }
            }
            Pat::Ref(p) => {
                let inner = match self.known(&ty) {
                    Ty::Ref(_, t) => (*t).clone(),
                    Ty::Var(_) => {
                        let t = self.s.fresh();
                        self.s.unify(&ty, &t.clone().reference(false));
                        t
                    }
                    Ty::Unknown(w) => Ty::Unknown(w),
                    _ => Ty::Unknown(Why::Expression),
                };
                self.bind(*p, &inner, None);
            }
            Pat::Tuple(before, after) => {
                let n = before.len() + after.as_ref().map_or(0, Vec::len);
                if let (Ty::Var(_), None) = (&ty, after) {
                    let parts = (0..n).map(|_| self.s.fresh()).collect();
                    self.s.unify(&ty, &Ty::Tuple(args(parts)));
                    ty = self.s.shallow(&ty);
                }
                let parts = match &ty {
                    Ty::Tuple(a) => a.to_vec(),
                    _ => Vec::new(),
                };
                self.bind_parts(before, after.as_deref(), &parts, by, &ty);
            }
            Pat::TupleStruct(path, before, after) => {
                let fields = self.pattern_fields(path, &ty);
                self.bind_parts(before, after.as_deref(), &fields, by, &ty);
            }
            Pat::Struct(path, fields) => {
                let found = self.variant_of(path, &ty);
                for (name, p) in fields {
                    let held = match &found {
                        Some((d, v, a)) => self.field_of(*d, *v, a, name),
                        None => None,
                    };
                    let held = held.unwrap_or_else(|| self.lost(&ty));
                    self.bind(*p, &held, by);
                }
            }
            Pat::Path(path) => {
                if let Some((t, _)) = self.value(path) {
                    if matches!(t, Ty::Data(..)) {
                        self.s.unify(&t, &ty);
                    }
                }
            }
            Pat::Slice(many) => {
                let of = match &ty {
                    Ty::Slice(t) | Ty::Array(t) => (**t).clone(),
                    _ => self.lost(&ty),
                };
                for (p, rest) in many {
                    if *rest {
                        self.bind(*p, &Ty::Slice(of.clone().into()), by);
                    } else {
                        self.bind(*p, &of, by);
                    }
                }
            }
            Pat::Value(e) => {
                let t = self.expr(*e, Some(&ty));
                self.s.unify(&t, &ty);
            }
        }
    }

    fn lost(&self, of: &Ty) -> Ty {
        Ty::Unknown(match of {
            Ty::Unknown(w) => *w,
            Ty::Outside(_) => Why::LibraryResult,
            _ => Why::Expression,
        })
    }

    fn bind_parts(
        &mut self,
        before: &[PatId],
        after: Option<&[PatId]>,
        parts: &[Ty],
        by: Option<bool>,
        whole: &Ty,
    ) {
        for (i, p) in before.iter().enumerate() {
            let ty = parts.get(i).cloned().unwrap_or_else(|| self.lost(whole));
            self.bind(*p, &ty, by);
        }
        let after = after.unwrap_or(&[]);
        for (i, p) in after.iter().enumerate() {
            let at = (parts.len() + i).checked_sub(after.len());
            let ty = at.and_then(|a| parts.get(a)).cloned();
            let ty = ty.unwrap_or_else(|| self.lost(whole));
            self.bind(*p, &ty, by);
        }
    }

    /// The variant a pattern names, matched against `ty`.
    fn variant_of(&mut self, path: &Path, ty: &Ty) -> Option<(u32, u32, Args)> {
        let (d, v, a) = self.variant(path)?;
        self.s.unify(&Ty::Data(d, a.clone()), ty);
        Some((d, v, a))
    }

    fn pattern_fields(&mut self, path: &Path, ty: &Ty) -> Vec<Ty> {
        let Some((d, v, a)) = self.variant_of(path, ty) else {
            return Vec::new();
        };
        let fields = self.c.field_types(d);
        let Some(fields) = fields.get(v as usize) else {
            return Vec::new();
        };
        let fields: Vec<Ty> = fields.iter().map(|t| t.subst(&a)).collect();
        fields.iter().map(|t| self.s.clean(t)).collect()
    }

    fn field_of(&mut self, d: u32, v: u32, a: &Args, name: &str) -> Option<Ty> {
        let hir = variant_hir(&self.c.w, d, v);
        let at = hir.fields.iter().position(|f| *f.0 == *name)?;
        let ty = self.c.field_types(d).get(v as usize)?.get(at)?.subst(a);
        Some(self.s.clean(&ty))
    }

    /// The struct or variant `path` names, with new type arguments.
    fn variant(&mut self, path: &Path) -> Option<(u32, u32, Args)> {
        let single = path.single().map(|n| &**n);
        if path.of.is_none() && path.segs.first().is_some_and(|s| &*s.name == "Self") {
            let this = self.lower.this.clone()?;
            let this = self.s.clean(&this);
            let Ty::Data(d, a) = this else {
                return None;
            };
            if single.is_some() {
                return Some((d, 0, a));
            }
            return match self.c.w.variant(d, path.last()) {
                Some(Def::Variant(d, v)) => Some((d, v, a)),
                _ => None,
            };
        }
        let f = self
            .c
            .w
            .path(self.lower.module, path, Space::Type, false)
            .filter(|f| f.used == path.segs.len());
        let of = |r: &mut Self, d: u32, at: usize| {
            let given = path.segs[at].args.clone();
            let ty = r.data_given(d, &given);
            match ty {
                Ty::Data(_, a) => a,
                _ => Args::default(),
            }
        };
        match f.map(|f| f.def) {
            Some(Def::Data(d)) if !self.c.w.datas[d as usize].hir.is_enum => {
                let a = of(self, d, path.segs.len() - 1);
                Some((d, 0, a))
            }
            Some(Def::Variant(d, v)) => {
                let last = path.segs.len() - 1;
                let at = if path.segs[last].args.is_empty() && last > 0 {
                    last - 1
                } else {
                    last
                };
                let a = of(self, d, at);
                Some((d, v, a))
            }
            Some(Def::Alias(_)) => {
                let ty = self.expression_type(path);
                match self.s.shallow(&ty) {
                    Ty::Data(d, a) if !self.c.w.datas[d as usize].hir.is_enum => Some((d, 0, a)),
                    _ => None,
                }
            }
            _ => {
                // `use E::*` puts variants among the values only.
                let f = self
                    .c
                    .w
                    .path(self.lower.module, path, Space::Value, false)?;
                match f.def {
                    Def::Variant(d, v) if f.used == path.segs.len() => {
                        let a = of(self, d, path.segs.len() - 1);
                        Some((d, v, a))
                    }
                    _ => {
                        // `Alias::Variant`
                        let mut up = path.clone();
                        let last = up.segs.pop()?;
                        if up.segs.is_empty() {
                            return None;
                        }
                        let ty = self.expression_type(&up);
                        match self.s.shallow(&ty) {
                            Ty::Data(d, a) => match self.c.w.variant(d, &last.name)? {
                                Def::Variant(d, v) => Some((d, v, a)),
                                _ => None,
                            },
                            _ => None,
                        }
                    }
                }
            }
        }
    }

    fn data_given(&mut self, d: u32, given: &[Written]) -> Ty {
        self.lower.hole = Some(self.s.next());
        self.lower.expression = given.is_empty();
        let ty = self.lower.data(d, given);
        self.lower.expression = false;
        let upto = self.lower.hole.take().unwrap_or(0);
        self.s.grow(upto);
        self.s.clean(&ty)
    }

    /// The type a path names, arguments left out to be inferred.
    fn expression_type(&mut self, path: &Path) -> Ty {
        self.lower.hole = Some(self.s.next());
        self.lower.expression = path.segs.iter().all(|s| s.args.is_empty());
        let ty = self.lower.ty(&Written::Path(Box::new(path.clone())));
        self.lower.expression = false;
        let upto = self.lower.hole.take().unwrap_or(0);
        self.s.grow(upto);
        self.s.clean(&ty)
    }

    // Paths used as values.

    /// Type of a value named by a path, and what calling it reaches.
    fn value(&mut self, path: &Path) -> Option<(Ty, Reach)> {
        let lost = |w: Why| Some((Ty::Unknown(w), Reach::Unknown(w)));
        let last = path.segs.last()?;
        if let Some(of) = &path.of {
            let upto = of.1 as usize;
            let this = self.written(&of.0);
            if upto > 0 {
                self.lower.hole = Some(self.s.next());
                self.lower.expression = true;
                let of = self.lower.a_trait(&this, path, upto);
                self.lower.expression = false;
                let to = self.lower.hole.take().unwrap_or(0);
                self.s.grow(to);
                let Some((t, a)) = of else {
                    let names: Vec<_> = path.segs.iter().map(|s| &*s.name).collect();
                    return Some((
                        Ty::Unknown(Why::LibraryResult),
                        Reach::Outside(names.join(".").into()),
                    ));
                };
                return self.of_trait(t, a, &last.name, &last.args);
            }
            let this = path.segs[..path.segs.len() - 1]
                .iter()
                .fold(this, |t, _| self.lost(&t));
            return self.related(&this, &last.name, &last.args);
        }
        let first = &*path.segs[0].name;
        if path.segs.len() == 1 {
            if first == "Self" {
                let this = self.lower.this.clone()?;
                let this = self.s.clean(&this);
                let Ty::Data(d, a) = this else {
                    return lost(Why::Expression);
                };
                return Some(self.made(d, 0, a));
            }
            if self.lower.param(first).is_some() {
                // A constant parameter.
                return Some((Ty::Num(Num::Usize), Reach::Unknown(Why::Value)));
            }
        } else if !path.global && (first == "Self" || self.lower.param(first).is_some()) {
            let mut up = path.clone();
            up.segs.pop();
            let ty = self.expression_type(&up);
            return self.related(&ty, &last.name, &last.args);
        }
        let Some(f) = self.c.w.path(self.lower.module, path, Space::Value, false) else {
            // `$f(1)` in a macro: whatever its caller gives.
            if first.starts_with('$') && first != "$crate" {
                return Some((Ty::Unknown(Why::Parameter), Reach::Unknown(Why::Value)));
            }
            return lost(Why::Name);
        };
        let whole = f.used == path.segs.len();
        match f.def {
            Def::Outside(n) => Some((Ty::Unknown(Why::LibraryResult), Reach::Outside(n))),
            Def::Fn(id) if whole => {
                let a = self.fn_args(id, Vec::new(), &last.args);
                Some((Ty::Fn(id, a.clone()), Reach::Fn(id, a)))
            }
            Def::Const(id) if whole => {
                let ty = self.c.const_type(id);
                let ty = self.s.clean(&ty);
                Some((ty, Reach::Unknown(Why::Value)))
            }
            Def::Variant(d, v) if whole => {
                let n = path.segs.len();
                let own = if last.args.is_empty() && n > 1 && self.c.w.datas[d as usize].hir.is_enum
                {
                    &path.segs[n - 2].args
                } else {
                    &last.args
                };
                let ty = self.data_given(d, own);
                let Ty::Data(d, a) = ty else {
                    return lost(Why::Expression);
                };
                Some(self.made(d, v, a))
            }
            Def::Trait(t) if f.used + 1 == path.segs.len() => {
                let this = self.s.fresh();
                self.lower.hole = Some(self.s.next());
                self.lower.expression = true;
                let of = self.lower.a_trait(&this, path, f.used);
                self.lower.expression = false;
                let to = self.lower.hole.take().unwrap_or(0);
                self.s.grow(to);
                let a = of.map_or_else(|| args(vec![this]), |o| o.1);
                self.of_trait(t, a, &last.name, &last.args)
            }
            Def::Data(_) | Def::Alias(_) | Def::Plain(_) if f.used < path.segs.len() => {
                let mut up = path.clone();
                up.segs.pop();
                let ty = self.expression_type(&up);
                self.related(&ty, &last.name, &last.args)
            }
            Def::Alias(_) => {
                let ty = self.expression_type(path);
                match self.s.shallow(&ty) {
                    Ty::Data(d, a) => Some(self.made(d, 0, a)),
                    t => {
                        let t = self.lost(&t);
                        Some((t, Reach::Unknown(Why::Expression)))
                    }
                }
            }
            _ => lost(Why::Name),
        }
    }

    /// `Some`, `None`, `Point`: a function of its fields or the value itself.
    fn made(&mut self, d: u32, v: u32, a: Args) -> (Ty, Reach) {
        let hir = variant_hir(&self.c.w, d, v);
        let ty = if hir.tuple {
            Ty::Make(d, v, a)
        } else {
            Ty::Data(d, a)
        };
        (ty, Reach::Make(d, v))
    }

    /// The type arguments of a call of `f`: its owner's, then its own.
    fn fn_args(&mut self, f: u32, outer: Vec<Ty>, given: &[Written]) -> Args {
        let sig = self.c.sig(f);
        let n = sig.params.outer;
        let mut all = outer;
        if all.len() < n {
            let more = self.s.fresh_args(&sig.params.constant[all.len()..n]);
            all.extend(more);
        }
        let own = &sig.params.constant[n.min(sig.params.constant.len())..];
        for (i, constant) in own.iter().enumerate() {
            let ty = match given.get(i) {
                Some(w) if !*constant => self.written(w),
                _ if *constant => Ty::Unknown(Why::Expression),
                _ => self.s.fresh(),
            };
            all.push(ty);
        }
        let all = args(all);
        self.s.require(&sig.params.preds, &all);
        all
    }

    /// Function or constant `name` of trait `t`.
    fn of_trait(&mut self, t: u32, a: Args, name: &str, given: &[Written]) -> Option<(Ty, Reach)> {
        let mut at = vec![(t, a)];
        let mut next = 0;
        while next < at.len() && at.len() < 40 {
            let (t, a) = at[next].clone();
            next += 1;
            let def = &self.c.w.traits[t as usize];
            if let Some(f) = def.fns.iter().find(|f| **self.c.fn_name(**f) == *name) {
                let all = self.fn_args(*f, a.to_vec(), given);
                return Some((Ty::Fn(*f, all.clone()), Reach::Fn(*f, all)));
            }
            let consts = def.consts.iter();
            if let Some(c) = consts
                .copied()
                .find(|c| self.c.w.consts[*c as usize].name == name)
            {
                let ty = self.c.const_type(c).subst(&a);
                return Some((self.s.clean(&ty), Reach::Unknown(Why::Value)));
            }
            for (s, b) in self.c.supers(t).iter() {
                at.push((*s, subst_all(b, &a)));
            }
        }
        Some((Ty::Unknown(Why::Member), Reach::Unknown(Why::Member)))
    }

    /// `Type::name`
    fn related(&mut self, ty: &Ty, name: &str, given: &[Written]) -> Option<(Ty, Reach)> {
        let ty = self.known(ty);
        let lost = |w: Why| Some((Ty::Unknown(w), Reach::Unknown(w)));
        match &ty {
            Ty::Unknown(w) => return lost(*w),
            Ty::Outside(n) => {
                // A trait everybody knows, or something of its own.
                return Some((
                    Ty::Unknown(Why::LibraryResult),
                    Reach::Outside(format!("{n}.{name}").into()),
                ));
            }
            Ty::Data(d, a) => {
                if let Some(Def::Variant(d, v)) = self.c.w.variant(*d, name) {
                    return Some(self.made(d, v, a.clone()));
                }
            }
            _ => {}
        }
        let c = self.c;
        let own = ty.head().and_then(|h| c.index.own.get(&h));
        if let Some(list) = own.and_then(|o| o.get(name)) {
            for (i, member) in list {
                let head = c.head(*i);
                let Some(target) = &head.target else {
                    continue;
                };
                let to = self.s.mark();
                let with = self.s.fresh_args(&head.params.constant);
                if !self.s.unify(&target.subst(&with), &ty)
                    || self.refused(&head.params.preds, &with)
                {
                    self.s.undo(to);
                    continue;
                }
                return Some(match member {
                    Member::Fn(f) => {
                        let all = self.fn_args(*f, with, given);
                        (Ty::Fn(*f, all.clone()), Reach::Fn(*f, all))
                    }
                    Member::Const(k) => {
                        let ty = c.const_type(*k).subst(&with);
                        (self.s.clean(&ty), Reach::Unknown(Why::Value))
                    }
                });
            }
        }
        // What its bounds promise, then the traits in scope.
        for (t, a) in self.s.bounds(&ty) {
            if self.has(t, name) {
                return self.of_trait(t, a, name, given);
            }
        }
        let scope = c.w.traits_in(self.lower.module);
        let mut candidates: Vec<u32> = Vec::new();
        for (t, _) in c.index.by_member.get(name).into_iter().flatten() {
            if scope.contains(t) && !candidates.contains(t) {
                candidates.push(*t);
            }
        }
        let mut maybe = Vec::new();
        for t in candidates {
            let params = c.trait_params(t);
            let mut all = vec![ty.clone()];
            all.extend(self.s.fresh_args(&params.constant[1..]));
            let all = args(all);
            match self.s.select(t, &all) {
                Answer::Yes(_) => return self.of_trait(t, all, name, given),
                Answer::Maybe => maybe.push((t, all)),
                Answer::No => {}
            }
        }
        if let Some((t, all)) = maybe.pop() {
            if maybe.is_empty() {
                return self.of_trait(t, all, name, given);
            }
        }
        lost(Why::Member)
    }

    fn has(&self, t: u32, name: &str) -> bool {
        self.c
            .index
            .by_member
            .get(name)
            .is_some_and(|l| l.iter().any(|m| m.0 == t))
    }

    /// Is one of the conditions known to be false?
    fn refused(&mut self, preds: &[Pred], with: &[Ty]) -> bool {
        preds.iter().any(|p| match p {
            Pred::Is(t, a) => matches!(self.s.select(*t, &subst_all(a, with)), Answer::No),
            Pred::Gives(..) => false,
        })
    }

    // Methods.

    fn candidates(&mut self, ty: &Ty, name: &str) -> Vec<(Option<u32>, u32, Option<Args>)> {
        let c = self.c;
        let mut out = Vec::new();
        let head = match ty {
            Ty::Var(v) if self.s.kind(*v) == Kind::Int => Some(Head::Num(Num::I32)),
            Ty::Var(v) if self.s.kind(*v) == Kind::Float => Some(Head::Num(Num::F64)),
            other => other.head(),
        };
        if let Some(own) = head.and_then(|h| c.index.own.get(&h)) {
            for (i, m) in own.get(name).into_iter().flatten() {
                if let Member::Fn(f) = m {
                    out.push((Some(*i), *f, None));
                }
            }
        }
        if matches!(
            ty,
            Ty::Param(_) | Ty::Assoc(..) | Ty::Opaque(..) | Ty::Dyn(_)
        ) {
            for (t, a) in self.s.bounds(ty) {
                let def = &c.w.traits[t as usize];
                if let Some(f) = def.fns.iter().find(|f| **c.fn_name(**f) == *name) {
                    out.push((None, *f, Some(a)));
                }
            }
        }
        out
    }

    /// The method `name` as `ty` sees it.
    fn probe(&mut self, ty: &Ty, name: &str) -> Result<Pick, Why> {
        let c = self.c;
        let mut steps = vec![ty.clone()];
        let mut end = Why::Member;
        loop {
            let at = steps.last().expect("one at least").clone();
            match &at {
                Ty::Unknown(w) => {
                    end = *w;
                    break;
                }
                Ty::Outside(_) => {
                    end = Why::LibraryResult;
                    break;
                }
                Ty::Var(v) if self.s.kind(*v) == Kind::Any => {
                    end = Why::Expression;
                    break;
                }
                _ => {}
            }
            let next = match &at {
                Ty::Ptr(..) => None,
                _ => self.derefed(&at),
            };
            match next {
                Some(n) if steps.len() < 10 && !steps.contains(&n) => steps.push(n),
                _ => {
                    if let Ty::Array(t) = &at {
                        steps.push(Ty::Slice(t.clone()));
                    }
                    break;
                }
            }
        }
        // `&T`, and nobody knows `T`.
        if self.s.lost(&steps[0]) {
            return Err(end);
        }
        let mut own = Vec::new();
        for s in &steps {
            own.extend(self.candidates(s, name));
        }
        let mut traits: Vec<(u32, u32)> = Vec::new();
        if let Some(list) = c.index.by_member.get(name) {
            let scope = c.w.traits_in(self.lower.module);
            // An impl sees the trait it is for.
            let of = self
                .lower
                .of_impl
                .and_then(|i| c.head(i).of.as_ref().map(|o| o.0));
            for (t, m) in list {
                if let (true, Member::Fn(f)) = (scope.contains(t) || of == Some(*t), m) {
                    if c.w.fns[*f as usize].hir.method {
                        traits.push((*t, *f));
                    }
                }
            }
        }
        for s in &steps {
            let vague = matches!(s, Ty::Unknown(_) | Ty::Outside(_))
                || matches!(s, Ty::Var(v) if self.s.kind(*v) == Kind::Any);
            if vague {
                return Err(end);
            }
            for borrow in [None, Some(false), Some(true)] {
                let this = match borrow {
                    None => s.clone(),
                    Some(m) => s.clone().reference(m),
                };
                for (n, (i, f, a)) in own.iter().enumerate() {
                    if let Some(p) = self.try_own(*i, *f, a.as_ref(), &this) {
                        // `dyn Error` is `Debug` and `Display`: which `fmt`?
                        let on = |a: &Option<Args>| a.as_ref().and_then(|a| a.first().cloned());
                        let twin = i.is_none()
                            && own[n + 1..]
                                .iter()
                                .any(|o| o.0.is_none() && o.1 != *f && on(&o.2) == on(a));
                        return if twin { Err(Why::Expression) } else { Ok(p) };
                    }
                }
                match self.try_traits(&traits, &this) {
                    Ok(Some(p)) => return Ok(p),
                    Ok(None) => {}
                    Err(()) => return Err(Why::Expression),
                }
            }
        }
        Err(end)
    }

    fn try_own(&mut self, i: Option<u32>, f: u32, a: Option<&Args>, this: &Ty) -> Option<Pick> {
        let sig = self.c.sig(f);
        if !self.c.w.fns[f as usize].hir.method {
            return None;
        }
        let want = sig.inputs.first()?;
        // Cheap refusal: a reference where none is asked, or the reverse.
        if matches!(want, Ty::Ref(..)) != matches!(this, Ty::Ref(..))
            && !matches!(want, Ty::Param(_) | Ty::Assoc(..))
            && !matches!(this, Ty::Var(_))
        {
            return None;
        }
        let to = self.s.mark();
        let mut all = match (i, a) {
            (Some(i), _) => {
                let head = self.c.head(i);
                self.s.fresh_args(&head.params.constant)
            }
            (None, Some(a)) => a.to_vec(),
            _ => return None,
        };
        let outer = all.len();
        let more = self
            .s
            .fresh_args(&sig.params.constant[outer.min(sig.params.constant.len())..]);
        all.extend(more);
        let want = self.s.clean(&want.subst(&all));
        let mut ok = self.s.unify(&want, this);
        if let (true, Some(i)) = (ok, i) {
            let head = self.c.head(i);
            ok = !self.refused(&head.params.preds, &all);
        }
        if !ok {
            self.s.undo(to);
            return None;
        }
        Some(Pick {
            f,
            args: args(all),
            this: want,
        })
    }

    /// An error when several of them would do.
    fn try_traits(&mut self, traits: &[(u32, u32)], this: &Ty) -> Result<Option<Pick>, ()> {
        let c = self.c;
        let (mut sure, mut maybe): (Vec<Pick>, Vec<Pick>) = (Vec::new(), Vec::new());
        for (t, f) in traits {
            let sig = c.sig(*f);
            let Some(want) = sig.inputs.first() else {
                continue;
            };
            if matches!(want, Ty::Ref(..)) && !matches!(this, Ty::Ref(..)) {
                continue;
            }
            let to = self.s.mark();
            let all = self.s.fresh_args(&sig.params.constant);
            let want = want.subst(&all);
            let n = c.trait_params(*t).names.len();
            if self.s.unify(&want, this) {
                let of = args(all[..n.min(all.len())].to_vec());
                let answer = self.s.select(*t, &of);
                let pick = Pick {
                    f: *f,
                    args: args(all),
                    this: want,
                };
                match answer {
                    Answer::Yes(_) => sure.push(pick),
                    Answer::Maybe => maybe.push(pick),
                    Answer::No => {}
                }
            }
            self.s.undo(to);
        }
        let mut list = if sure.is_empty() { maybe } else { sure };
        match list.len() {
            0 => return Ok(None),
            1 => {}
            _ => return Err(()),
        }
        let p = list.remove(0);
        self.s.unify(&p.this, this);
        Ok(Some(p))
    }

    fn method_on(&mut self, site: u32, on: &Ty, name: &str, given: &[Ty]) -> Option<(Vec<Ty>, Ty)> {
        match self.probe(on, name) {
            Ok(p) => {
                let sig = self.c.sig(p.f);
                for (i, g) in given.iter().enumerate() {
                    if let Some(a) = p.args.get(sig.params.outer + i) {
                        self.s.unify(a, g);
                    }
                }
                self.s.require(&sig.params.preds, &p.args);
                self.found.push(Found {
                    site,
                    reach: Reach::Fn(p.f, p.args.clone()),
                    likely: false,
                });
                let inputs: Vec<Ty> = sig.inputs[1..].iter().map(|t| t.subst(&p.args)).collect();
                let inputs = inputs.iter().map(|t| self.s.clean(t)).collect();
                let out = sig.output.as_ref().map_or(unit(), |t| t.subst(&p.args));
                Some((inputs, self.s.clean(&out)))
            }
            Err(why) => {
                self.guess(site, name, self.lower.module, why);
                None
            }
        }
    }

    /// Nothing is known of the receiver.
    fn guess(&mut self, site: u32, name: &str, module: u32, why: Why) {
        let c = self.c;
        let scope = c.w.traits_in(module);
        let list = c.index.by_member.get(name);
        let mut fns = list.into_iter().flatten().filter_map(|(t, m)| match m {
            Member::Fn(f) if scope.contains(t) && c.w.fns[*f as usize].hir.method => Some(*f),
            _ => None,
        });
        let one = fns.next().filter(|_| fns.next().is_none());
        // `as_ref` is a method of `Option` as well.
        let one = one.filter(|_| !c.index.owners.contains_key(name));
        self.found.push(Found {
            site,
            reach: Reach::Unknown(why),
            likely: false,
        });
        if let Some(f) = one {
            let n = c.sig(f).params.names.len();
            self.found.push(Found {
                site,
                reach: Reach::Fn(f, vec![Ty::Unknown(why); n].into()),
                likely: true,
            });
        }
    }

    // Expressions.

    /// `seen`: what guides an argument, where `want` binds it.
    fn arguments(&mut self, ids: &[ExprId], want: &[Ty], seen: &[Ty]) {
        // Closures last: the others say what they are given.
        for closures in [false, true] {
            for (i, e) in ids.iter().enumerate() {
                if matches!(self.body.exprs[*e as usize], Expr::Closure { .. }) != closures {
                    continue;
                }
                if closures {
                    self.s.settle();
                }
                let want = want.get(i).cloned();
                let got = self.expr(*e, seen.get(i));
                if let Some(w) = want {
                    self.coerce(&got, &w);
                }
            }
        }
    }

    fn all(&mut self, ids: &[ExprId]) -> Vec<Ty> {
        ids.iter().map(|e| self.expr(*e, None)).collect()
    }

    fn expr(&mut self, e: ExprId, want: Option<&Ty>) -> Ty {
        stacker::maybe_grow(64 * 1024, 1024 * 1024, || self.build(e, want))
    }

    /// What arguments should be, for the result to be `want`.
    fn hinted(&mut self, out: &Ty, want: Option<&Ty>) {
        let Some(want) = want else {
            return;
        };
        let want = self.s.shallow(want);
        // Where the two are the same type, and nothing is left to convert.
        if matches!((&want, out), (Ty::Data(d, _), Ty::Data(e, _)) if d == e)
            && !want.any(&|t| matches!(t, Ty::Dyn(_)))
        {
            self.s.unify(out, &want);
        }
    }

    /// What closures inside arguments are given, when the result is to become
    /// `Box<dyn Fn(A)>`: seen, not said, since `Box::new(f)` holds `f` itself.
    fn foreseen(&mut self, out: &Ty, want: Option<&Ty>, inputs: &[Ty]) -> Vec<Ty> {
        let mut found = inputs.to_vec();
        let Some(want) = want.map(|w| self.s.shallow(w)) else {
            return found;
        };
        let whole = matches!((&want, out), (Ty::Data(d, _), Ty::Data(e, _)) if d == e);
        if !whole || !want.any(&|t| matches!(t, Ty::Dyn(_))) {
            return found;
        }
        let to = self.s.mark();
        self.s.unify(out, &want);
        let seen: Vec<Ty> = inputs.iter().map(|t| self.s.shallow(t)).collect();
        self.s.undo(to);
        for (t, s) in found.iter_mut().zip(seen) {
            if s.any(&|t| matches!(t, Ty::Dyn(_))) {
                *t = s;
            }
        }
        found
    }

    fn call(&mut self, site: u32, f: ExprId, ids: &[ExprId], want: Option<&Ty>) -> Ty {
        let body = self.body;
        let (ty, reach) = match &body.exprs[f as usize] {
            Expr::Path(p) => match self.value(p) {
                Some(found) => found,
                None => (Ty::Unknown(Why::Name), Reach::Unknown(Why::Name)),
            },
            _ => {
                let ty = self.expr(f, None);
                (ty, Reach::Unknown(Why::Value))
            }
        };
        let mut ty = self.known(&ty);
        let mut reach = reach;
        let push = |r: &mut Self, reach: Reach| {
            r.found.push(Found {
                site,
                reach,
                likely: false,
            });
        };
        for _ in 0..8 {
            if let Some((inputs, out)) = self.s.callable(&ty) {
                if let Ty::Closure(c) = &ty {
                    reach = Reach::Closure(c.decl.0, c.decl.1);
                }
                push(self, reach);
                self.hinted(&out, want);
                let seen = self.foreseen(&out, want, &inputs);
                self.arguments(ids, &inputs, &seen);
                return out;
            }
            // `F: Fn(A) -> B`, `Box<dyn Fn()>`, `&impl Fn()`
            let bounds = self.s.bounds(&ty);
            if let Some((t, a)) = bounds.iter().find(|b| self.c.known.fns.contains(&b.0)) {
                push(self, Reach::Unknown(Why::Value));
                let inputs = match a.get(1).map(|a| self.s.shallow(a)) {
                    Some(Ty::Tuple(many)) => many.to_vec(),
                    _ => Vec::new(),
                };
                let inputs: Vec<Ty> = inputs.iter().map(|t| self.s.clean(t)).collect();
                self.arguments(ids, &inputs, &inputs);
                let out = self.asked(self.c.known.output, a.to_vec());
                // `AsyncFn` gives a future.
                return if self.c.known.fns.iter().position(|f| f == t) > Some(2) {
                    Ty::Future(out.into())
                } else {
                    out
                };
            }
            match self.derefed(&ty) {
                Some(next) => ty = next,
                None => break,
            }
        }
        let reach = match (reach, &ty) {
            (Reach::Unknown(Why::Value), Ty::Unknown(w)) => Reach::Unknown(match w {
                Why::Member => Why::Value,
                w => *w,
            }),
            (r, _) => r,
        };
        push(self, reach);
        self.all(ids);
        match ty {
            Ty::Unknown(w) => Ty::Unknown(w),
            _ => Ty::Unknown(Why::Value),
        }
    }

    fn method(
        &mut self,
        site: u32,
        at: ExprId,
        name: &Name,
        given: &[Written],
        ids: &[ExprId],
        want: Option<&Ty>,
    ) -> Ty {
        let on = self.expr(at, None);
        let on = self.reached(&on);
        let given: Vec<Ty> = given.iter().map(|g| self.written(g)).collect();
        if self.open_ended(&on) {
            let got = self.all(ids);
            let out = self.s.fresh();
            self.later.push(Later {
                site,
                on,
                name: name.clone(),
                given,
                args: got,
                out: out.clone(),
                module: self.lower.module,
            });
            return out;
        }
        match self.method_on(site, &on, name, &given) {
            Some((inputs, out)) => {
                self.hinted(&out, want);
                self.arguments(ids, &inputs, &inputs);
                out
            }
            None => {
                if let (Expr::Local(l), Ty::Unknown(_)) = (&self.body.exprs[at as usize], &on) {
                    self.asked_of.push((Holder::Local(*l), name.clone(), site));
                }
                self.all(ids);
                self.lost(&on)
            }
        }
    }

    fn field(&mut self, on: &Ty, name: &str) -> Ty {
        let mut ty = self.known(on);
        for _ in 0..10 {
            match &ty {
                Ty::Data(d, a) if !self.c.w.datas[*d as usize].hir.is_enum => {
                    if let Some(t) = self.field_of(*d, 0, &a.clone(), name) {
                        return t;
                    }
                }
                Ty::Tuple(many) => {
                    let at = name.parse::<usize>().ok();
                    if let Some(t) = at.and_then(|i| many.get(i)) {
                        return t.clone();
                    }
                }
                _ => {}
            }
            match self.derefed(&ty) {
                Some(next) => ty = next,
                None => break,
            }
        }
        self.lost(&ty)
    }

    fn number(&self, ty: &Ty) -> Option<Ty> {
        let mut ty = self.s.shallow(ty);
        while let Ty::Ref(_, t) = &ty {
            ty = self.s.shallow(t);
        }
        match &ty {
            Ty::Num(_) => Some(ty),
            Ty::Var(v) if self.s.kind(*v) != Kind::Any => Some(ty),
            _ => None,
        }
    }

    fn binary(&mut self, op: BinOp, l: ExprId, r: ExprId, want: Option<&Ty>) -> Ty {
        let want = want
            .filter(|w| matches!(self.s.shallow(w), Ty::Num(_)))
            .cloned();
        let left = self.expr(l, want.as_ref());
        let left = self.known(&left);
        let shift = matches!(op, BinOp::Shl | BinOp::Shr);
        let right = self.expr(r, None);
        let right = self.known(&right);
        if let Some(a) = self.number(&left) {
            match self.number(&right) {
                Some(b) => {
                    if !shift {
                        self.s.unify(&a, &b);
                    }
                    return self.s.shallow(&a);
                }
                None if matches!(right, Ty::Var(_)) => {
                    // `1 + x.into()`: most often numbers add to themselves.
                    return a;
                }
                None => {}
            }
        }
        if left == Ty::Bool {
            return Ty::Bool;
        }
        match left {
            Ty::Unknown(w) => {
                // `x + 1.0`: a number most likely, but nobody says which.
                return Ty::Unknown(w);
            }
            Ty::Outside(_) => return Ty::Unknown(Why::LibraryResult),
            _ => {}
        }
        let Some((_, output)) = self.c.known.ops.get(op as usize).copied().flatten() else {
            return Ty::Unknown(Why::LibraryResult);
        };
        self.asked(Some(output), vec![left, right])
    }

    fn compare(&mut self, l: ExprId, r: ExprId) {
        let left = self.expr(l, None);
        let right = self.expr(r, Some(&left));
        let (left, right) = (self.s.shallow(&left), self.s.shallow(&right));
        if let (Some(a), Some(b)) = (self.number(&left), self.number(&right)) {
            self.s.unify(&a, &b);
        } else if matches!(left, Ty::Var(_)) || matches!(right, Ty::Var(_)) {
            // `x.parse()? == 3u8`, `it.collect() == [1]`: the usual reading.
            if self.number(&left).is_some() || self.number(&right).is_some() {
                self.s.unify(&left, &right);
            }
        }
    }

    fn index(&mut self, on: ExprId, at: ExprId) -> Ty {
        let on = self.expr(on, None);
        let at = self.expr(at, None);
        let at = self.known(&at);
        let mut ty = self.known(&on);
        let range = matches!(&at, Ty::Data(d, _) if self.c.known.ranges.contains(&Some(*d)));
        let number = self.number(&at).is_some();
        for _ in 0..10 {
            match &ty {
                Ty::Array(t) | Ty::Slice(t) if number => {
                    self.s.unify(&at, &Ty::Num(Num::Usize));
                    return self.s.shallow(t);
                }
                Ty::Array(t) | Ty::Slice(t) if range => return Ty::Slice(t.clone()),
                Ty::Str if range => return Ty::Str,
                _ => {}
            }
            if let Some((index, output)) = self.c.known.index {
                let all = args(vec![ty.clone(), at.clone()]);
                if !matches!(ty, Ty::Ref(..)) {
                    match self.s.select(index, &all) {
                        Answer::Yes(_) => {
                            if let Some(t) = self.gives(output, all.to_vec()) {
                                return t;
                            }
                        }
                        Answer::Maybe if matches!(ty, Ty::Data(..)) => {
                            if let Some(t) = self.element(&ty, number, range) {
                                return t;
                            }
                        }
                        _ => {}
                    }
                }
            }
            match self.derefed(&ty) {
                Some(next) => ty = next,
                None => break,
            }
        }
        self.lost(&ty)
    }

    /// `v[i]` of a vector whose index is not fully known.
    fn element(&self, ty: &Ty, number: bool, range: bool) -> Option<Ty> {
        match ty {
            Ty::Data(d, a) if Some(*d) == self.c.known.vec => {
                let of = a.first()?.clone();
                if number {
                    Some(self.s.shallow(&of))
                } else {
                    range.then(|| Ty::Slice(of.into()))
                }
            }
            _ => None,
        }
    }

    fn tried(&mut self, ty: &Ty) -> Ty {
        let known = &self.c.known;
        let ty = self.known(ty);
        match &ty {
            Ty::Data(d, a) if Some(*d) == known.option || Some(*d) == known.result => {
                // The function returns one of the same kind.
                if let Some(ret) = self.returns.last().cloned() {
                    if let Ty::Var(_) = self.s.shallow(&ret) {
                        let n = a.len();
                        let fresh = (0..n).map(|_| self.s.fresh()).collect();
                        self.s.unify(&ret, &Ty::Data(*d, args(fresh)));
                    }
                }
                self.s.shallow(&a[0])
            }
            Ty::Data(d, a) => {
                // `Poll<Result<T, E>>`, `ControlFlow<B, C>`
                let name = &*self.c.w.datas[*d as usize].hir.name;
                match name {
                    "ControlFlow" => a.get(1).cloned().unwrap_or(Ty::Unknown(Why::Expression)),
                    _ => Ty::Unknown(Why::Expression),
                }
            }
            Ty::Var(_) => Ty::Unknown(Why::Expression),
            other => self.lost(other),
        }
    }

    fn awaited(&mut self, ty: &Ty) -> Ty {
        match self.known(ty) {
            Ty::Future(t) => self.s.shallow(&t),
            Ty::Unknown(w) => Ty::Unknown(w),
            Ty::Outside(_) => Ty::Unknown(Why::LibraryResult),
            Ty::Var(_) => Ty::Unknown(Why::Expression),
            t => {
                let known = &self.c.known;
                let (future, into) = (known.future, known.into_future);
                let direct = future.and_then(|f| {
                    let all = args(vec![t.clone()]);
                    let of = self.c.w.assocs[f as usize].0;
                    match self.s.select(of, &all) {
                        Answer::Yes(_) => self.gives(f, vec![t.clone()]),
                        _ => None,
                    }
                });
                match direct {
                    Some(t) => t,
                    None => self.asked(into, vec![t]),
                }
            }
        }
    }

    /// The type of branches: the first that says something.
    fn merge(&mut self, out: &Ty, more: &Ty) -> Ty {
        let (a, b) = (self.s.shallow(out), self.s.shallow(more));
        match (&a, &b) {
            (_, Ty::Never) => a,
            (Ty::Never | Ty::Unknown(_), _) => b,
            (_, Ty::Unknown(_)) => a,
            _ => {
                self.coerce(&b, &a);
                a
            }
        }
    }

    fn block(&mut self, stmts: &'p [Stmt], tail: Option<ExprId>, want: Option<&Ty>) -> Ty {
        let mut never = false;
        for s in stmts {
            match s {
                Stmt::Let(p, ty, value) => {
                    let ty = ty.as_ref().map(|t| self.written(t));
                    let got = value.map(|v| self.expr(v, ty.as_ref()));
                    let held = match (ty, got) {
                        (Some(t), Some(g)) => {
                            self.coerce(&g, &t);
                            t
                        }
                        (Some(t), None) => t,
                        (None, Some(g)) => {
                            never |= g == Ty::Never;
                            g
                        }
                        (None, None) => self.s.fresh(),
                    };
                    self.bind(*p, &held, None);
                }
                Stmt::Expr(e) => never |= self.expr(*e, None) == Ty::Never,
            }
        }
        match tail {
            Some(e) => {
                let t = self.expr(e, want);
                if never {
                    Ty::Never
                } else {
                    t
                }
            }
            None if never => Ty::Never,
            None => unit(),
        }
    }

    fn build(&mut self, e: ExprId, want: Option<&Ty>) -> Ty {
        let body = self.body;
        match &body.exprs[e as usize] {
            Expr::Opaque(parts) => {
                let got = self.all(parts);
                match got.as_slice() {
                    // `#[cfg]` around one expression.
                    [one] => one.clone(),
                    _ => Ty::Unknown(Why::Expression),
                }
            }
            Expr::Lit(l) => self.literal(*l, want),
            Expr::Local(l) => {
                let t = self.locals[*l as usize].clone();
                self.s.shallow(&t)
            }
            Expr::Path(p) => match self.value(p) {
                Some((t, _)) => t,
                None => Ty::Unknown(Why::Name),
            },
            Expr::Call(site, f, ids) => self.call(*site, *f, ids, want),
            Expr::Method(site, on, name, given, ids) => {
                self.method(*site, *on, name, given, ids, want)
            }
            Expr::Macro(site, path, ids) => self.a_macro(*site, path, ids),
            Expr::Field(on, name) => {
                let on = self.expr(*on, None);
                let t = self.field(&on, name);
                self.s.shallow(&t)
            }
            Expr::Index(on, at) => self.index(*on, *at),
            Expr::Ref(m, inner) => {
                let want = want.map(|w| self.s.shallow(w));
                let inner_want = match &want {
                    Some(Ty::Ref(_, t)) => match self.s.shallow(t) {
                        // `&[1, 2]` for `&[T]`, but not `&String` for `&str`.
                        Ty::Slice(t) => Some(Ty::Slice(t)),
                        Ty::Str | Ty::Dyn(_) => None,
                        t => Some(t),
                    },
                    _ => None,
                };
                self.expr(*inner, inner_want.as_ref()).reference(*m)
            }
            Expr::Deref(inner) => {
                let t = self.expr(*inner, None);
                match self.derefed(&t) {
                    Some(t) => t,
                    None => {
                        let t = self.s.shallow(&t);
                        self.lost(&t)
                    }
                }
            }
            Expr::Not(inner) | Expr::Neg(inner) => {
                let t = self.expr(*inner, want);
                let t = self.known(&t);
                if let Some(n) = self.number(&t) {
                    return n;
                }
                let op = if matches!(body.exprs[e as usize], Expr::Not(_)) {
                    self.c.known.not
                } else {
                    self.c.known.neg
                };
                match t {
                    Ty::Bool | Ty::Unknown(_) | Ty::Var(_) | Ty::Never => t,
                    t => self.asked(op.map(|o| o.1), vec![t]),
                }
            }
            Expr::Try(inner) => {
                let t = self.expr(*inner, None);
                self.tried(&t)
            }
            Expr::Await(inner) => {
                let t = self.expr(*inner, None);
                self.awaited(&t)
            }
            Expr::Compare(l, r) => {
                self.compare(*l, *r);
                Ty::Bool
            }
            Expr::Logic(l, r) => {
                self.expr(*l, Some(&Ty::Bool));
                self.expr(*r, Some(&Ty::Bool));
                Ty::Bool
            }
            Expr::Op(op, l, r) => self.binary(*op, *l, *r, want),
            Expr::Assign(on, value) => {
                let t = self.expr(*on, None);
                let got = self.expr(*value, Some(&t));
                self.coerce(&got, &t);
                unit()
            }
            Expr::AssignOp(_, on, value) => {
                let t = self.expr(*on, None);
                let got = self.expr(*value, None);
                if let (Some(a), Some(b)) = (self.number(&t), self.number(&got)) {
                    self.s.unify(&a, &b);
                }
                unit()
            }
            Expr::Block {
                module,
                stmts,
                tail,
                label,
            } => {
                let outer = self.lower.module;
                if *module != NO {
                    self.lower.module = self.c.w.first[self.unit as usize] + module;
                }
                let out = if label.is_some() {
                    let out = want.cloned().unwrap_or_else(|| self.s.fresh());
                    self.loops.push(Loop {
                        label: label.clone(),
                        out: out.clone(),
                        valued: true,
                        broken: false,
                        block: true,
                    });
                    let t = self.block(stmts, *tail, want);
                    let l = self.loops.pop().expect("just pushed");
                    if l.broken {
                        self.coerce(&t, &out);
                        self.s.shallow(&out)
                    } else {
                        t
                    }
                } else {
                    self.block(stmts, *tail, want)
                };
                self.lower.module = outer;
                out
            }
            Expr::Async(inner) => {
                let out = self.s.fresh();
                self.returns.push(out.clone());
                let loops = std::mem::take(&mut self.loops);
                let t = self.expr(*inner, None);
                self.loops = loops;
                self.returns.pop();
                self.coerce(&t, &out);
                if t == Ty::Never && matches!(self.s.shallow(&out), Ty::Var(_)) {
                    return Ty::Future(out.into());
                }
                Ty::Future(self.s.shallow(&out).into())
            }
            Expr::If(cond, then, other) => {
                self.expr(*cond, Some(&Ty::Bool));
                let a = self.expr(*then, want);
                match other {
                    Some(o) => {
                        let hint = want
                            .cloned()
                            .or_else(|| (a != Ty::Never).then(|| a.clone()));
                        let b = self.expr(*o, hint.as_ref());
                        self.merge(&a, &b)
                    }
                    None => unit(),
                }
            }
            Expr::Let(p, value) => {
                let t = self.expr(*value, None);
                self.bind(*p, &t, None);
                Ty::Bool
            }
            Expr::Match(subject, arms) => {
                let t = self.expr(*subject, None);
                let mut out: Option<Ty> = None;
                for arm in arms {
                    self.bind(arm.pat, &t, None);
                    if let Some(g) = arm.guard {
                        self.expr(g, Some(&Ty::Bool));
                    }
                    let hint = want
                        .cloned()
                        .or_else(|| out.clone().filter(|o| *o != Ty::Never));
                    let got = self.expr(arm.body, hint.as_ref());
                    out = Some(match out {
                        Some(o) => self.merge(&o, &got),
                        None => got,
                    });
                }
                out.unwrap_or(Ty::Never)
            }
            Expr::Loop(inner, label) => {
                let out = want.cloned().unwrap_or_else(|| self.s.fresh());
                self.loops.push(Loop {
                    label: label.clone(),
                    out: out.clone(),
                    valued: true,
                    broken: false,
                    block: false,
                });
                self.expr(*inner, None);
                let l = self.loops.pop().expect("just pushed");
                if l.broken {
                    self.s.shallow(&out)
                } else {
                    Ty::Never
                }
            }
            Expr::While(cond, inner, label) => {
                self.expr(*cond, Some(&Ty::Bool));
                self.looped(label, *inner);
                unit()
            }
            Expr::For(p, iter, inner, label) => {
                let t = self.expr(*iter, None);
                let t = self.known(&t);
                let item = match &t {
                    Ty::Unknown(_) | Ty::Outside(_) => self.lost(&t),
                    _ => self.asked(self.c.known.into_iterator, vec![t.clone()]),
                };
                self.bind(*p, &item, None);
                self.looped(label, *inner);
                unit()
            }
            Expr::Break(label, value) => {
                let at = match label {
                    Some(l) => self.loops.iter().rposition(|x| x.label.as_ref() == Some(l)),
                    None => self.loops.iter().rposition(|l| !l.block),
                };
                let out = at.map(|i| {
                    self.loops[i].broken = true;
                    (self.loops[i].out.clone(), self.loops[i].valued)
                });
                match (value, out) {
                    (Some(v), Some((out, _))) => {
                        let t = self.expr(*v, Some(&out));
                        self.coerce(&t, &out);
                    }
                    (Some(v), None) => {
                        self.expr(*v, None);
                    }
                    (None, Some((out, true))) => {
                        self.s.unify(&out, &unit());
                    }
                    _ => {}
                }
                Ty::Never
            }
            Expr::Return(value) => {
                let out = self.returns.last().cloned();
                let out = out.unwrap_or(Ty::Unknown(Why::Expression));
                match value {
                    Some(v) => {
                        let t = self.expr(*v, Some(&out));
                        self.coerce(&t, &out);
                    }
                    None => {
                        self.s.unify(&out, &unit());
                    }
                }
                Ty::Never
            }
            Expr::Never => Ty::Never,
            Expr::Closure {
                decl,
                params,
                ret,
                body,
                is_async,
            } => self.closure(*decl, params, ret, *body, *is_async, want),
            Expr::Tuple(parts) => {
                let hints = match want.map(|w| self.s.shallow(w)) {
                    Some(Ty::Tuple(many)) if many.len() == parts.len() => many.to_vec(),
                    _ => Vec::new(),
                };
                let mut out = Vec::new();
                for (i, p) in parts.iter().enumerate() {
                    let t = self.expr(*p, hints.get(i));
                    out.push(t);
                }
                Ty::Tuple(args(out))
            }
            Expr::Array(items) | Expr::Vec(items) => {
                let vec = matches!(body.exprs[e as usize], Expr::Vec(_));
                let hint = self.inside(want);
                let of = hint.unwrap_or_else(|| self.s.fresh());
                for i in items {
                    let t = self.expr(*i, Some(&of));
                    self.coerce(&t, &of);
                }
                self.sequence(vec, of)
            }
            Expr::Repeat(vec, item, count) => {
                let hint = self.inside(want);
                let t = self.expr(*item, hint.as_ref());
                if let Some(h) = &hint {
                    self.coerce(&t, h);
                }
                let n = self.expr(*count, Some(&Ty::Num(Num::Usize)));
                self.s.unify(&n, &Ty::Num(Num::Usize));
                self.sequence(*vec, hint.unwrap_or(t))
            }
            Expr::Struct(path, fields, base) => self.literal_struct(path, fields, *base, want),
            Expr::Range(inclusive, lo, hi) => {
                let hint = match want.map(|w| self.s.shallow(w)) {
                    Some(Ty::Data(d, a)) if self.c.known.ranges.contains(&Some(d)) => {
                        a.first().cloned()
                    }
                    _ => None,
                };
                let a = lo.map(|l| self.expr(l, hint.as_ref()));
                let b = hi.map(|h| self.expr(h, hint.as_ref().or(a.as_ref())));
                if let (Some(a), Some(b)) = (&a, &b) {
                    self.s.unify(a, b);
                }
                let which = match (&a, &b, inclusive) {
                    (Some(_), Some(_), false) => 0,
                    (Some(_), Some(_), true) => 1,
                    (Some(_), None, _) => 2,
                    (None, Some(_), false) => 3,
                    (None, Some(_), true) => 4,
                    (None, None, _) => 5,
                };
                let d = self.c.known.ranges.get(which).copied().flatten();
                let of = a.or(b).map(|t| vec![t]).unwrap_or_default();
                self.data_of(d, of)
            }
            Expr::Cast(value, ty) => {
                let t = self.written(ty);
                self.expr(*value, None);
                t
            }
        }
    }

    fn looped(&mut self, label: &Option<Name>, inner: ExprId) {
        self.loops.push(Loop {
            label: label.clone(),
            out: unit(),
            valued: false,
            broken: false,
            block: false,
        });
        self.expr(inner, None);
        self.loops.pop();
    }

    /// Element type asked of an array or vector.
    fn inside(&mut self, want: Option<&Ty>) -> Option<Ty> {
        match self.s.shallow(want?) {
            Ty::Array(t) | Ty::Slice(t) => Some((*t).clone()),
            Ty::Data(d, a) if Some(d) == self.c.known.vec => a.first().cloned(),
            _ => None,
        }
    }

    fn sequence(&self, vec: bool, of: Ty) -> Ty {
        if vec {
            self.data_of(self.c.known.vec, vec![of])
        } else {
            Solver::array(of)
        }
    }

    fn literal(&mut self, l: Lit, want: Option<&Ty>) -> Ty {
        let want = want.map(|w| self.s.shallow(w));
        match l {
            Lit::Str => Ty::Str.reference(false),
            Lit::ByteStr => Solver::array(Ty::Num(Num::U8)).reference(false),
            Lit::CStr => self.data_of(self.c.known.cstr, vec![]).reference(false),
            Lit::Char => Ty::Char,
            Lit::Byte => Ty::Num(Num::U8),
            Lit::Bool => Ty::Bool,
            Lit::Int(Some(n)) | Lit::Float(Some(n)) => Ty::Num(n),
            Lit::Int(None) => match want {
                Some(Ty::Num(n)) if is_int(n) => Ty::Num(n),
                _ => self.s.var(Kind::Int),
            },
            Lit::Float(None) => match want {
                Some(Ty::Num(n)) if !is_int(n) => Ty::Num(n),
                _ => self.s.var(Kind::Float),
            },
        }
    }

    fn literal_struct(
        &mut self,
        path: &Path,
        fields: &[(Name, ExprId)],
        base: Option<ExprId>,
        want: Option<&Ty>,
    ) -> Ty {
        let found = self.variant(path);
        let Some((d, v, a)) = found else {
            for (_, e) in fields {
                self.expr(*e, None);
            }
            if let Some(b) = base {
                return self.expr(b, None);
            }
            let ty = self.expression_type(path);
            return match ty {
                Ty::Outside(_) | Ty::Unknown(_) => ty,
                _ => Ty::Unknown(Why::Name),
            };
        };
        let out = Ty::Data(d, a.clone());
        if let Some(w) = want {
            let w = self.s.shallow(w);
            if matches!(w, Ty::Data(..)) && !w.any(&|t| matches!(t, Ty::Dyn(_))) {
                self.s.unify(&out, &w);
            }
        }
        for (name, e) in fields {
            let want = self.field_of(d, v, &a, name);
            let got = self.expr(*e, want.as_ref());
            if let Some(w) = want {
                self.coerce(&got, &w);
            }
        }
        if let Some(b) = base {
            let t = self.expr(b, Some(&out));
            self.s.unify(&t, &out);
        }
        out
    }

    /// What the place of a closure says of its parameters and result.
    fn expected(&mut self, want: Option<&Ty>) -> Option<(Vec<Ty>, Option<Ty>)> {
        let want = self.s.shallow(want?);
        let known = &self.c.known;
        let from = |preds: &[Pred], s: &Solver<'_, '_>, this: &Ty| {
            let mut found: Option<(Vec<Ty>, Option<Ty>)> = None;
            for p in preds {
                if let Pred::Is(t, a) = p {
                    if known.fns.contains(t) && s.shallow(&a[0]) == *this {
                        if let Some(Ty::Tuple(many)) = a.get(1).map(|a| s.shallow(a)) {
                            found = Some((many.to_vec(), None));
                        }
                    }
                }
            }
            for p in preds {
                if let Pred::Gives(id, a, t) = p {
                    if Some(*id) == known.output && s.shallow(&a[0]) == *this {
                        if let Some(Ty::Tuple(many)) = a.get(1).map(|a| s.shallow(a)) {
                            found = Some((many.to_vec(), Some(t.clone())));
                        }
                    }
                }
            }
            found
        };
        match &want {
            Ty::FnPtr(params, ret) => Some((params.to_vec(), Some((**ret).clone()))),
            Ty::Var(_) => from(&self.s.pending, &self.s, &want),
            Ty::Dyn(d) => {
                let (t, more) = d.traits.first()?;
                if !known.fns.contains(t) {
                    return None;
                }
                match more.first().map(|a| self.s.shallow(a)) {
                    Some(Ty::Tuple(many)) => {
                        Some((many.to_vec(), d.binds.first().map(|b| b.1.clone())))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn closure(
        &mut self,
        decl: u32,
        params: &'p [(PatId, Written)],
        ret: &'p Written,
        body: ExprId,
        is_async: bool,
        want: Option<&Ty>,
    ) -> Ty {
        let expected = self.expected(want);
        let mut inputs = Vec::new();
        for (i, (p, w)) in params.iter().enumerate() {
            let hint = expected.as_ref().and_then(|e| e.0.get(i)).cloned();
            let ty = match w {
                Written::Any => {
                    let hint = hint.map(|h| self.s.clean(&h));
                    hint.unwrap_or_else(|| self.s.fresh())
                }
                w => {
                    let t = self.written(w);
                    if let Some(h) = hint {
                        self.s.unify(&t, &h);
                    }
                    t
                }
            };
            self.bind(*p, &ty, None);
            inputs.push(ty);
        }
        let out = match ret {
            Written::Any => self.s.fresh(),
            w => self.written(w),
        };
        let hint = expected.and_then(|e| e.1).filter(|_| !is_async);
        let hint = hint.map(|h| self.s.shallow(&h));
        // What is asked guides the body without binding it: it may be converted.
        if let Some(h @ Ty::Data(..)) = &hint {
            if matches!(ret, Written::Any) {
                self.s.unify(&out, h);
            }
        }
        self.returns.push(out.clone());
        let loops = std::mem::take(&mut self.loops);
        let t = self.expr(body, Some(&out));
        self.loops = loops;
        self.returns.pop();
        self.coerce(&t, &out);
        if matches!(ret, Written::Any) && matches!(self.s.shallow(&out), Ty::Var(_)) && t == unit()
        {
            self.s.unify(&out, &unit());
        }
        let ret = if is_async {
            Ty::Future(out.into())
        } else {
            out
        };
        Ty::Closure(Arc::new(Closure {
            decl: (self.unit, decl),
            params: inputs,
            ret,
        }))
    }

    fn a_macro(&mut self, site: u32, path: &Path, ids: &[ExprId]) -> Ty {
        let got = self.all(ids);
        let name = path.last().to_owned();
        let def = self
            .c
            .w
            .path(self.lower.module, path, Space::Macro, false)
            .filter(|f| f.used == path.segs.len())
            .map(|f| f.def);
        let (reach, library) = match def {
            Some(Def::Macro(m)) => {
                let unit = self.c.w.macros[m as usize].unit;
                (Reach::Macro(m), self.c.w.units[unit as usize].library)
            }
            Some(Def::Outside(n)) => (Reach::Outside(n), true),
            _ => (Reach::Unknown(Why::Name), true),
        };
        self.found.push(Found {
            site,
            reach,
            likely: false,
        });
        if !library {
            return Ty::Unknown(Why::Expression);
        }
        match name.as_str() {
            "dbg" => match got.as_slice() {
                [one] => return one.clone(),
                many => return Ty::Tuple(args(many.to_vec())),
            },
            "write" | "writeln" => {
                // `f.write_fmt(…)`
                if let Some(on) = got.first() {
                    let on = self.known(on);
                    if let Ok(p) = self.probe(&on, "write_fmt") {
                        let sig = self.c.sig(p.f);
                        let out = sig.output.as_ref().map_or(unit(), |t| t.subst(&p.args));
                        return self.s.clean(&out);
                    }
                }
                return self.data_of(self.c.known.result, vec![unit()]);
            }
            "join" => {
                let parts = got.iter().map(|t| self.awaited(t)).collect();
                return Ty::Tuple(args(parts));
            }
            "try_join" => {
                let parts: Vec<Ty> = got.iter().map(|t| self.awaited(t)).collect();
                let mut fault = Ty::Unknown(Why::Expression);
                let mut good = Vec::new();
                for p in parts {
                    match p {
                        Ty::Data(d, a) if Some(d) == self.c.known.result => {
                            good.push(a[0].clone());
                            fault = a[1].clone();
                        }
                        other => good.push(self.lost(&other)),
                    }
                }
                return self.data_of(self.c.known.result, vec![Ty::Tuple(args(good)), fault]);
            }
            _ => {}
        }
        match macro_gives(&name) {
            Some(path) => self.library(path),
            None => Ty::Unknown(Why::LibraryResult),
        }
    }

    /// What `reach` really is, now that the types are known: the function of
    /// the impl instead of that of the trait.
    pub fn exact(&mut self, reach: &Reach) -> Reach {
        let Reach::Fn(f, all) = reach else {
            return reach.clone();
        };
        let Owner::Trait(t) = self.c.w.fns[*f as usize].owner else {
            return reach.clone();
        };
        let n = self.c.trait_params(t).names.len();
        let of = self.s.deep_args(&args(all[..n.min(all.len())].to_vec()));
        if let Answer::Yes(Choice::Impl(i, _)) = self.s.select(t, &of) {
            let name = self.c.fn_name(*f);
            let own = &self.c.w.impls[i as usize].fns;
            if let Some(g) = own.iter().find(|g| self.c.fn_name(**g) == name) {
                return Reach::Fn(*g, Args::default());
            }
        }
        reach.clone()
    }
}
