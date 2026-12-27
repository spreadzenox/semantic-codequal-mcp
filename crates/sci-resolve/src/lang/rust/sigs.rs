//! Signatures: written types turned into [`Ty`], once per declaration.
use super::hir::{self, Generics, Path, Seg, Written};
use super::ty::*;
use super::world::*;
use crate::link::Why;
use crate::unit::{Name, Unit};
use std::cell::RefCell;
use std::sync::{Arc, OnceLock};

const DEEP: u32 = 24;

/// Type parameters of an item, those of its owner first.
#[derive(Debug, Default)]
pub struct Params {
    pub names: Vec<Name>,
    /// How many belong to the owner.
    pub outer: usize,
    pub constant: Vec<bool>,
    pub defaults: Vec<Option<Ty>>,
    pub preds: Vec<Pred>,
}

#[derive(Debug, Default)]
pub struct Sig {
    pub params: Params,
    pub inputs: Vec<Ty>,
    pub output: Option<Ty>,
    /// What each `impl Trait` of the result promises; about `Ty::Opaque`.
    pub opaques: Vec<Vec<Pred>>,
}

#[derive(Debug, Default)]
pub struct Head_ {
    pub params: Params,
    /// Trait and its arguments, `Self` first.
    pub of: Option<(u32, Args)>,
    pub target: Option<Ty>,
    /// Associated types it gives.
    pub types: Vec<(u32, Ty)>,
}

/// What the language itself knows by name.
#[derive(Debug, Default)]
pub struct Known {
    pub fns: Vec<u32>,
    pub output: Option<u32>,
    pub future: Option<u32>,
    pub into_future: Option<u32>,
    pub into_iterator: Option<u32>,
    pub deref: Option<(u32, u32)>,
    pub index: Option<(u32, u32)>,
    pub ops: Vec<Option<(u32, u32)>>,
    pub neg: Option<(u32, u32)>,
    pub not: Option<(u32, u32)>,
    /// Hold for everything, or are proved by the compiler.
    pub free: Vec<u32>,
    pub fn_ptr: Option<u32>,
    /// Hold for tuples of any size and for closures.
    pub copied: Vec<u32>,
    pub vec: Option<u32>,
    pub option: Option<u32>,
    pub result: Option<u32>,
    pub ranges: Vec<Option<u32>>,
    pub cstr: Option<u32>,
}

type Once<T> = Vec<OnceLock<Arc<T>>>;

#[derive(Default)]
pub struct Index {
    /// Traits of libraries nobody is said to implement: rustdoc keeps quiet
    /// about private ones.
    pub bare: Set<u32>,
    /// Trait -> impls for a kind of type, impls for any type.
    pub of: Map<(u32, Head), Vec<u32>>,
    pub any: Map<u32, Vec<u32>>,
    /// Methods and constants written on a type: impl, member.
    pub own: Map<Head, Map<Name, Vec<(u32, Member)>>>,
    /// The types that have a method of this name.
    pub owners: Map<Name, Vec<Head>>,
    /// Traits that declare a function or a constant of this name.
    pub by_member: Map<Name, Vec<(u32, Member)>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Member {
    Fn(u32),
    Const(u32),
}

pub struct Checker<'p> {
    pub w: World<'p>,
    fns: Once<Sig>,
    datas: Once<Params>,
    traits: Once<Params>,
    aliases: Once<(Params, Ty)>,
    heads: Once<Head_>,
    fields: Once<Vec<Vec<Ty>>>,
    consts: Once<Ty>,
    supers: Once<Vec<(u32, Args)>>,
    promises: Once<Vec<Pred>>,
    pub index: Index,
    pub known: Known,
}

fn once<T>(n: usize) -> Once<T> {
    (0..n).map(|_| OnceLock::new()).collect()
}

thread_local! {
    /// What is being computed: an item that needs itself gets nothing.
    static BUSY: RefCell<Vec<(u8, u32)>> = const { RefCell::new(Vec::new()) };
}

fn lazy<T: Default>(kind: u8, at: u32, all: &Once<T>, f: impl FnOnce() -> T) -> Arc<T> {
    if let Some(found) = all[at as usize].get() {
        return found.clone();
    }
    if BUSY.with_borrow(|b| b.contains(&(kind, at))) {
        return Arc::default();
    }
    BUSY.with_borrow_mut(|b| b.push((kind, at)));
    let made = Arc::new(f());
    BUSY.with_borrow_mut(|b| b.pop());
    // What was made while something else is unfinished may lack a part of it.
    all[at as usize].get_or_init(|| made).clone()
}

pub fn identity(n: usize) -> Args {
    (0..n as u32).map(Ty::Param).collect()
}

impl<'p> Checker<'p> {
    pub fn new(units: &'p [Unit], later: &'p OnceLock<Vec<super::world::Written>>) -> Self {
        let w = World::new(units, later);
        let mut c = Self {
            fns: once(w.fns.len()),
            datas: once(w.datas.len()),
            traits: once(w.traits.len()),
            aliases: once(w.aliases.len()),
            heads: once(w.impls.len()),
            fields: once(w.datas.len()),
            consts: once(w.consts.len()),
            supers: once(w.traits.len()),
            promises: once(w.assocs.len()),
            w,
            index: Index::default(),
            known: Known::default(),
        };
        c.known = c.learn();
        c.index = c.file();
        c
    }

    fn learn(&self) -> Known {
        let w = &self.w;
        let a_trait = |path: &str| match w.known(path) {
            Some(Def::Trait(t)) => Some(t),
            _ => None,
        };
        let data = |path: &str| match w.known(path) {
            Some(Def::Data(d)) => Some(d),
            _ => None,
        };
        let with = |path: &str, name: &str| {
            let t = a_trait(path)?;
            Some((t, self.assoc(t, name)?))
        };
        let op = |name: &str| with(&format!("core.ops.{name}"), "Output");
        Known {
            fns: [
                "FnOnce",
                "FnMut",
                "Fn",
                "AsyncFnOnce",
                "AsyncFnMut",
                "AsyncFn",
            ]
            .iter()
            .filter_map(|n| a_trait(&format!("core.ops.{n}")))
            .collect(),
            output: with("core.ops.FnOnce", "Output").map(|p| p.1),
            future: with("core.future.Future", "Output").map(|p| p.1),
            into_future: with("core.future.IntoFuture", "Output").map(|p| p.1),
            into_iterator: with("core.iter.IntoIterator", "Item").map(|p| p.1),
            deref: with("core.ops.Deref", "Target"),
            index: with("core.ops.Index", "Output"),
            ops: [
                "Add", "Sub", "Mul", "Div", "Rem", "BitAnd", "BitOr", "BitXor", "Shl", "Shr",
            ]
            .iter()
            .map(|n| op(n))
            .collect(),
            neg: op("Neg"),
            not: op("Not"),
            free: [
                "core.marker.Send",
                "core.marker.Sync",
                "core.marker.Unpin",
                "core.marker.Sized",
                "core.marker.MetaSized",
                "core.marker.PointeeSized",
                "core.marker.Freeze",
                "core.panic.UnwindSafe",
                "core.panic.RefUnwindSafe",
                "core.alloc.Allocator",
            ]
            .iter()
            .filter_map(|n| a_trait(n))
            .collect(),
            fn_ptr: a_trait("core.marker.FnPtr"),
            copied: [
                "core.clone.Clone",
                "core.marker.Copy",
                "core.cmp.PartialEq",
                "core.cmp.Eq",
                "core.cmp.PartialOrd",
                "core.cmp.Ord",
                "core.fmt.Debug",
                "core.hash.Hash",
                "core.default.Default",
            ]
            .iter()
            .filter_map(|n| a_trait(n))
            .collect(),
            vec: data("alloc.vec.Vec"),
            option: data("core.option.Option"),
            result: data("core.result.Result"),
            ranges: [
                "Range",
                "RangeInclusive",
                "RangeFrom",
                "RangeTo",
                "RangeToInclusive",
                "RangeFull",
            ]
            .iter()
            .map(|n| data(&format!("core.ops.{n}")))
            .collect(),
            cstr: data("core.ffi.CStr"),
        }
    }

    /// Impls by trait and by type.
    fn file(&self) -> Index {
        let mut index = Index::default();
        for (i, def) in self.w.impls.iter().enumerate() {
            let i = i as u32;
            let head = self.head(i);
            let Some(target) = &head.target else {
                continue;
            };
            if let Some((t, _)) = head.of {
                match target.head() {
                    Some(h) => index.of.entry((t, h)).or_default().push(i),
                    None if matches!(target, Ty::Param(_) | Ty::Assoc(..)) => {
                        index.any.entry(t).or_default().push(i);
                    }
                    None => {}
                }
            } else if let Some(h) = target.head() {
                let own = index.own.entry(h).or_default();
                for f in &def.fns {
                    let name = self.fn_name(*f).clone();
                    own.entry(name).or_default().push((i, Member::Fn(*f)));
                }
                for c in &def.consts {
                    let name = self.w.consts[*c as usize].name.into();
                    own.entry(name).or_default().push((i, Member::Const(*c)));
                }
            }
        }
        // What is written wins over what a derive is thought to add.
        for list in index.of.values_mut().filter(|l| l.len() > 1) {
            let guess = |i: &u32| {
                let d = self.w.impls[*i as usize].derived;
                d.is_some_and(|d| !d.also.is_empty())
            };
            if !list.iter().all(guess) {
                list.retain(|i| !guess(i));
            } else {
                list.truncate(1);
            }
        }
        let mut held: Set<u32> = index.of.keys().map(|k| k.0).collect();
        held.extend(index.any.keys());
        for (t, def) in self.w.traits.iter().enumerate() {
            if self.w.units[def.unit as usize].library && !held.contains(&(t as u32)) {
                index.bare.insert(t as u32);
            }
            for f in &def.fns {
                let list = index.by_member.entry(self.fn_name(*f).clone()).or_default();
                list.push((t as u32, Member::Fn(*f)));
            }
            for c in &def.consts {
                let name = self.w.consts[*c as usize].name;
                let list = index.by_member.entry(name.into()).or_default();
                list.push((t as u32, Member::Const(*c)));
            }
        }
        for (h, own) in &index.own {
            for name in own.keys() {
                index.owners.entry(name.clone()).or_default().push(*h);
            }
        }
        index
    }

    pub fn fn_name(&self, f: u32) -> &'p Name {
        &self.w.fns[f as usize].hir.name
    }

    // Associated types.

    /// Associated type `name` of this very trait.
    pub fn assoc(&self, t: u32, name: &str) -> Option<u32> {
        let def = &self.w.traits[t as usize];
        let at = def.hir.types.iter().position(|a| *a.name == *name)?;
        Some(def.assoc + at as u32)
    }

    /// `name` in trait `t` seen with `args`, or in one of its parents.
    fn assoc_above(&self, t: u32, args: &Args, name: &str, deep: u32) -> Option<(u32, Args)> {
        if let Some(a) = self.assoc(t, name) {
            return Some((a, args.clone()));
        }
        if deep > 8 {
            return None;
        }
        self.supers(t)
            .iter()
            .find_map(|(s, a)| self.assoc_above(*s, &subst_all(a, args), name, deep + 1))
    }

    /// Parents of a trait, their arguments written with its parameters.
    pub fn supers(&self, t: u32) -> Arc<Vec<(u32, Args)>> {
        lazy(0, t, &self.supers, || {
            let def = &self.w.traits[t as usize];
            let mut lower = self.in_trait(t);
            let mut preds = Vec::new();
            for p in &def.hir.supers {
                lower.bound(&Ty::Param(0), p, &mut preds);
            }
            for (of, bounds) in &def.hir.generics.bounds {
                if matches!(of, Written::Path(p) if p.single().is_some_and(|n| &**n == "Self")) {
                    for p in bounds {
                        lower.bound(&Ty::Param(0), p, &mut preds);
                    }
                }
            }
            preds
                .into_iter()
                .filter_map(|p| match p {
                    Pred::Is(t, a) if a.first() == Some(&Ty::Param(0)) => Some((t, a)),
                    _ => None,
                })
                .collect()
        })
    }

    /// What a trait promises about its associated type, written with the
    /// parameters of the trait.
    pub fn promises(&self, assoc: u32) -> Arc<Vec<Pred>> {
        lazy(1, assoc, &self.promises, || {
            let (t, at) = self.w.assocs[assoc as usize];
            let def = &self.w.traits[t as usize];
            let mut lower = self.in_trait(t);
            let this = Ty::Assoc(assoc, identity(self.trait_params(t).names.len()));
            let mut out = Vec::new();
            for p in &def.hir.types[at as usize].bounds {
                lower.bound(&this, p, &mut out);
            }
            out
        })
    }

    /// Parents too, and what they give.
    pub fn elaborate(&self, preds: &mut Vec<Pred>) {
        let mut at = 0;
        while at < preds.len() && preds.len() < 200 {
            if let Pred::Is(t, args) = preds[at].clone() {
                for (s, a) in self.supers(t).iter() {
                    let up = Pred::Is(*s, subst_all(a, &args));
                    if !preds.contains(&up) {
                        preds.push(up);
                    }
                }
                // `trait A: Iterator<Item = u8>`
                for g in self.given(t).iter() {
                    let g = g.subst(&args);
                    if !preds.contains(&g) {
                        preds.push(g);
                    }
                }
            }
            at += 1;
        }
    }

    fn given(&self, t: u32) -> Vec<Pred> {
        let params = self.trait_params(t);
        let gives = params.preds.iter();
        gives
            .filter(|p| matches!(p, Pred::Gives(..)))
            .cloned()
            .collect()
    }

    // Scopes.

    fn lower(&self, module: u32) -> Lower<'_, 'p> {
        Lower {
            c: self,
            module,
            names: Vec::new(),
            bounds: Vec::new(),
            this: None,
            of_trait: None,
            of_impl: None,
            hole: None,
            expression: false,
            new_params: None,
            opaque: None,
            deep: 0,
        }
    }

    fn in_trait(&self, t: u32) -> Lower<'_, 'p> {
        let def = &self.w.traits[t as usize];
        let mut lower = self.lower(def.module);
        lower.names.push(("Self".into(), 0));
        lower.this = Some(Ty::Param(0));
        lower.of_trait = Some(t);
        lower.enter(&def.hir.generics, 1);
        lower
    }

    fn in_impl(&self, i: u32) -> Lower<'_, 'p> {
        let def = &self.w.impls[i as usize];
        let mut lower = self.lower(def.module);
        if let Some(hir) = def.hir {
            lower.enter(&hir.generics, 0);
            lower.of_impl = Some(i);
            let this = lower.ty(&hir.target);
            lower.this = Some(this);
        }
        lower
    }

    pub fn in_owner(&self, owner: Owner, module: u32) -> Lower<'_, 'p> {
        let mut lower = match owner {
            Owner::Trait(t) => self.in_trait(t),
            Owner::Impl(i) => self.in_impl(i),
            Owner::None => self.lower(module),
        };
        lower.module = module;
        lower
    }

    /// The scope of the types written inside function `f`.
    pub fn in_fn(&self, f: u32) -> Lower<'_, 'p> {
        let def = &self.w.fns[f as usize];
        let mut lower = self.in_owner(def.owner, def.module);
        let outer = self.outer(def.owner);
        lower.enter(&def.hir.generics, outer as u32);
        lower
    }

    fn outer(&self, owner: Owner) -> usize {
        match owner {
            Owner::None => 0,
            Owner::Trait(t) => self.w.traits[t as usize].hir.generics.params.len() + 1,
            Owner::Impl(i) => self.w.impls[i as usize]
                .hir
                .map_or(0, |h| h.generics.params.len()),
        }
    }

    // Signatures.

    fn fill(&self, lower: &mut Lower<'_, 'p>, generics: &'p Generics, out: &mut Params) {
        for g in &generics.params {
            out.names.push(g.name.clone());
            out.constant.push(g.constant);
            let default = g.default.as_ref().filter(|_| !g.constant);
            out.defaults.push(default.map(|d| lower.ty(d)));
        }
        for (of, bounds) in &generics.bounds {
            let of = lower.ty(of);
            for b in bounds {
                lower.bound(&of, b, &mut out.preds);
            }
        }
    }

    pub fn data_params(&self, d: u32) -> Arc<Params> {
        lazy(2, d, &self.datas, || {
            let def = &self.w.datas[d as usize];
            let mut lower = self.lower(def.module);
            lower.enter(&def.hir.generics, 0);
            lower.this = Some(Ty::Data(d, identity(def.hir.generics.params.len())));
            let mut out = Params::default();
            self.fill(&mut lower, &def.hir.generics, &mut out);
            out
        })
    }

    pub fn trait_params(&self, t: u32) -> Arc<Params> {
        // The number of parameters must be right even while they are read.
        if BUSY.with_borrow(|b| b.contains(&(3, t))) {
            let hir = &self.w.traits[t as usize].hir.generics;
            let mut out = Params::default();
            out.names.push("Self".into());
            out.names.extend(hir.params.iter().map(|p| p.name.clone()));
            out.defaults = vec![None; out.names.len()];
            out.constant = vec![false; out.names.len()];
            return Arc::new(out);
        }
        lazy(3, t, &self.traits, || {
            let def = &self.w.traits[t as usize];
            let mut lower = self.in_trait(t);
            let mut out = Params {
                names: vec!["Self".into()],
                constant: vec![false],
                defaults: vec![None],
                ..Params::default()
            };
            self.fill(&mut lower, &def.hir.generics, &mut out);
            for p in &def.hir.supers {
                lower.bound(&Ty::Param(0), p, &mut out.preds);
            }
            out
        })
    }

    fn alias(&self, a: u32) -> Arc<(Params, Ty)> {
        if let Some(found) = self.aliases[a as usize].get() {
            return found.clone();
        }
        if BUSY.with_borrow(|b| b.contains(&(4, a))) {
            return Arc::new((Params::default(), Ty::Unknown(Why::Deep)));
        }
        BUSY.with_borrow_mut(|b| b.push((4, a)));
        let def = &self.w.aliases[a as usize];
        let mut lower = self.lower(def.module);
        lower.enter(def.generics, 0);
        let mut out = Params::default();
        self.fill(&mut lower, def.generics, &mut out);
        let ty = lower.ty(def.value);
        BUSY.with_borrow_mut(|b| b.pop());
        self.aliases[a as usize]
            .get_or_init(|| Arc::new((out, ty)))
            .clone()
    }

    pub fn head(&self, i: u32) -> Arc<Head_> {
        lazy(5, i, &self.heads, || {
            let def = &self.w.impls[i as usize];
            let Some(hir) = def.hir else {
                return self.derived(def);
            };
            let mut lower = self.in_impl(i);
            let mut out = Head_ {
                target: lower.this.clone(),
                ..Head_::default()
            };
            self.fill(&mut lower, &hir.generics, &mut out.params);
            if let (Some(path), Some(this)) = (&hir.of, &out.target) {
                let mut preds = Vec::new();
                lower.bound(this, path, &mut preds);
                out.of = preds.into_iter().find_map(|p| match p {
                    Pred::Is(t, a) => Some((t, a)),
                    Pred::Gives(..) => None,
                });
                match &out.of {
                    Some((t, _)) => {
                        for a in &hir.types {
                            if let (Some(id), Some(v)) = (self.assoc(*t, &a.name), &a.value) {
                                out.types.push((id, lower.ty(v)));
                            }
                        }
                    }
                    // The trait is not known: neither are its methods.
                    None => out.target = None,
                }
            }
            out
        })
    }

    /// `#[derive(Clone)] struct A<T>` is `impl<T: Clone> Clone for A<T>`.
    fn derived(&self, def: &ImplDef<'p>) -> Head_ {
        let Derived {
            data: d,
            path,
            name,
            also,
        } = def.derived.expect("a derived impl");
        let trait_of = |p: &Path| {
            let f = self.w.path(def.module, p, Space::Type, false)?;
            match f.def {
                Def::Trait(t) if f.used == p.segs.len() => Some(t),
                _ => None,
            }
        };
        let known = |name: &str| match self.w.known(name) {
            Some(Def::Trait(t)) => Some(t),
            _ => None,
        };
        let of = if also.is_empty() {
            trait_of(path).or_else(|| match name {
                "Debug" => known("core.fmt.Debug"),
                "Hash" => known("core.hash.Hash"),
                "Error" => known("core.error.Error"),
                _ => self.w.own_trait(def.module, path, name),
            })
        } else {
            known(also).filter(|t| trait_of(path) != Some(*t))
        };
        let Some(t) = of else {
            return Head_::default();
        };
        let params = self.data_params(d);
        let n = params.names.len();
        let mut out = Params {
            names: params.names.clone(),
            constant: params.constant.clone(),
            defaults: params.defaults.clone(),
            ..Params::default()
        };
        for (i, constant) in params.constant.iter().enumerate() {
            if !constant {
                out.preds.push(Pred::Is(t, args(vec![Ty::Param(i as u32)])));
            }
        }
        let this = Ty::Data(d, identity(n));
        let mut given = vec![this.clone()];
        for d in self.trait_params(t).defaults.iter().skip(1) {
            let next = match d {
                Some(d) => d.subst(&given),
                None if name == "AsRefStr" => Ty::Str,
                None => this.clone(),
            };
            given.push(next);
        }
        // A type around one field stands for it.
        let mut types = Vec::new();
        if self.known.deref.is_some_and(|k| k.0 == t) {
            let fields = self.field_types(d);
            match (fields[0].as_slice(), self.known.deref) {
                ([one], Some((_, target))) => types.push((target, one.clone())),
                _ => return Head_::default(),
            }
        }
        Head_ {
            params: out,
            of: Some((t, args(given))),
            target: Some(this),
            types,
        }
    }

    pub fn sig(&self, f: u32) -> Arc<Sig> {
        lazy(6, f, &self.fns, || {
            let def = &self.w.fns[f as usize];
            let mut lower = self.in_fn(f);
            let mut out = Sig::default();
            match def.owner {
                Owner::None => {}
                Owner::Trait(t) => {
                    let of = self.trait_params(t);
                    out.params.names.clone_from(&of.names);
                    out.params.constant.clone_from(&of.constant);
                    out.params.defaults.clone_from(&of.defaults);
                    // Its own parents follow from the first of these.
                    let n = of.names.len();
                    out.params.preds.push(Pred::Is(t, identity(n)));
                    let rest = of.preds.iter().filter(|p| match p {
                        Pred::Is(_, a) => a.first() != Some(&Ty::Param(0)),
                        Pred::Gives(..) => false,
                    });
                    out.params.preds.extend(rest.cloned());
                }
                Owner::Impl(i) => {
                    let of = self.head(i);
                    out.params.names.clone_from(&of.params.names);
                    out.params.constant.clone_from(&of.params.constant);
                    out.params.defaults.clone_from(&of.params.defaults);
                    out.params.preds.clone_from(&of.params.preds);
                }
            }
            out.params.outer = out.params.names.len();
            self.fill(&mut lower, &def.hir.generics, &mut out.params);
            lower.new_params = Some((out.params.names.len() as u32, Vec::new()));
            for p in &def.hir.params {
                let ty = lower.ty(p);
                out.inputs.push(ty);
            }
            let (_, preds) = lower.new_params.take().unwrap_or_default();
            for (n, more) in preds.into_iter().enumerate() {
                out.params.names.push(format!("impl {n}").into());
                out.params.constant.push(false);
                out.params.defaults.push(None);
                out.params.preds.extend(more);
            }
            lower.opaque = Some((f, identity(out.params.names.len()), Vec::new()));
            let ret = lower.ty(&def.hir.ret);
            out.opaques = lower.opaque.take().map(|o| o.2).unwrap_or_default();
            out.output = Some(if def.hir.is_async {
                Ty::Future(ret.into())
            } else {
                ret
            });
            out
        })
    }

    /// Types of the fields, by variant.
    pub fn field_types(&self, d: u32) -> Arc<Vec<Vec<Ty>>> {
        lazy(7, d, &self.fields, || {
            let def = &self.w.datas[d as usize];
            let mut lower = self.lower(def.module);
            lower.enter(&def.hir.generics, 0);
            lower.this = Some(Ty::Data(d, identity(def.hir.generics.params.len())));
            let variants = def.hir.variants.iter();
            variants
                .map(|v| v.fields.iter().map(|f| lower.ty(&f.1)).collect())
                .collect()
        })
    }

    pub fn const_type(&self, id: u32) -> Ty {
        let def = &self.w.consts[id as usize];
        if let Some(found) = self.consts[id as usize].get() {
            return (**found).clone();
        }
        let ty = self.in_owner(def.owner, def.module).ty(def.ty);
        (**self.consts[id as usize].get_or_init(|| Arc::new(ty))).clone()
    }
}

/// Turns written types into types, from one place of the program.
pub struct Lower<'c, 'p> {
    pub c: &'c Checker<'p>,
    pub module: u32,
    names: Vec<(Name, u32)>,
    bounds: Vec<&'p (Written, Vec<Path>)>,
    pub this: Option<Ty>,
    of_trait: Option<u32>,
    pub of_impl: Option<u32>,
    /// What `_` stands for: a new variable inside a body.
    pub hole: Option<u32>,
    /// Arguments left out are to be inferred, not the default ones.
    pub expression: bool,
    /// `impl Trait` of a parameter: a new type parameter.
    new_params: Option<(u32, Vec<Vec<Pred>>)>,
    /// `impl Trait` of the result of a function.
    opaque: Option<(u32, Args, Vec<Vec<Pred>>)>,
    deep: u32,
}

impl<'p> Lower<'_, 'p> {
    fn enter(&mut self, generics: &'p Generics, from: u32) {
        for (i, g) in generics.params.iter().enumerate() {
            self.names.push((g.name.clone(), from + i as u32));
        }
        self.bounds.extend(&generics.bounds);
    }

    /// A type to be found: a variable numbered by `hole`, which the caller creates.
    fn any(&mut self) -> Ty {
        match &mut self.hole {
            Some(next) => {
                *next += 1;
                Ty::Var(*next - 1)
            }
            None => Ty::Unknown(Why::Expression),
        }
    }

    pub fn param(&self, name: &str) -> Option<u32> {
        let found = self.names.iter().rev().find(|n| *n.0 == *name);
        found.map(|n| n.1)
    }

    pub fn ty(&mut self, w: &Written) -> Ty {
        self.deep += 1;
        let out = if self.deep > DEEP {
            Ty::Unknown(Why::Deep)
        } else {
            self.one(w)
        };
        self.deep -= 1;
        out
    }

    fn one(&mut self, w: &Written) -> Ty {
        match w {
            Written::Any => self.any(),
            Written::Never => Ty::Never,
            Written::Ref(m, t) => self.ty(t).reference(*m),
            Written::Ptr(m, t) => Ty::Ptr(*m, self.ty(t).into()),
            Written::Slice(t) => Ty::Slice(self.ty(t).into()),
            Written::Array(t) => Ty::Array(self.ty(t).into()),
            Written::Tuple(many) => Ty::Tuple(args(many.iter().map(|t| self.ty(t)).collect())),
            Written::Fn(params, ret) => {
                let params = args(params.iter().map(|t| self.ty(t)).collect());
                Ty::FnPtr(params, self.ty(ret).into())
            }
            Written::Dyn(bounds) => self.object(bounds),
            Written::Impl(bounds) => {
                if let Some((next, _)) = &mut self.new_params {
                    let this = Ty::Param(*next);
                    *next += 1;
                    let at = self.new_params.as_mut().map_or(0, |n| {
                        n.1.push(Vec::new());
                        n.1.len() - 1
                    });
                    let mut preds = Vec::new();
                    for b in bounds {
                        self.bound(&this, b, &mut preds);
                    }
                    if let Some(n) = &mut self.new_params {
                        n.1[at] = preds;
                    }
                    return this;
                }
                if let Some((f, all, list)) = &mut self.opaque {
                    let at = list.len() as u32;
                    let this = Ty::Opaque(*f, at, all.clone());
                    list.push(Vec::new());
                    let mut preds = Vec::new();
                    for b in bounds {
                        self.bound(&this, b, &mut preds);
                    }
                    if let Some(o) = &mut self.opaque {
                        o.2[at as usize] = preds;
                    }
                    return this;
                }
                Ty::Unknown(Why::Expression)
            }
            Written::Path(p) => self.path(p),
        }
    }

    fn object(&mut self, bounds: &[Path]) -> Ty {
        let this = Ty::Unknown(Why::Value);
        let mut preds = Vec::new();
        for b in bounds {
            self.bound(&this, b, &mut preds);
        }
        let (mut traits, mut binds) = (Vec::new(), Vec::new());
        for p in preds {
            match p {
                Pred::Is(t, a) => {
                    if a.first() == Some(&this) {
                        traits.push((t, a[1..].to_vec()));
                    }
                }
                Pred::Gives(id, _, t) => binds.push((id, t)),
            }
        }
        // `dyn Send + A` is `dyn A + Send`.
        let free = &self.c.known.free;
        traits.sort_by_key(|t| free.contains(&t.0));
        if traits.is_empty() {
            return Ty::Unknown(Why::LibraryResult);
        }
        Ty::Dyn(Arc::new(Dyn { traits, binds }))
    }

    /// The arguments of a type or trait: written, default or unknown.
    pub fn fill(&mut self, params: &Params, from: usize, first: &[Ty], given: &[Written]) -> Args {
        let mut out = first.to_vec();
        out.resize(from, Ty::Unknown(Why::Expression));
        let own = params.names.len().saturating_sub(from);
        for i in 0..own {
            let at = from + i;
            let ty = match given.get(i) {
                Some(_) if params.constant[at] => Ty::Unknown(Why::Expression),
                Some(w) => self.ty(w),
                None if params.constant[at] => Ty::Unknown(Why::Expression),
                None => match &params.defaults[at] {
                    Some(d) if !self.expression => d.subst(&out),
                    _ => self.any(),
                },
            };
            out.push(ty);
        }
        args(out)
    }

    pub fn data(&mut self, d: u32, given: &[Written]) -> Ty {
        // Not through `data_params` while those are being read.
        let hir = &self.c.w.datas[d as usize].hir.generics;
        if hir.params.is_empty() {
            return Ty::Data(d, Args::default());
        }
        let params = self.c.data_params(d);
        if params.names.is_empty() {
            let mut out: Vec<Ty> = given.iter().map(|g| self.ty(g)).collect();
            out.resize(hir.params.len(), Ty::Unknown(Why::Deep));
            return Ty::Data(d, args(out));
        }
        Ty::Data(d, self.fill(&params, 0, &[], given))
    }

    /// The trait `path` names, its arguments for `of`.
    pub fn a_trait(&mut self, of: &Ty, path: &Path, upto: usize) -> Option<(u32, Args)> {
        let (t, seg) = self.trait_named(path, upto)?;
        let params = self.c.trait_params(t);
        Some((
            t,
            self.fill(&params, 1, std::slice::from_ref(of), &seg.args),
        ))
    }

    fn trait_named<'a>(&self, path: &'a Path, upto: usize) -> Option<(u32, &'a Seg)> {
        let whole;
        let used = if path.of.is_some() || upto < path.segs.len() {
            whole = Path {
                global: path.global,
                of: None,
                segs: path.segs[..upto].to_vec(),
            };
            &whole
        } else {
            path
        };
        let f = self.c.w.path(self.module, used, Space::Type, false)?;
        match f.def {
            Def::Trait(t) if f.used == upto => Some((t, &path.segs[upto - 1])),
            _ => None,
        }
    }

    /// `of: path`, as predicates.
    pub fn bound(&mut self, of: &Ty, path: &Path, out: &mut Vec<Pred>) {
        self.deep += 1;
        if self.deep <= DEEP {
            if let Some((t, all)) = self.a_trait(of, path, path.segs.len()) {
                out.push(Pred::Is(t, all.clone()));
                let seg = path.segs.last().expect("a trait has a name");
                for (name, w) in &seg.binds {
                    let found = match self.c.known.output {
                        // `Fn(A) -> B`
                        Some(o) if seg.call => Some((o, all.clone())),
                        _ => self.c.assoc_above(t, &all, name, 0),
                    };
                    let Some((id, a)) = found else {
                        continue;
                    };
                    if let Written::Impl(bounds) = w {
                        let this = Ty::Assoc(id, a);
                        for b in bounds {
                            self.bound(&this, b, out);
                        }
                    } else {
                        let ty = self.ty(w);
                        out.push(Pred::Gives(id, a, ty));
                    }
                }
            }
        }
        self.deep -= 1;
    }

    fn path(&mut self, p: &Path) -> Ty {
        if let Some(of) = &p.of {
            let (of, upto) = (&of.0, of.1 as usize);
            let this = self.ty(of);
            if upto == 0 {
                return match p.segs.first() {
                    None => this,
                    Some(s) => self.shorthand(&this, &s.name),
                };
            }
            let Some(name) = p.segs.get(upto) else {
                return Ty::Unknown(Why::Expression);
            };
            return match self.a_trait(&this, p, upto) {
                Some((t, a)) => match self.c.assoc_above(t, &a, &name.name, 0) {
                    Some((id, a)) => Ty::Assoc(id, a),
                    None => Ty::Unknown(Why::Member),
                },
                None => Ty::Unknown(Why::LibraryResult),
            };
        }
        let Some(first) = p.segs.first() else {
            return Ty::Unknown(Why::Expression);
        };
        if !p.global {
            let base = match self.param(&first.name) {
                Some(i) => Some(Ty::Param(i)),
                None if &*first.name == "Self" => match &self.this {
                    Some(t) => Some(t.clone()),
                    None => return Ty::Unknown(Why::Expression),
                },
                None => None,
            };
            if let Some(mut ty) = base {
                for s in &p.segs[1..] {
                    ty = self.shorthand(&ty, &s.name);
                }
                return ty;
            }
        }
        let Some(f) = self.c.w.path(self.module, p, Space::Type, false) else {
            return Ty::Unknown(Why::Name);
        };
        let given = &p.segs[f.used - 1].args;
        let ty = match f.def {
            Def::Data(d) => self.data(d, given),
            Def::Alias(a) => {
                let found = self.c.alias(a);
                if found.0.names.is_empty() {
                    found.1.clone()
                } else {
                    let a = self.fill(&found.0, 0, &[], given);
                    found.1.subst(&a)
                }
            }
            Def::Plain(name) => plain(name),
            Def::Outside(n) => return Ty::Outside(n),
            // `Box<Trait>` of the 2015 edition.
            Def::Trait(_) if f.used == p.segs.len() => {
                return self.object(std::slice::from_ref(p));
            }
            _ => return Ty::Unknown(Why::Name),
        };
        p.segs[f.used..]
            .iter()
            .fold(ty, |ty, s| self.shorthand(&ty, &s.name))
    }

    /// `T::Name`: of which trait?
    fn shorthand(&mut self, of: &Ty, name: &str) -> Ty {
        self.deep += 1;
        let out = if self.deep > DEEP {
            None
        } else {
            self.short(of, name)
        };
        self.deep -= 1;
        out.unwrap_or(Ty::Unknown(Why::Member))
    }

    fn short(&mut self, of: &Ty, name: &str) -> Option<Ty> {
        let c = self.c;
        let made = |found: Option<(u32, Args)>| found.map(|(id, a)| Ty::Assoc(id, a));
        if self.this.as_ref() == Some(of) {
            if let Some(t) = self.of_trait {
                let n = c.w.traits[t as usize].hir.generics.params.len() + 1;
                if let Some(id) = c.assoc(t, name) {
                    return Some(Ty::Assoc(id, identity(n)));
                }
                if let Some(ty) = made(c.assoc_above(t, &identity(n), name, 0)) {
                    return Some(ty);
                }
            }
            if let Some(hir) = self.of_impl.and_then(|i| c.w.impls[i as usize].hir) {
                let own = hir.types.iter().find(|a| *a.name == *name);
                if let Some(v) = own.and_then(|a| a.value.as_ref()) {
                    return Some(self.ty(v));
                }
                if let Some(path) = &hir.of {
                    let (t, a) = self.a_trait(of, path, path.segs.len())?;
                    if let Some(ty) = made(c.assoc_above(t, &a, name, 0)) {
                        return Some(ty);
                    }
                }
            }
        }
        for (w, paths) in self.bounds.clone() {
            let same = match (w, of) {
                (Written::Path(p), Ty::Param(i)) => {
                    p.single().is_some_and(|n| self.param(n) == Some(*i))
                }
                (Written::Path(p), Ty::Assoc(..)) if p.segs.len() > 1 || p.of.is_some() => {
                    self.ty(w) == *of
                }
                _ => false,
            };
            if !same {
                continue;
            }
            for p in paths {
                let Some((t, _)) = self.trait_named(p, p.segs.len()) else {
                    continue;
                };
                if !self.declares(t, name, 0) {
                    continue;
                }
                let (t, a) = self.a_trait(of, p, p.segs.len())?;
                if let Some(ty) = made(c.assoc_above(t, &a, name, 0)) {
                    return Some(ty);
                }
            }
        }
        if let Ty::Assoc(id, a) = of {
            for p in c.promises(*id).iter() {
                if let Pred::Is(t, b) = p {
                    if let Some(ty) = made(c.assoc_above(*t, &subst_all(b, a), name, 0)) {
                        return Some(ty);
                    }
                }
            }
        }
        None
    }

    fn declares(&self, t: u32, name: &str, deep: u32) -> bool {
        self.c.assoc(t, name).is_some()
            || deep < 8
                && self
                    .c
                    .supers(t)
                    .iter()
                    .any(|s| self.declares(s.0, name, deep + 1))
    }
}

pub fn plain(name: &str) -> Ty {
    match name {
        "str" => Ty::Str,
        "bool" => Ty::Bool,
        "char" => Ty::Char,
        "never" | "!" => Ty::Never,
        n => super::read::NUMBERS
            .iter()
            .find(|p| p.0 == n)
            .map_or(Ty::Unknown(Why::Name), |p| Ty::Num(p.1)),
    }
}

/// The variant `v` of `d` as a value: a function of its fields, or the type.
pub fn variant_hir<'p>(w: &World<'p>, d: u32, v: u32) -> &'p hir::Variant {
    &w.datas[d as usize].hir.variants[v as usize]
}
