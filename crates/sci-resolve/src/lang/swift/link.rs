//! Who a Swift call reaches, once every file is there.
use super::form::*;
use super::types::{no, vague, Fits, Sub, Ty};
use super::world::{file, Field, World};
use crate::link::{parallel, Answer, Id, Project, Target, Why};
use crate::unit::{ClassDecl, FnDecl, Name, Owner, Unit};
use sci_uast::{flag, Op};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::rc::Rc;

const MAX_DEPTH: u32 = 140;
/// Evaluations for one call.
const FUEL: u32 = 120_000;

/// Answers for the Swift of a project.
pub(crate) fn resolve(p: &mut Project, out: &mut [Vec<Answer>]) {
    let todo: Vec<u32> = (0..p.units.len() as u32)
        .filter(|u| !p.units[*u as usize].library && file(&p.units[*u as usize]).is_some_and(|f| !f.calls.is_empty()))
        .collect();
    if todo.is_empty() {
        return;
    }
    let world = World::new(&p.units);
    let found = parallel(&todo, || Eval::new(&p.units, &world), |eval, u| {
        // What was found for another file depends on the order of the threads.
        eval.forget();
        let calls = p.units[u as usize].calls.len() as u32;
        (0..calls).map(|site| eval.answer(p, u, site)).collect::<Vec<Answer>>()
    });
    for (u, answers) in found {
        out[u as usize] = answers;
    }
}

/// How a call was read, and what each of its parts is, for whoever debugs this.
pub(crate) fn explain(units: &[Unit], u: u32, site: u32) -> String {
    let world = World::new(units);
    let eval = Eval::new(units, &world);
    let call = &eval.file(u).calls[site as usize];
    let mut out = format!("{call:?}\n  {}\n", eval.told(&eval.reach(u, site)));
    let mut ex = match &call.callee {
        Callee::Member(of, _) | Callee::Value(of) => Some(of),
        _ => None,
    };
    while let Some(of) = ex {
        out.push_str(&format!("  of {}\n", eval.show(&eval.value(u, of))));
        ex = match of {
            Ex::Member(of, _) | Ex::Elem(of) | Ex::Index(of, _) | Ex::Part(of, _) | Ex::Some(of) | Ex::Maybe(of) | Ex::Case(of, ..) => Some(of),
            Ex::Var(v) => {
                let var = &eval.file(u).vars[*v as usize];
                out.push_str(&format!("  var {var:?}\n"));
                Some(&var.value).filter(|v| **v != Ex::No)
            }
            Ex::Site(s) if *s != site => {
                out.push_str(&explain(units, u, *s));
                None
            }
            _ => None,
        };
    }
    for arg in &call.args {
        out.push_str(&format!("  arg {:?} {}\n", arg.name, eval.show(&eval.value(u, &arg.value))));
    }
    out
}

type Memo<K, V> = RefCell<HashMap<K, Option<V>>>;

/// A type with what it takes its members from, nearest first.
#[derive(Default)]
struct Line {
    /// Each type, with its arguments seen from the first one; none for a protocol.
    types: Vec<(Id, Rc<[Ty]>)>,
    /// Bases that nobody describes.
    outside: Vec<Name>,
    unknown: bool,
}

/// One declaration that a name may reach, and what its names stand for there.
#[derive(Clone)]
struct Found {
    id: Id,
    sub: Rc<Sub>,
    /// How far up the line of the type it stands.
    rank: u32,
}

/// An argument that a call gives.
#[derive(Clone)]
struct Given {
    name: Option<Name>,
    ty: Ty,
    trailing: bool,
}

/// A declaration that takes the arguments of a call.
#[derive(Clone)]
struct Fit {
    id: Id,
    /// What each argument is asked to be.
    asks: Vec<Ty>,
    /// Type parameters that the call decides.
    vars: Vec<Name>,
    ret: Ty,
    omitted: u32,
    rank: u32,
    /// Its extension or itself says more of the type: `where Element == Int`.
    narrow: bool,
}

#[derive(Clone)]
enum Reach {
    Fits(Vec<Fit>),
    /// A type without an initializer that takes this.
    Built(Id, Ty),
    Lib(Name, Ty),
    /// A closure held in a variable: parameters and result.
    Held(Rc<[Ty]>, Ty),
    No(Why),
}

enum Look {
    Type(Ty),
    Decl(Id),
}

struct Eval<'p> {
    units: &'p [Unit],
    w: &'p World,
    lines: RefCell<HashMap<Id, Rc<Line>>>,
    lining: RefCell<HashSet<Id>>,
    /// Those of `where` that are being read: file and place.
    pinning: RefCell<HashSet<(u32, u32)>>,
    vars: Memo<(u32, u32), Ty>,
    returns: Memo<Id, Ty>,
    members: Memo<(Ty, Name), Ty>,
    held: Memo<(Ty, Name), Option<Ty>>,
    reached: Memo<(u32, u32), Rc<Reach>>,
    alone: Memo<(u32, u32), Ty>,
    sites: Memo<(u32, u32), Ty>,
    asked: Memo<(u32, u32, u16), Ty>,
    depth: Cell<u32>,
    /// Was something in progress asked for in vain since the current evaluation began?
    cut: Cell<bool>,
    fuel: Cell<u32>,
}

fn base(var: &str) -> &str {
    var.split('@').next().unwrap_or(var)
}

/// The sign of an operator that the project may declare.
fn sign(op: Op) -> &'static str {
    match op {
        Op::Add => "+",
        Op::Sub => "-",
        Op::Mul => "*",
        Op::Div => "/",
        Op::Mod => "%",
        Op::BitAnd => "&",
        Op::BitOr => "|",
        Op::BitXor => "^",
        Op::Shl => "<<",
        Op::Shr => ">>",
        _ => "",
    }
}

impl<'p> Eval<'p> {
    fn new(units: &'p [Unit], w: &'p World) -> Self {
        Self {
            units,
            w,
            lines: RefCell::default(),
            lining: RefCell::default(),
            pinning: RefCell::default(),
            vars: RefCell::default(),
            returns: RefCell::default(),
            members: RefCell::default(),
            held: RefCell::default(),
            reached: RefCell::default(),
            alone: RefCell::default(),
            sites: RefCell::default(),
            asked: RefCell::default(),
            depth: Cell::new(0),
            cut: Cell::new(false),
            fuel: Cell::new(FUEL),
        }
    }

    fn forget(&self) {
        self.vars.borrow_mut().clear();
        self.returns.borrow_mut().clear();
        self.members.borrow_mut().clear();
        self.held.borrow_mut().clear();
        self.reached.borrow_mut().clear();
        self.alone.borrow_mut().clear();
        self.sites.borrow_mut().clear();
        self.asked.borrow_mut().clear();
        self.lines.borrow_mut().clear();
    }

    fn show(&self, ty: &Ty) -> String {
        ty.show(&|id| self.class(id).path.to_string())
    }

    fn told(&self, reach: &Reach) -> String {
        match reach {
            Reach::Fits(fits) => {
                let one = |f: &Fit| {
                    let asks: Vec<String> = f.asks.iter().map(|t| self.show(t)).collect();
                    format!("{} {}({}) -> {}", self.unit(f.id.unit).path, self.decl(f.id).path, asks.join(", "), self.show(&f.ret))
                };
                fits.iter().map(one).collect::<Vec<_>>().join("\n  ")
            }
            Reach::Built(_, ty) => format!("built {}", self.show(ty)),
            Reach::Lib(name, ty) => format!("library {name} {}", self.show(ty)),
            Reach::Held(_, ty) => format!("held {}", self.show(ty)),
            Reach::No(why) => format!("{why:?}"),
        }
    }

    /// Memoised. What needed itself to be known is not kept for others: it would
    /// depend on who asked first.
    fn once<K: Hash + Eq + Clone, V: Clone>(&self, memo: &Memo<K, V>, key: K, deep: V, f: impl FnOnce() -> V) -> V {
        match memo.borrow().get(&key) {
            Some(Some(found)) => return found.clone(),
            Some(None) => {
                self.cut.set(true);
                return deep;
            }
            None => {}
        }
        let Some(depth) = self.enter() else { return deep };
        memo.borrow_mut().insert(key.clone(), None);
        let before = self.cut.replace(false);
        let out = f();
        self.depth.set(depth);
        // Asked again at the top, where nothing is in progress, it is final.
        if !self.cut.get() || depth == 0 {
            memo.borrow_mut().insert(key, Some(out.clone()));
            self.cut.set(before);
        } else {
            memo.borrow_mut().remove(&key);
        }
        out
    }

    /// One evaluation deeper, or `None` when it is enough.
    fn enter(&self) -> Option<u32> {
        let (depth, fuel) = (self.depth.get(), self.fuel.get());
        if depth >= MAX_DEPTH || fuel == 0 {
            self.cut.set(true);
            return None;
        }
        self.fuel.set(fuel - 1);
        self.depth.set(depth + 1);
        Some(depth)
    }

    fn unit(&self, u: u32) -> &'p Unit {
        &self.units[u as usize]
    }

    fn file(&self, u: u32) -> &'p File {
        file(&self.units[u as usize]).expect("a file of Swift")
    }

    fn class(&self, id: Id) -> &'p ClassDecl {
        &self.unit(id.unit).classes[id.item as usize]
    }

    fn form(&self, id: Id) -> &'p Class {
        &self.file(id.unit).classes[id.item as usize]
    }

    fn decl(&self, id: Id) -> &'p FnDecl {
        &self.unit(id.unit).functions[id.item as usize]
    }

    fn func(&self, id: Id) -> &'p Func {
        &self.file(id.unit).functions[id.item as usize]
    }

    fn key(&self, body: Id) -> Id {
        self.w.keys.get(&body).copied().unwrap_or(body)
    }

    fn protocol(&self, id: Id) -> bool {
        self.class(id).op == Op::Interface
    }

    /// The type or the extension that holds a function.
    fn body(&self, id: Id) -> Option<Id> {
        match self.decl(id).owner {
            Owner::Class(c) => Some(Id { unit: id.unit, item: c }),
            _ => None,
        }
    }

    // ----------------------------------------------------------------- types

    /// A type of the standard library.
    fn known(&self, name: &str, args: &[Ty]) -> Ty {
        let ids = self.w.types.get(name).map_or(&[][..], |v| v);
        let own = ids.iter().find(|id| super::world::STANDARD.contains(&&*self.file(id.unit).module));
        match own.or_else(|| ids.iter().find(|id| self.unit(id.unit).library)) {
            Some(id) => Ty::Obj(*id, args.into()),
            None => Ty::LibObj(format!("Swift.{name}").into()),
        }
    }

    fn is(&self, ty: &Ty, name: &str) -> bool {
        matches!(ty, Ty::Obj(id, _) if &*self.class(*id).name == name && self.unit(id.unit).library)
    }

    /// `Self` inside a type or one of its extensions.
    fn inside(&self, body: Id) -> Ty {
        let key = self.key(body);
        if self.protocol(key) {
            return Ty::Own(body);
        }
        let held = &self.form(body).held;
        let arg = |var: &Name| match held.iter().find(|(_, of)| **of == *base(var)) {
            Some((own, _)) => self.pinned(own, &[]).unwrap_or(Ty::Var(own.clone())),
            None => Ty::Var(var.clone()),
        };
        Ty::Obj(key, self.class(key).vars.iter().map(arg).collect())
    }

    /// What `where` says that `var.path` is.
    fn pinned(&self, var: &Name, path: &[Name]) -> Option<Ty> {
        let bounds = self.w.bounds.get(var)?;
        bounds.iter().find_map(|(u, i)| {
            let bound = &self.file(*u).bounds[*i as usize];
            if !bound.same || *bound.path != *path {
                return None;
            }
            // `where Value == Value.Element`: it is said by itself, which says nothing.
            if !self.pinning.borrow_mut().insert((*u, *i)) {
                self.cut.set(true);
                return None;
            }
            let ty = self.ty(*u, &bound.ty);
            self.pinning.borrow_mut().remove(&(*u, *i));
            Some(ty)
        })
    }

    /// The parameter that a type starts from, and the names after it.
    fn root(&self, ty: &Ty) -> Option<(Vec<Name>, Vec<Vec<Name>>)> {
        let (mut at, mut path) = (ty.clone(), Vec::new());
        loop {
            at = match at {
                Ty::Of(of, name) => {
                    path.insert(0, name);
                    (*of).clone()
                }
                Ty::Var(name) => return Some((vec![name], vec![path])),
                Ty::Own(body) => {
                    // `where Self: P`, `where Element: P`
                    let (mut names, mut paths) = (Vec::new(), Vec::new());
                    for (own, of) in &self.form(body).held {
                        if &**of == "Self" {
                            names.push(own.clone());
                            paths.push(path.clone());
                        } else if path.first() == Some(of) {
                            names.push(own.clone());
                            paths.push(path[1..].to_vec());
                        }
                    }
                    return Some((names, paths));
                }
                _ => return None,
            };
        }
    }

    /// What is known of a type that is only a name: protocols, a class.
    fn bounds(&self, ty: &Ty) -> Vec<Ty> {
        let mut out = Vec::new();
        if let Ty::Own(body) = ty {
            out.push(Ty::Obj(self.key(*body), [].into()));
        }
        if let Some((names, paths)) = self.root(ty) {
            for (name, path) in names.iter().zip(&paths) {
                for (u, i) in self.w.bounds.get(name).into_iter().flatten() {
                    let bound = &self.file(*u).bounds[*i as usize];
                    if bound.path == *path && !bound.same {
                        out.push(self.ty(*u, &bound.ty));
                    }
                }
                // The extension adds to what the type says of its own parameter.
                if let (Some((body, of)), true) = (self.w.held.get(name), path.is_empty()) {
                    let vars = &self.class(self.key(*body)).vars;
                    out.extend(vars.iter().filter(|v| *base(v) == **of && *v != name).flat_map(|v| self.bounds(&Ty::Var(v.clone()))));
                }
            }
        }
        if let Ty::Of(of, name) = ty {
            for (key, _) in self.line_of(of).iter().filter(|(key, _)| self.protocol(*key)) {
                let Some(promise) = self.w.nested.get(key).and_then(|n| n.get(name)) else { continue };
                let form = self.form(*promise);
                let sub = Sub::own(self.body_of(*promise), (**of).clone());
                out.extend(form.bases.iter().map(|b| self.put(&self.ty(promise.unit, b), &sub)));
            }
        }
        out
    }

    /// The body that a nested type is declared in.
    fn body_of(&self, id: Id) -> Id {
        self.class(id).outer.map_or(id, |o| Id { unit: id.unit, item: o })
    }

    /// The types whose members `ty` has, with their arguments.
    fn line_of(&self, ty: &Ty) -> Vec<(Id, Rc<[Ty]>)> {
        let mut out: Vec<(Id, Rc<[Ty]>)> = Vec::new();
        let mut add = |part: &Ty| {
            if let Ty::Obj(id, args) = part {
                let line = self.line(*id);
                let sub = Sub::args(&self.class(*id).vars, args);
                for (i, (key, seen)) in line.types.iter().enumerate() {
                    let seen = if i == 0 { args.clone() } else { seen.iter().map(|t| self.put(t, &sub)).collect() };
                    if !out.iter().any(|(k, _)| k == key) {
                        out.push((*key, seen));
                    }
                }
            }
        };
        match ty {
            Ty::Obj(..) => add(ty),
            Ty::Var(_) | Ty::Of(..) | Ty::Own(_) => {
                let mut left = self.bounds(ty);
                while let Some(part) = left.pop() {
                    match part {
                        Ty::And(parts) => left.extend(parts.iter().cloned()),
                        part => add(&part),
                    }
                }
            }
            Ty::And(parts) => parts.iter().for_each(add),
            _ => {}
        }
        out
    }

    fn line(&self, id: Id) -> Rc<Line> {
        if let Some(line) = self.lines.borrow().get(&id) {
            return line.clone();
        }
        let mut line = Line::default();
        if !self.lining.borrow_mut().insert(id) {
            line.types.push((id, self.class(id).vars.iter().map(|v| Ty::Var(v.clone())).collect()));
            self.cut.set(true);
            return Rc::new(line);
        }
        let own: Rc<[Ty]> = self.class(id).vars.iter().map(|v| Ty::Var(v.clone())).collect();
        line.types.push((id, own));
        if self.class(id).op == Op::Impl {
            line.outside.push(self.class(id).name.clone());
        }
        let mut promised: Vec<Id> = Vec::new();
        for body in self.w.bodies.get(&id).into_iter().flatten() {
            let form = self.form(*body);
            // What the extension calls `Element` is what the type calls so.
            let sub = self.unheld(*body, &self.whole(id), &line.types[0].1.clone());
            let mut bases: Vec<Ty> = form.bases.iter().map(|b| self.put(&self.ty(body.unit, b), &sub)).collect();
            // `extension P where Self: UIView`: a promise, not a base.
            while let Some(part) = bases.pop() {
                match part {
                    Ty::And(parts) => bases.extend(parts.iter().cloned()),
                    Ty::Obj(b, args) if self.class(b).op == Op::Struct && !self.class(b).value && b != id => {
                        let (above, sub) = (self.line(b), Sub::args(&self.class(b).vars, &args));
                        line.outside.extend(above.outside.iter().cloned());
                        line.unknown |= above.unknown;
                        for (key, seen) in &above.types {
                            if self.protocol(*key) {
                                promised.push(*key);
                            } else if !line.types.iter().any(|t| t.0 == *key) {
                                line.types.push((*key, seen.iter().map(|t| self.put(t, &sub)).collect()));
                            }
                        }
                    }
                    Ty::Obj(b, _) if self.protocol(b) => {
                        // Nearer than what it builds on.
                        let above = self.line(b);
                        line.outside.extend(above.outside.iter().cloned());
                        line.unknown |= above.unknown;
                        promised.extend(above.types.iter().map(|t| t.0));
                    }
                    Ty::Obj(b, _) if self.class(b).op == Op::Impl => line.outside.push(self.class(b).name.clone()),
                    // `enum A: Int`
                    Ty::Obj(..) => promised.extend(self.promise("RawRepresentable")),
                    Ty::Lib(name) | Ty::LibObj(name) => line.outside.push(name),
                    Ty::No(_) => line.unknown = true,
                    _ => {}
                }
            }
        }
        if matches!(self.class(id).op, Op::Enum) {
            promised.extend(["Hashable", "Equatable"].iter().flat_map(|p| self.promise(p)));
        }
        // One that others build on comes after them all.
        let mut order: Vec<Id> = Vec::new();
        for one in promised {
            order.retain(|o| *o != one);
            order.push(one);
        }
        line.types.extend(order.into_iter().filter(|o| *o != id).map(|o| (o, [].into())));
        line.outside.dedup();
        self.lining.borrow_mut().remove(&id);
        let line = Rc::new(line);
        if self.lining.borrow().is_empty() {
            self.lines.borrow_mut().insert(id, line.clone());
        }
        line
    }

    fn promise(&self, name: &str) -> Option<Id> {
        match self.known(name, &[]) {
            Ty::Obj(id, _) => Some(id),
            _ => None,
        }
    }

    fn whole(&self, id: Id) -> Ty {
        Ty::Obj(id, self.class(id).vars.iter().map(|v| Ty::Var(v.clone())).collect())
    }

    /// What the names that only a `where` mentions stand for, when `of` has the
    /// arguments `args`.
    fn unheld(&self, body: Id, of: &Ty, args: &Rc<[Ty]>) -> Sub {
        let key = self.key(body);
        let vars = &self.class(key).vars;
        let mut sub = Sub::args(vars, args);
        if self.protocol(key) {
            sub.own = Some((body, of.clone()));
            sub.names.clear();
            sub.values.clear();
            return sub;
        }
        for (own, name) in &self.form(body).held {
            let at = vars.iter().position(|v| *base(v) == **name);
            sub.names.push(own.clone());
            sub.values.push(match at {
                Some(at) => args.get(at).cloned().unwrap_or_else(no),
                None if &**name == "Self" => of.clone(),
                None => no(),
            });
        }
        sub
    }

    /// Replaces the names of `sub`, then looks for what `A.Element` has become.
    fn put(&self, ty: &Ty, sub: &Sub) -> Ty {
        ty.put(sub, &|of, name| self.assoc(of, name))
    }

    /// `ty.name`, a type.
    fn assoc(&self, ty: &Ty, name: &Name) -> Ty {
        self.once(&self.members, (ty.clone(), name.clone()), no(), || self.a_member_type(ty, name))
    }

    fn a_member_type(&self, ty: &Ty, name: &Name) -> Ty {
        match ty {
            Ty::No(why) => Ty::No(*why),
            Ty::Lib(_) | Ty::LibObj(_) => Ty::No(Why::LibraryResult),
            Ty::Lit(_) | Ty::List(_) | Ty::Dict(..) => self.assoc(&self.settled(ty), name),
            Ty::And(parts) => parts.iter().map(|p| self.assoc(p, name)).find(|t| !vague(t)).unwrap_or_else(no),
            Ty::Var(_) | Ty::Of(..) | Ty::Own(_) => {
                if let Some((names, paths)) = self.root(ty) {
                    for (own, mut path) in names.iter().zip(paths) {
                        path.push(name.clone());
                        if let Some(found) = self.pinned(own, &path) {
                            return found;
                        }
                    }
                }
                if let Ty::Own(body) = ty {
                    // `extension Sequence where Element == Int`
                    let own = self.form(*body).held.iter().find(|h| h.1 == *name);
                    if let Some(found) = own.and_then(|h| self.pinned(&h.0, &[])) {
                        return found;
                    }
                }
                for bound in self.bounds(ty) {
                    let Ty::Obj(id, args) = &bound else { continue };
                    // `some Sequence<Int>`
                    let at = self.class(*id).vars.iter().position(|v| *base(v) == **name);
                    if let Some(arg) = at.and_then(|i| args.get(i)).filter(|a| !vague(a)) {
                        return arg.clone();
                    }
                    if !self.protocol(*id) {
                        return self.assoc(&bound, name);
                    }
                }
                for (key, _) in self.line_of(ty) {
                    if let Some(found) = self.alias_in(key, name, ty) {
                        return found;
                    }
                }
                Ty::Of(Rc::new(ty.clone()), name.clone())
            }
            Ty::Obj(id, _) => {
                let line = self.line_of(ty);
                for (key, seen) in line.iter().filter(|(k, _)| !self.protocol(*k) || k == id) {
                    let at = self.class(*key).vars.iter().position(|v| *base(v) == **name);
                    if let Some(at) = at {
                        return seen.get(at).cloned().unwrap_or_else(no);
                    }
                    if self.protocol(*key) {
                        continue;
                    }
                    if let Some(inner) = self.w.nested.get(key).and_then(|n| n.get(name)) {
                        let sub = self.unheld(self.body_of(*inner), ty, seen);
                        return self.put(&self.instance(*inner, vec![]), &sub);
                    }
                }
                if self.protocol(*id) {
                    return self.alias_in(*id, name, ty).unwrap_or_else(no);
                }
                self.witnessed(ty, name, &line)
            }
            _ => no(),
        }
    }

    /// A type that protocol `key` gives a name to, for `ty`.
    fn alias_in(&self, key: Id, name: &Name, ty: &Ty) -> Option<Ty> {
        let inner = *self.w.nested.get(&key).filter(|_| self.protocol(key))?.get(name)?;
        if self.form(inner).alias == Type::No || self.promised(inner) {
            return None;
        }
        let sub = Sub::own(self.body_of(inner), ty.clone());
        Some(self.put(&self.instance(inner, vec![]), &sub))
    }

    /// `associatedtype A`
    fn promised(&self, id: Id) -> bool {
        self.class(id).op == Op::Alias && self.protocol(self.body_of(id))
    }

    /// The type that `ty` has for the promise `name` of its protocols: said by one
    /// of its members, or by the protocol.
    fn witnessed(&self, ty: &Ty, name: &Name, line: &[(Id, Rc<[Ty]>)]) -> Ty {
        let protocols: Vec<Id> = line.iter().map(|l| l.0).filter(|k| self.protocol(*k)).collect();
        for key in &protocols {
            let mut wants: Vec<(&Name, Option<Id>, Option<Field>)> = Vec::new();
            for (asked, ids) in self.w.methods.get(key).into_iter().flatten() {
                wants.extend(ids.iter().filter(|i| self.decl(**i).flags & flag::DECLARATION != 0).map(|i| (asked, Some(*i), None)));
            }
            for (asked, fields) in self.w.fields.get(key).into_iter().flatten() {
                wants.extend(fields.iter().map(|f| (asked, None, Some(*f))));
            }
            wants.sort_by_key(|(n, id, _)| ((*n).clone(), *id));
            for (asked, method, field) in wants {
                let own = Ty::Of(Rc::new(Ty::Own(*key)), name.clone());
                let pair = |a: &Ty, b: &Ty| a.matched(&own, b);
                if let Some(field) = field {
                    let want = self.ty(field.unit, &self.file(field.unit).vars[field.var as usize].ty);
                    if want.mentions(&own) {
                        if let Some(found) = self.declared(ty, asked, line).and_then(|have| pair(&want, &have)) {
                            return found;
                        }
                    }
                    continue;
                }
                let Some(method) = method else { continue };
                let (params, ret) = (self.signature(method), self.returned(method));
                if !ret.mentions(&own) && !params.iter().any(|p| p.mentions(&own)) {
                    continue;
                }
                for (owner, seen) in line.iter().filter(|l| !self.protocol(l.0)) {
                    for have in self.w.methods.get(owner).and_then(|m| m.get(asked)).into_iter().flatten() {
                        if self.func(*have).keys != self.func(method).keys {
                            continue;
                        }
                        let sub = self.body(*have).map(|b| self.unheld(b, ty, seen)).unwrap_or_default();
                        let mut sides = params.iter().zip(self.signature(*have)).map(|(a, b)| (a.clone(), b)).collect::<Vec<_>>();
                        sides.push((ret.clone(), self.returned(*have)));
                        if let Some(found) = sides.iter().find_map(|(want, have)| pair(want, &self.put(have, &sub))) {
                            return found;
                        }
                    }
                }
            }
        }
        for key in &protocols {
            let Some(inner) = self.w.nested.get(key).and_then(|n| n.get(name)) else { continue };
            if self.form(*inner).alias != Type::No {
                return self.put(&self.instance(*inner, vec![]), &Sub::own(self.body_of(*inner), ty.clone()));
            }
        }
        no()
    }

    /// The type of a property that `ty` declares itself.
    fn declared(&self, ty: &Ty, name: &Name, line: &[(Id, Rc<[Ty]>)]) -> Option<Ty> {
        line.iter().filter(|l| !self.protocol(l.0)).find_map(|(key, seen)| self.property_in(*key, seen, ty, name, None))
    }

    /// A type by its declaration, with the arguments it is given.
    fn instance(&self, id: Id, args: Vec<Ty>) -> Ty {
        let class = self.class(id);
        if self.promised(id) && self.form(id).alias == Type::No {
            return Ty::Of(Rc::new(Ty::Own(self.body_of(id))), class.name.clone());
        }
        if class.op == Op::Alias {
            let Some(depth) = self.enter() else { return no() };
            let ty = self.ty(id.unit, &self.form(id).alias);
            self.depth.set(depth);
            return if args.is_empty() { ty } else { self.put(&ty, &Sub::args(&class.vars, &args)) };
        }
        let key = self.key(id);
        let mut args = args;
        if !self.protocol(key) {
            args.resize(self.class(key).vars.len(), no());
        }
        Ty::Obj(key, args.into())
    }

    /// The type that `name` is at `scope`.
    fn look(&self, u: u32, scope: u32, name: &Name) -> Option<Look> {
        let file = self.file(u);
        let mut at = scope;
        while let Some(s) = file.scopes.get(at as usize) {
            if let Some((_, class)) = s.near.iter().rev().find(|(n, _)| n == name) {
                return Some(Look::Decl(Id { unit: u, item: *class }));
            }
            if let Place::Class(c) = s.place {
                let body = Id { unit: u, item: c };
                let key = self.key(body);
                if &**name == "Self" {
                    return Some(Look::Type(self.inside(body)));
                }
                if *self.class(body).name == **name && self.class(body).op != Op::Impl {
                    return Some(Look::Decl(key));
                }
                if !self.protocol(key) {
                    if let Some(i) = self.class(key).vars.iter().position(|v| *base(v) == **name) {
                        let Ty::Obj(_, args) = self.inside(body) else { return None };
                        return args.get(i).cloned().map(Look::Type);
                    }
                }
                let busy = self.lining.borrow().contains(&key);
                let own = if busy { vec![key] } else { self.line(key).types.iter().map(|t| t.0).collect() };
                for one in &own {
                    if let Some(inner) = self.w.nested.get(one).and_then(|n| n.get(name)) {
                        if !self.protocol(*one) && !self.promised(*inner) {
                            return Some(Look::Decl(*inner));
                        }
                        return Some(Look::Type(self.assoc(&self.inside(body), name)));
                    }
                }
            }
            at = s.up;
        }
        match &**name {
            "Any" => return Some(Look::Type(Ty::Any)),
            "Void" => return Some(Look::Type(Ty::Tuple([].into()))),
            "Never" => return Some(Look::Type(Ty::Never)),
            _ => {}
        }
        if let Some(id) = self.w.top(self.units, u, name) {
            return Some(Look::Decl(id));
        }
        let mut blind = file.imports.iter().filter(|m| !self.w.modules.contains(*m));
        match (blind.next(), blind.next()) {
            (Some(module), None) if name.starts_with(char::is_uppercase) => Some(Look::Type(Ty::LibObj(format!("{module}.{name}").into()))),
            _ => None,
        }
    }

    fn ty(&self, u: u32, ty: &Type) -> Ty {
        match ty {
            Type::No => no(),
            Type::Var(own, path) => {
                let first = match (self.w.held.get(own), self.w.lent.get(own)) {
                    (Some((body, name)), _) => match self.protocol(self.key(*body)) {
                        true if &**name == "Self" => Ty::Own(*body),
                        true => self.assoc(&Ty::Own(*body), name),
                        false if &**name == "Self" => self.inside(*body),
                        false => self.pinned(own, &[]).unwrap_or(Ty::Var(own.clone())),
                    },
                    (_, Some((unit, i))) => self.ty(*unit, &self.file(*unit).held[*i as usize].1),
                    _ => Ty::Var(own.clone()),
                };
                path.iter().fold(first, |ty, name| self.assoc(&ty, name))
            }
            Type::Opt(of) => Ty::opt(self.ty(u, of)),
            Type::Tuple(parts) => Ty::Tuple(parts.iter().map(|(n, t)| (n.clone(), self.ty(u, t))).collect()),
            Type::Fun(params, ret) => Ty::Fun(params.iter().map(|p| self.ty(u, p)).collect(), self.ty(u, ret).into()),
            Type::And(parts) => Ty::And(parts.iter().map(|p| self.ty(u, p)).collect()),
            Type::Meta(of) => Ty::Meta(self.ty(u, of).into()),
            Type::Named(scope, parts) => {
                let args = |list: &[Type]| list.iter().map(|t| self.ty(u, t)).collect::<Vec<_>>();
                let (first, mut rest) = parts.split_first().expect("a name");
                let mut at = match self.look(u, *scope, &first.0) {
                    Some(Look::Type(ty)) => ty,
                    Some(Look::Decl(id)) => self.instance(id, args(&first.1)),
                    None => match rest.split_first() {
                        Some((next, more)) if self.w.modules.contains(&first.0) => {
                            rest = more;
                            match self.w.within(self.units, &first.0, &next.0) {
                                Some(id) => self.instance(id, args(&next.1)),
                                None => return Ty::No(Why::Name),
                            }
                        }
                        Some((next, more)) if self.file(u).imports.contains(&first.0) => {
                            rest = more;
                            Ty::LibObj(format!("{}.{}", first.0, next.0).into())
                        }
                        _ => return Ty::No(Why::Name),
                    },
                };
                for (name, own) in rest {
                    at = match (self.inner(&at, name), &at) {
                        (Some(id), _) if !own.is_empty() => self.instance(id, args(own)),
                        (_, Ty::LibObj(of)) => Ty::LibObj(format!("{of}.{name}").into()),
                        _ => self.assoc(&at, name),
                    };
                }
                at
            }
        }
    }

    /// The type `name` that `ty` declares.
    fn inner(&self, ty: &Ty, name: &Name) -> Option<Id> {
        let line = self.line_of(ty);
        line.iter().find_map(|(key, _)| self.w.nested.get(key)?.get(name)).copied()
    }

    /// What a literal is when nobody asks for something else.
    fn settled(&self, ty: &Ty) -> Ty {
        match ty {
            Ty::Lit(op) => self.known(
                match op {
                    Op::Int => "Int",
                    Op::Float => "Double",
                    Op::Bool => "Bool",
                    Op::Regex => "Regex",
                    _ => "String",
                },
                &[],
            ),
            Ty::List(of) => self.known("Array", &[self.settled(of)]),
            Ty::Dict(key, value) => self.known("Dictionary", &[self.settled(key), self.settled(value)]),
            Ty::Tuple(parts) => Ty::Tuple(parts.iter().map(|(n, t)| (n.clone(), self.settled(t))).collect()),
            Ty::Opt(of) => Ty::opt(self.settled(of)),
            other => other.clone(),
        }
    }

    /// Is `ty` a `promise`? `None` when it is not known.
    fn conforms(&self, ty: &Ty, promise: Id) -> Option<bool> {
        if matches!(&*self.class(promise).name, "Sendable" | "Copyable" | "Escapable" | "BitwiseCopyable" | "SendableMetatype") {
            return Some(true);
        }
        match ty {
            Ty::No(_) | Ty::Lib(_) | Ty::LibObj(_) | Ty::Never | Ty::Dot(_) => None,
            Ty::Any | Ty::Fun(..) | Ty::Lambda(_) | Ty::Meta(_) => Some(false),
            Ty::Tuple(_) | Ty::Nil => Some(false),
            Ty::Opt(of) => match &*self.class(promise).name {
                "Equatable" | "Hashable" | "Encodable" | "Decodable" => self.conforms(of, promise),
                _ => self.conforms(&self.known("Optional", &[(**of).clone()]), promise),
            },
            Ty::Lit(_) | Ty::List(_) | Ty::Dict(..) => self.conforms(&self.settled(ty), promise),
            _ => {
                if self.line_of(ty).iter().any(|(k, _)| *k == promise) {
                    return Some(true);
                }
                let own = |t: &Ty| matches!(t, Ty::Obj(id, _) if { let l = self.line(*id); l.unknown || !l.outside.is_empty() });
                let class = |t: &Ty| matches!(t, Ty::Obj(id, _) if self.class(*id).op == Op::Struct && !self.class(*id).value);
                if &*self.class(promise).name == "AnyObject" {
                    return if class(ty) { Some(true) } else { Some(false) };
                }
                let open = own(ty) || self.bounds(ty).iter().any(|b| own(b) || vague(b));
                if open { None } else { Some(false) }
            }
        }
    }

    // ----------------------------------------------------------- conversions

    /// Can a `from` be given where a `to` is asked for? `free` are the type
    /// parameters that this very call decides.
    fn converts(&self, from: &Ty, to: &Ty, free: &[Name]) -> Fits {
        let Some(depth) = self.enter() else { return Fits::Maybe };
        let out = self.converted(from, to, free);
        self.depth.set(depth);
        out
    }

    fn converted(&self, from: &Ty, to: &Ty, free: &[Name]) -> Fits {
        let all = |pairs: &mut dyn Iterator<Item = (Ty, Ty)>| pairs.map(|(a, b)| self.converts(&a, &b, free)).min().unwrap_or(Fits::Yes);
        match (from, to) {
            (_, Ty::Var(name)) if free.contains(name) => {
                if let (Ty::Nil, _) = (from, to) {
                    return Fits::No;
                }
                let said = self.bounds(to).iter().map(|b| self.meets(from, b, free)).min();
                if vague(from) { Fits::Maybe } else { said.unwrap_or(Fits::Yes) }
            }
            // It follows from the parameters: known later.
            (_, Ty::Of(of, _)) if of.rooted(free) => Fits::Maybe,
            (Ty::No(_) | Ty::Never, _) | (_, Ty::No(_)) => Fits::Maybe,
            (_, Ty::Any) => Fits::Loose,
            (_, Ty::Opt(of)) => match from {
                Ty::Nil => Fits::Yes,
                Ty::Opt(have) => self.converts(have, of, free),
                _ => self.converts(from, of, free).min(Fits::Loose),
            },
            (Ty::Nil, Ty::Obj(id, _)) => match self.promise("ExpressibleByNilLiteral").and_then(|p| self.conforms(to, p)) {
                Some(true) => Fits::Yes,
                _ if self.class(*id).op == Op::Impl => Fits::Maybe,
                _ => Fits::No,
            },
            (Ty::Nil, Ty::LibObj(_) | Ty::Lib(_)) => Fits::Maybe,
            (Ty::Nil, _) => Fits::No,
            (Ty::Dot(name), _) => match self.shortcut(to, name) {
                true => Fits::Yes,
                false if vague(to) || matches!(to, Ty::Lib(_) | Ty::LibObj(_)) || self.open(to) => Fits::Maybe,
                false => Fits::No,
            },
            (Ty::Lit(op), _) => self.literal_fits(*op, to),
            (Ty::List(of), Ty::Obj(..)) => {
                if self.is(to, "Array") || self.is(to, "Set") || self.is(to, "ArraySlice") {
                    return self.converts(of, &self.assoc(to, &"Element".into()), free);
                }
                let fits = self.promise("ExpressibleByArrayLiteral").and_then(|p| self.conforms(to, p));
                match fits {
                    Some(true) => Fits::Loose,
                    Some(false) if self.concrete(to) => Fits::No,
                    _ => self.converts(&self.settled(from), to, free).min(Fits::Loose),
                }
            }
            (Ty::Dict(k, v), Ty::Obj(_, args)) => {
                if self.is(to, "Dictionary") {
                    let [key, value] = &args[..] else { return Fits::Maybe };
                    let parts = [((**k).clone(), key.clone()), ((**v).clone(), value.clone())];
                    return all(&mut parts.into_iter());
                }
                match self.promise("ExpressibleByDictionaryLiteral").and_then(|p| self.conforms(to, p)) {
                    Some(true) => Fits::Loose,
                    _ => self.converts(&self.settled(from), to, free).min(Fits::Loose),
                }
            }
            (Ty::List(_) | Ty::Dict(..), _) => self.converts(&self.settled(from), to, free),
            (Ty::Lib(_) | Ty::LibObj(_), _) | (_, Ty::Lib(_) | Ty::LibObj(_)) => if from == to { Fits::Yes } else { Fits::Maybe },
            (_, Ty::And(parts)) => parts.iter().map(|p| self.converts(from, p, free)).min().unwrap_or(Fits::Maybe),
            (Ty::And(parts), _) => parts.iter().map(|p| self.converts(p, to, free)).max().unwrap_or(Fits::Maybe),
            (Ty::Opt(_), Ty::Obj(id, _)) => {
                if self.is(to, "Optional") || self.protocol(*id) && self.conforms(from, *id) == Some(true) { Fits::Loose } else { Fits::No }
            }
            (Ty::Opt(_), _) => Fits::No,
            (Ty::Lambda(f), Ty::Fun(params, ret)) => self.lambda_fits(*f, params, ret),
            (Ty::Lambda(_), Ty::Obj(id, _)) => if self.class(*id).op == Op::Impl { Fits::Maybe } else { Fits::No },
            (Ty::Lambda(_), _) => Fits::No,
            (Ty::Fun(a, x), Ty::Fun(b, y)) => {
                if a.len() != b.len() {
                    return Fits::No;
                }
                let sides = all(&mut b.iter().cloned().zip(a.iter().cloned()));
                if y.is_void() || **x == **y { sides } else { sides.min(self.converts(x, y, free)) }
            }
            (Ty::Fun(..), _) | (_, Ty::Fun(..)) => Fits::No,
            (Ty::Tuple(a), Ty::Tuple(b)) => {
                if a.len() != b.len() {
                    return Fits::No;
                }
                all(&mut a.iter().zip(b.iter()).map(|(a, b)| (a.1.clone(), b.1.clone())))
            }
            (Ty::Tuple(_), _) | (_, Ty::Tuple(_)) => Fits::No,
            (Ty::Meta(a), Ty::Meta(b)) => self.converts(a, b, free),
            (Ty::Meta(_), Ty::Obj(id, _)) => if &*self.class(*id).name == "AnyObject" { Fits::Loose } else { Fits::No },
            (Ty::Meta(_), _) | (_, Ty::Meta(_)) => Fits::No,
            (Ty::Any, _) => Fits::No,
            (Ty::Obj(a, have), Ty::Obj(b, want)) if a == b => {
                // `[A]` is a `[P]` when `A` is a `P`.
                let deep = have.iter().zip(want.iter()).map(|(h, w)| self.converts(h, w, free)).min();
                deep.unwrap_or(Fits::Yes)
            }
            (_, Ty::Obj(id, want)) => {
                if self.protocol(*id) {
                    return self.meets(from, to, free).min(Fits::Loose);
                }
                if let Some((_, have)) = self.line_of(from).iter().find(|(k, _)| k == id) {
                    let deep = have.iter().zip(want.iter()).map(|(h, w)| self.converts(h, w, free)).min();
                    return deep.unwrap_or(Fits::Loose).min(Fits::Loose);
                }
                // `CGFloat` and `Double` are given for each other.
                let number = |t: &Ty| self.is(t, "CGFloat") || self.is(t, "Double");
                if number(from) && number(to) {
                    return Fits::Loose;
                }
                if self.open(from) || self.open(to) { Fits::Maybe } else { Fits::No }
            }
            (Ty::Var(_) | Ty::Of(..) | Ty::Own(_), _) if from == to => Fits::Yes,
            (_, Ty::Own(_)) => Fits::Maybe,
            (Ty::Var(a), Ty::Var(b)) if base(a) == base(b) => Fits::Maybe,
            (_, Ty::Var(_) | Ty::Of(..)) => if self.open(from) { Fits::Maybe } else { Fits::No },
            _ => Fits::No,
        }
    }

    /// Does a type follow what `where` asks of a parameter?
    fn meets(&self, from: &Ty, bound: &Ty, free: &[Name]) -> Fits {
        match bound {
            Ty::Obj(id, args) if self.protocol(*id) => match self.conforms(from, *id) {
                Some(true) => {
                    // `some Sequence<Int>`
                    let vars = &self.class(*id).vars;
                    let parts = vars.iter().zip(args.iter()).map(|(v, a)| self.converts(&self.assoc(from, &base(v).into()), a, free));
                    parts.min().unwrap_or(Fits::Yes)
                }
                Some(false) => Fits::No,
                None => Fits::Maybe,
            },
            Ty::Any => Fits::Yes,
            _ => self.converts(from, bound, free),
        }
    }

    /// Is part of what it conforms to out of sight?
    fn open(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Obj(id, _) => {
                let line = self.line(*id);
                line.unknown || !line.outside.is_empty()
            }
            Ty::Var(_) | Ty::Of(..) | Ty::Own(_) => self.bounds(ty).iter().any(|b| self.open(b)),
            Ty::No(_) | Ty::Lib(_) | Ty::LibObj(_) => true,
            _ => false,
        }
    }

    fn concrete(&self, ty: &Ty) -> bool {
        matches!(ty, Ty::Obj(id, _) if !self.protocol(*id)) && !self.open(ty)
    }

    fn literal_fits(&self, op: Op, to: &Ty) -> Fits {
        let own = match op {
            Op::Int => "Int",
            Op::Float => "Double",
            Op::Bool => "Bool",
            Op::Regex => "Regex",
            _ => "String",
        };
        if self.is(to, own) {
            return Fits::Yes;
        }
        let promises: &[&str] = match op {
            Op::Int => &["ExpressibleByIntegerLiteral"],
            Op::Float => &["ExpressibleByFloatLiteral"],
            Op::Bool => &["ExpressibleByBooleanLiteral"],
            Op::Regex => &[],
            _ => &["ExpressibleByStringLiteral", "ExpressibleByUnicodeScalarLiteral", "ExpressibleByExtendedGraphemeClusterLiteral"],
        };
        let mut said = Fits::No;
        for promise in promises.iter().filter_map(|p| self.promise(p)) {
            match self.conforms(to, promise) {
                Some(true) => return Fits::Loose,
                None => said = Fits::Maybe,
                _ => {}
            }
        }
        // `f(_: some Numeric)`
        match to {
            Ty::Obj(id, _) if self.protocol(*id) => said.max(self.meets(&self.settled(&Ty::Lit(op)), to, &[]).min(Fits::Loose)),
            _ => said,
        }
    }

    fn lambda_fits(&self, f: Id, params: &[Ty], ret: &Ty) -> Fits {
        let own = self.decl(f).params.len();
        let apart = matches!(params, [Ty::Tuple(parts)] if parts.len() == own);
        // `{ $0 }` with two values takes both.
        let numbered = self.decl(f).params.first().is_some_and(|p| p.name.starts_with('$'));
        if own != params.len() && !apart && !(params.len() == 1 && matches!(params[0], Ty::No(_)) && own > 0) {
            return if numbered && own < params.len() || own == 0 && self.unit(f.unit).functions[f.item as usize].params.is_empty() && params.is_empty() {
                Fits::Maybe
            } else {
                Fits::No
            };
        }
        let gives = &self.func(f).gives;
        if ret.is_void() || gives.is_empty() {
            return if ret.is_void() || vague(ret) { Fits::Yes } else { Fits::Maybe };
        }
        Fits::Yes
    }

    /// Does `ty` have a `.name` of its own type?
    fn shortcut(&self, ty: &Ty, name: &Name) -> bool {
        let line = self.line_of(ty);
        &**name == "init" && !line.is_empty()
            || line.iter().any(|(key, _)| {
                let field = self.w.fields.get(key).and_then(|f| f.get(name)).is_some_and(|f| f.iter().any(|f| f.fixed));
                field || self.w.methods.get(key).and_then(|m| m.get(name)).is_some_and(|m| m.iter().any(|i| self.decl(*i).flags & flag::STATIC != 0))
            })
    }

    // ------------------------------------------------------------- functions

    fn signature(&self, id: Id) -> Vec<Ty> {
        self.func(id).params.iter().map(|p| self.var(id.unit, *p)).collect()
    }

    fn returned(&self, id: Id) -> Ty {
        let (func, decl) = (self.func(id), self.decl(id));
        if func.ret != Type::No {
            return self.ty(id.unit, &func.ret);
        }
        if decl.flags & flag::CONSTRUCTOR != 0 {
            let of = self.body(id).map_or_else(no, |b| self.inside(b));
            return if func.fails { Ty::opt(of) } else { of };
        }
        if decl.flags & flag::LAMBDA == 0 {
            return if decl.flags & (flag::ACCESSOR | flag::MACRO) != 0 { no() } else { Ty::Tuple([].into()) };
        }
        self.once(&self.returns, id, no(), || {
            if func.gives.is_empty() {
                return Ty::Tuple([].into());
            }
            self.common(func.gives.iter().map(|g| self.value(id.unit, g)).collect())
        })
    }

    /// One type for several values.
    fn common(&self, parts: Vec<Ty>) -> Ty {
        let mut out: Option<Ty> = None;
        let mut missing = false;
        for part in parts {
            let part = match part {
                Ty::Nil => {
                    missing = true;
                    continue;
                }
                Ty::Never => continue,
                part => part,
            };
            out = Some(match (out, part) {
                (None, part) => part,
                (Some(have), part) if have == part || vague(&part) || matches!(part, Ty::Dot(_)) => have,
                (Some(have), part) if vague(&have) || matches!(have, Ty::Dot(_)) => part,
                (Some(Ty::Lit(Op::Int)), part) => part,
                (Some(have), Ty::Lit(Op::Int)) => have,
                (Some(have), Ty::Opt(part)) if have == *part => Ty::Opt(part),
                (Some(have), part) => if self.converts(&have, &part, &[]) > self.converts(&part, &have, &[]) { part } else { have },
            });
        }
        match out {
            Some(ty) if missing => Ty::opt(ty),
            Some(ty) => ty,
            None if missing => Ty::Nil,
            None => no(),
        }
    }

    // ---------------------------------------------------------------- values

    fn var(&self, u: u32, v: u32) -> Ty {
        self.once(&self.vars, (u, v), Ty::No(Why::Deep), || {
            let var = &self.file(u).vars[v as usize];
            if var.ty != Type::No {
                return self.ty(u, &var.ty);
            }
            match var.param {
                Some((f, i)) => self.taken(u, f, i),
                None if var.value == Ex::No => Ty::No(Why::Parameter),
                None => self.settled(&self.value(u, &var.value)),
            }
        })
    }

    /// Parameter `i` of closure `f`: what its place says.
    fn taken(&self, u: u32, f: u32, i: u16) -> Ty {
        let func = &self.file(u).functions[f as usize];
        let want = self.place(u, &func.want).without();
        let Ty::Fun(params, _) = want else {
            return Ty::No(match want {
                Ty::No(why) => why,
                Ty::LibObj(_) | Ty::Lib(_) => Why::LibraryResult,
                _ => Why::Parameter,
            });
        };
        match (&*params, func.params.len()) {
            ([Ty::Tuple(parts)], n) if n > 1 => parts.get(i as usize).map(|p| p.1.clone()),
            // `{ $0 }` takes all there is.
            (many, 1) if many.len() > 1 => Some(Ty::Tuple(many.iter().map(|t| ("".into(), t.clone())).collect())),
            _ => params.get(i as usize).cloned(),
        }
        .unwrap_or(Ty::No(Why::Parameter))
    }

    /// The type that a place asks for.
    fn place(&self, u: u32, want: &Want) -> Ty {
        let Some(depth) = self.enter() else { return no() };
        let out = match want {
            Want::No => no(),
            Want::Ty(ty) => self.ty(u, ty),
            Want::Arg(site, at) => self.asks(u, *site, *at),
            Want::Like(ex) => self.value(u, ex),
            Want::Ret(f) => {
                let func = &self.file(u).functions[*f as usize];
                let lambda = self.unit(u).functions[*f as usize].flags & flag::LAMBDA != 0;
                match (&func.ret, lambda) {
                    (Type::No, true) => match self.place(u, &func.want).without() {
                        Ty::Fun(_, ret) => (*ret).clone(),
                        _ => no(),
                    },
                    (ty, _) => self.ty(u, ty),
                }
            }
            Want::Elem(of) => match self.place(u, of).without() {
                Ty::Obj(id, args) if self.protocol(id) => args.first().cloned().unwrap_or_else(no),
                of @ Ty::Obj(..) => match self.assoc(&of, &"ArrayLiteralElement".into()) {
                    Ty::No(_) => self.assoc(&of, &"Element".into()),
                    ty => ty,
                },
                _ => no(),
            },
            Want::Key(of) | Want::Value(of) => match self.place(u, of).without() {
                ref of @ Ty::Obj(_, ref args) if self.is(of, "Dictionary") => args.get(usize::from(matches!(want, Want::Value(_)))).cloned().unwrap_or_else(no),
                of @ Ty::Obj(..) => self.assoc(&of, &if matches!(want, Want::Value(_)) { "Value" } else { "Key" }.into()),
                _ => no(),
            },
            Want::Part(of, i) => match self.place(u, of).without() {
                Ty::Tuple(parts) => parts.get(*i as usize).map_or_else(no, |p| p.1.clone()),
                _ => no(),
            },
        };
        self.depth.set(depth);
        out
    }

    fn value(&self, u: u32, ex: &Ex) -> Ty {
        let Some(depth) = self.enter() else { return Ty::No(Why::Deep) };
        let out = self.evaluate(u, ex);
        self.depth.set(depth);
        out
    }

    fn evaluate(&self, u: u32, ex: &Ex) -> Ty {
        match ex {
            Ex::No => Ty::No(Why::Expression),
            Ex::Never => Ty::Never,
            Ex::Lit(Op::Null) => Ty::Nil,
            Ex::Lit(op) => Ty::Lit(*op),
            Ex::Name(scope, name) => self.name(u, *scope, name),
            Ex::This(scope) => self.this(u, *scope),
            Ex::Super(scope) => self.super_of(u, *scope),
            Ex::Var(v) => self.var(u, *v),
            Ex::Member(of, name) => self.member(u, &self.value(u, of), name),
            Ex::Dot(name, want) => match self.place(u, want).without() {
                Ty::No(_) => Ty::Dot(name.clone()),
                of => match self.member(u, &Ty::Meta(of.clone().into()), name) {
                    // What it gives is what its place asks for, whatever it is.
                    Ty::No(_) if self.open(&of) => of,
                    ty => ty,
                },
            },
            Ex::Site(site) => self.site(u, *site),
            Ex::Made(ty) => self.ty(u, ty),
            Ex::Static(ty) => Ty::Meta(self.ty(u, ty).into()),
            Ex::Meta(of) => match self.value(u, of) {
                of @ Ty::Meta(_) => of,
                of => Ty::Meta(of.into()),
            },
            Ex::Index(of, args) => {
                let of = self.value(u, of).without();
                if let Ty::LibObj(_) | Ty::Lib(_) = of {
                    return Ty::No(Why::LibraryResult);
                }
                let given: Vec<Given> = args.iter().map(|a| Given { name: a.name.clone(), ty: self.value(u, &a.value), trailing: false }).collect();
                self.called(&of, &"subscript".into(), &given)
            }
            Ex::Elem(of) => {
                let of = self.settled(&self.value(u, of)).without();
                self.assoc(&of, &"Element".into())
            }
            Ex::Part(of, i) => match self.value(u, of) {
                Ty::Tuple(parts) => parts.get(*i as usize).map_or_else(no, |p| p.1.clone()),
                Ty::Opt(of) => match &*of {
                    Ty::Tuple(parts) => parts.get(*i as usize).map_or_else(no, |p| p.1.clone()),
                    _ => no(),
                },
                Ty::No(why) => Ty::No(why),
                _ => no(),
            },
            Ex::Case(of, name, i) => {
                let of = self.value(u, of).without();
                let found = self.found(&of, name, true);
                let one = found.iter().find(|f| self.decl(f.id).flags & flag::STATIC != 0);
                one.and_then(|f| Some(self.put(self.signature(f.id).get(*i as usize)?, &f.sub))).unwrap_or_else(no)
            }
            Ex::Either(parts) => self.common(parts.iter().map(|p| self.value(u, p)).collect()),
            Ex::Binary(op, a, b) => self.operation(*op, self.value(u, a), self.value(u, b)),
            Ex::Range(lo, hi, whole) => {
                let ends = [lo, hi].map(|e| if **e == Ex::No { Ty::Never } else { self.value(u, e) });
                let name = match (&**lo, &**hi, whole) {
                    (Ex::No, _, true) => "PartialRangeThrough",
                    (Ex::No, _, false) => "PartialRangeUpTo",
                    (_, Ex::No, _) => "PartialRangeFrom",
                    (_, _, true) => "ClosedRange",
                    _ => "Range",
                };
                self.known(name, &[self.settled(&self.common(ends.into()))])
            }
            Ex::Lambda(f) => {
                let id = Id { unit: u, item: *f };
                match self.decl(id).flags & flag::LAMBDA != 0 {
                    true => Ty::Lambda(id),
                    false => Ty::Fun(self.signature(id).into(), self.returned(id).into()),
                }
            }
            Ex::List(parts) => Ty::List(self.common(parts.iter().map(|p| self.value(u, p)).collect()).into()),
            Ex::Map(parts) => {
                let keys = self.common(parts.iter().map(|p| self.value(u, &p.0)).collect());
                Ty::Dict(keys.into(), self.common(parts.iter().map(|p| self.value(u, &p.1)).collect()).into())
            }
            Ex::Tuple(parts) => Ty::Tuple(parts.iter().map(|(n, p)| (n.clone(), self.value(u, p))).collect()),
            Ex::Maybe(of) => match self.value(u, of) {
                Ty::Tuple(parts) if parts.is_empty() => Ty::Tuple(parts),
                of => Ty::opt(of),
            },
            Ex::Some(of) => self.value(u, of).without(),
        }
    }

    fn operation(&self, op: Op, a: Ty, b: Ty) -> Ty {
        match (&a, &b) {
            (Ty::Lit(Op::Int), _) if !vague(&b) => return b,
            (Ty::Lit(Op::Float), Ty::Lit(_)) => return a,
            (Ty::Lit(_), Ty::Lit(_)) => return a,
            _ if a == b && !self.is(&a, "Date") => return a,
            _ => {}
        }
        let given = [a.clone(), b.clone()].map(|ty| Given { name: None, ty, trailing: false });
        let ids = self.w.tops.get(sign(op)).map_or(&[][..], |v| v);
        let near = |ty: &Ty| self.line_of(&self.settled(ty)).into_iter().map(|l| l.0).collect::<Vec<_>>();
        let (left, right) = (near(&a), near(&b));
        let own = ids.iter().filter(|i| self.body(**i).is_none_or(|b| left.contains(&self.key(b)) || right.contains(&self.key(b))));
        let found: Vec<Found> = own.take(60).map(|i| Found { id: *i, sub: self.sub_for(*i, &a, &left, &b), rank: 0 }).collect();
        let fits = self.fitting(&found, &given, false);
        match fits.as_slice() {
            [] => if vague(&a) || matches!(a, Ty::Lit(_)) { b } else { a },
            [fit, ..] => match self.put(&fit.ret, &self.inferred(fit, &given, None)) {
                ty if vague(&ty) => a,
                ty => ty,
            },
        }
    }

    /// The names of the type that declares operator `id`, one side of which is it.
    fn sub_for(&self, id: Id, a: &Ty, left: &[Id], b: &Ty) -> Rc<Sub> {
        let Some(body) = self.body(id) else { return Rc::default() };
        let of = self.settled(if left.contains(&self.key(body)) { a } else { b });
        let seen = self.line_of(&of).into_iter().find(|l| l.0 == self.key(body)).map_or_else(|| [].into(), |l| l.1);
        Rc::new(self.unheld(body, &of, &seen))
    }

    /// The object at `scope`.
    fn this(&self, u: u32, scope: u32) -> Ty {
        self.around(u, scope).into_iter().next().map_or_else(no, |b| self.inside(b))
    }

    /// The types around `scope`, the nearest first.
    fn around(&self, u: u32, scope: u32) -> Vec<Id> {
        let (file, mut out, mut at) = (self.file(u), Vec::new(), scope);
        while let Some(s) = file.scopes.get(at as usize) {
            if let Place::Class(c) = s.place {
                out.push(Id { unit: u, item: c });
            }
            at = s.up;
        }
        out
    }

    fn super_of(&self, u: u32, scope: u32) -> Ty {
        let Some(body) = self.around(u, scope).into_iter().next() else { return no() };
        let key = self.key(body);
        let class = |id: &Id| !self.protocol(*id);
        let line = self.line(key);
        match line.types.iter().skip(1).find(|t| class(&t.0)) {
            Some((id, seen)) => Ty::Obj(*id, seen.clone()),
            None => line.outside.first().map_or(Ty::No(Why::Member), |n| Ty::LibObj(n.clone())),
        }
    }

    /// A name that no function around declares.
    fn name(&self, u: u32, scope: u32, name: &Name) -> Ty {
        // `$a`, `_a`: what keeps the property `a`.
        for body in self.around(u, scope) {
            let of = self.inside(body);
            if let Some(ty) = self.held(&of, name).or_else(|| self.keeper(&of, name)) {
                return ty;
            }
            if let Some(ty) = self.referred(&self.found(&of, name, false)) {
                return ty;
            }
        }
        if let Some(all) = self.w.values.get(name) {
            let best = all.iter().min_by_key(|(v, i)| (World::distance(self.units, u, *v), *v, *i));
            if let Some((v, i)) = best {
                return self.var(*v, *i);
            }
        }
        if let Some(found) = self.look(u, scope, name) {
            return Ty::Meta(Rc::new(match found {
                Look::Type(ty) => ty,
                Look::Decl(id) => self.instance(id, vec![]),
            }));
        }
        let tops = self.tops(u, name);
        if let Some(getter) = tops.iter().find(|f| self.getter(f.id)) {
            return self.returned(getter.id);
        }
        if let Some(ty) = self.referred(&tops) {
            return ty;
        }
        if self.w.modules.contains(name) || self.file(u).imports.contains(name) {
            return Ty::Module(name.clone());
        }
        Ty::No(Why::Name)
    }

    /// `$a`, `_a`
    fn keeper(&self, of: &Ty, name: &Name) -> Option<Ty> {
        let (own, value) = match (name.strip_prefix('$'), name.strip_prefix('_')) {
            (Some(own), _) => (own, true),
            (_, Some(own)) => (own, false),
            _ => return None,
        };
        for (key, seen) in self.line_of(of) {
            for field in self.w.fields.get(&key).and_then(|f| f.get(own)).into_iter().flatten() {
                let var = &self.file(field.unit).vars[field.var as usize];
                if var.kept == Type::No {
                    continue;
                }
                let kept = match self.ty(field.unit, &var.kept) {
                    Ty::Obj(id, args) if args.len() == 1 && vague(&args[0]) => Ty::Obj(id, [self.var(field.unit, field.var)].into()),
                    kept => kept,
                };
                let kept = self.put(&kept, &self.unheld(field.body, of, &seen));
                return if value { Some(self.held(&kept, &"projectedValue".into()).unwrap_or_else(no)) } else { Some(kept) };
            }
        }
        None
    }

    /// A function as a value.
    fn referred(&self, found: &[Found]) -> Option<Ty> {
        let mut found = found.iter().filter(|f| self.decl(f.id).flags & flag::ACCESSOR == 0);
        let first = found.next()?;
        if found.next().is_some() {
            return Some(Ty::No(Why::Mixed));
        }
        let params = self.signature(first.id).iter().map(|t| self.put(t, &first.sub)).collect();
        Some(Ty::Fun(params, self.put(&self.returned(first.id), &first.sub).into()))
    }

    fn getter(&self, id: Id) -> bool {
        let decl = self.decl(id);
        decl.flags & flag::ACCESSOR != 0 && decl.params.is_empty()
    }

    /// The property `name` of an object, or of a type.
    fn held(&self, of: &Ty, name: &Name) -> Option<Ty> {
        self.once(&self.held, (of.clone(), name.clone()), None, || {
            let (of, fixed) = match of {
                Ty::Meta(of) => (&**of, Some(true)),
                _ => (of, None),
            };
            let of = &self.settled(of);
            if let Ty::Tuple(parts) = of {
                let at = name.parse::<usize>().ok().or_else(|| parts.iter().position(|p| p.0 == *name));
                return at.and_then(|i| parts.get(i)).map(|p| p.1.clone());
            }
            let line = self.line_of(of);
            // What a type declares itself says more than what a protocol asks for.
            line.iter().find_map(|(key, seen)| self.property_in(*key, seen, of, name, fixed))
        })
    }

    fn property_in(&self, key: Id, seen: &Rc<[Ty]>, of: &Ty, name: &Name, fixed: Option<bool>) -> Option<Ty> {
        let right = |own: bool| fixed.is_none_or(|f| f == own);
        let fields = self.w.fields.get(&key).and_then(|f| f.get(name)).into_iter().flatten();
        // Of several extensions, the one that is about this type.
        let mut kept: Option<Ty> = None;
        for field in fields.filter(|f| right(f.fixed)) {
            if !self.about(field.body, of, seen) {
                continue;
            }
            kept = kept.or_else(|| Some(self.put(&self.var(field.unit, field.var), &self.unheld(field.body, of, seen))));
        }
        let getters = self.w.methods.get(&key).and_then(|m| m.get(name)).into_iter().flatten().filter(|i| self.getter(**i));
        for id in getters.filter(|i| right(self.decl(**i).flags & flag::STATIC != 0)) {
            let body = self.body(*id)?;
            if kept.is_none() && self.about(body, of, seen) {
                kept = Some(self.put(&self.returned(*id), &self.unheld(body, of, seen)));
            }
        }
        kept
    }

    /// Does the `where` of an extension let it add to this very type?
    fn about(&self, body: Id, of: &Ty, seen: &Rc<[Ty]>) -> bool {
        let held = &self.form(body).held;
        if held.is_empty() {
            return true;
        }
        let key = self.key(body);
        for (own, name) in held {
            let at = self.class(key).vars.iter().position(|v| *base(v) == **name);
            let have = match at.filter(|_| !self.protocol(key)) {
                Some(i) => seen.get(i).cloned().unwrap_or_else(no),
                None if &**name == "Self" => of.clone(),
                None => self.assoc(of, name),
            };
            for (u, i) in self.w.bounds.get(own).into_iter().flatten() {
                let bound = &self.file(*u).bounds[*i as usize];
                let have = bound.path.iter().fold(have.clone(), |t, n| self.assoc(&t, n));
                let want = self.put(&self.ty(*u, &bound.ty), &self.unheld(body, of, seen));
                if vague(&have) || vague(&want) {
                    continue;
                }
                let off = match bound.same {
                    true => self.converts(&have, &want, &[]) == Fits::No || self.converts(&want, &have, &[]) == Fits::No,
                    false => self.meets(&have, &want, &[]) == Fits::No,
                };
                if off {
                    return false;
                }
            }
        }
        true
    }

    /// `a.b`
    fn member(&self, u: u32, of: &Ty, name: &Name) -> Ty {
        match of {
            Ty::Module(module) => {
                if let Some(id) = self.w.within(self.units, module, name) {
                    return Ty::Meta(self.instance(id, vec![]).into());
                }
                let own = |v: u32| self.file(v).module == *module;
                if let Some((v, i)) = self.w.values.get(name).and_then(|all| all.iter().find(|(v, _)| own(*v))) {
                    return self.var(*v, *i);
                }
                return if self.w.modules.contains(module) { self.name(u, 0, name) } else { Ty::Lib(format!("{module}.{name}").into()) };
            }
            Ty::Lib(path) | Ty::LibObj(path) => return Ty::Lib(format!("{path}.{name}").into()),
            Ty::No(why) => return Ty::No(*why),
            Ty::Opt(of) => {
                let whole = self.known("Optional", &[(**of).clone()]);
                return match self.held(&whole, name).filter(|_| !matches!(&**of, Ty::Tuple(_))) {
                    Some(ty) if self.held(of, name).is_none() => ty,
                    _ => self.member(u, of, name),
                };
            }
            _ => {}
        }
        if &**name == "self" {
            return of.clone();
        }
        if let Some(ty) = self.held(of, name) {
            return ty;
        }
        if let Ty::Meta(of) = of {
            if self.inner(of, name).is_some() {
                return Ty::Meta(self.assoc(of, name).into());
            }
        }
        let settled = self.settled(of);
        let found = match &settled {
            Ty::Meta(of) => self.found(of, name, true).into_iter().filter(|f| self.decl(f.id).flags & (flag::STATIC | flag::CONSTRUCTOR) != 0).collect(),
            of => self.found(of, name, false),
        };
        if let Some(ty) = self.referred(&found) {
            return ty;
        }
        if let Some(ty) = self.keeper(&settled, name) {
            return ty;
        }
        // `@dynamicMemberLookup`
        match self.beyond(&settled, name) {
            Some(full) => Ty::Lib(full),
            None => Ty::No(Why::Member),
        }
    }

    /// A member that a type does not show: that of a base nobody describes.
    fn beyond(&self, of: &Ty, name: &str) -> Option<Name> {
        let of = if let Ty::Meta(of) = of { of } else { of };
        let bounds = match of {
            Ty::Obj(..) => vec![of.clone()],
            _ => self.bounds(of),
        };
        let mut lines = bounds.iter().filter_map(|b| if let Ty::Obj(id, _) = b { Some(self.line(*id)) } else { None });
        lines.find_map(|l| Some(format!("{}.{name}", l.outside.first().filter(|_| !l.unknown)?).into()))
    }

    // ----------------------------------------------------------------- calls

    /// Functions outside any type.
    fn tops(&self, u: u32, name: &Name) -> Vec<Found> {
        let all = self.w.tops.get(name).into_iter().flatten().filter(|i| self.body(**i).is_none());
        let mut out: Vec<(u32, Id)> = all.map(|i| (World::distance(self.units, u, i.unit), *i)).collect();
        // Those of a module that nobody imports, when there is nothing else.
        if out.iter().any(|o| o.0 < 4) {
            out.retain(|o| o.0 < 4);
        }
        out.into_iter().map(|(rank, id)| Found { id, sub: Rc::default(), rank }).collect()
    }

    /// The methods `name` of an object or, with `fixed`, of its type: nearest
    /// first, without those that another one replaces.
    fn found(&self, of: &Ty, name: &Name, fixed: bool) -> Vec<Found> {
        let of = &self.settled(of);
        let mut out: Vec<(Found, Id, Vec<Ty>)> = Vec::new();
        let concrete = matches!(of, Ty::Obj(id, _) if !self.protocol(*id));
        for (rank, (key, seen)) in self.line_of(of).iter().enumerate() {
            let Some(ids) = self.w.methods.get(key).and_then(|m| m.get(name)) else { continue };
            for id in ids {
                let (Some(body), decl) = (self.body(*id), self.decl(*id)) else { continue };
                if !self.about(body, of, seen) {
                    continue;
                }
                let sub = self.unheld(body, of, seen);
                let sign: Vec<Ty> = self.signature(*id).iter().map(|t| self.put(t, &sub)).collect();
                let promise = decl.flags & flag::DECLARATION != 0 && self.protocol(*key);
                let same = |(other, at, own): &(Found, Id, Vec<Ty>)| {
                    // Two of the same declaration never replace each other.
                    let (a, b) = (self.func(other.id), self.func(*id));
                    let way = self.decl(other.id).flags & flag::STATIC == decl.flags & flag::STATIC;
                    (at != key || promise != self.asked_for(other.id)) && way && a.keys == b.keys && own.iter().zip(&sign).all(|(a, b)| self.alike(a, b))
                };
                let twin = out.iter().position(same);
                let made = (Found { id: *id, sub: sub.into(), rank: rank as u32 }, *key, sign);
                match twin {
                    None => out.push(made),
                    // The body that a protocol gives, or its promise when anything may replace it.
                    Some(i) if self.asked_for(out[i].0.id) && !promise && concrete => out[i] = made,
                    Some(i) if !self.asked_for(out[i].0.id) && promise && !concrete && out[i].1 == *key => out[i] = made,
                    Some(_) => {}
                }
            }
        }
        // Of the type or of its objects; what does not fit is still better than nothing.
        let right = |f: &Found| (self.decl(f.id).flags & (flag::STATIC | flag::CONSTRUCTOR) != 0) == fixed;
        let found: Vec<Found> = out.into_iter().map(|o| o.0).collect();
        if found.iter().any(right) { found.into_iter().filter(right).collect() } else { found }
    }

    fn asked_for(&self, id: Id) -> bool {
        self.decl(id).flags & flag::DECLARATION != 0 && self.body(id).is_some_and(|b| self.protocol(self.key(b)))
    }

    /// The same for whoever only sees the outside: one method replaces the other.
    fn alike(&self, a: &Ty, b: &Ty) -> bool {
        match (a, b) {
            (Ty::Obj(a, x), Ty::Obj(b, y)) => a == b && x.iter().zip(y.iter()).all(|(x, y)| self.alike(x, y)),
            (Ty::Opt(a), Ty::Opt(b)) => self.alike(a, b),
            (Ty::Fun(a, x), Ty::Fun(b, y)) => a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| self.alike(a, b)) && self.alike(x, y),
            (Ty::Tuple(a), Ty::Tuple(b)) => a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| self.alike(&a.1, &b.1)),
            (Ty::Var(_) | Ty::Of(..) | Ty::Own(_) | Ty::No(_), _) | (_, Ty::Var(_) | Ty::Of(..) | Ty::Own(_) | Ty::No(_)) => true,
            _ => a == b,
        }
    }

    /// What a method gives, asked for by its name: `x[i]`.
    fn called(&self, of: &Ty, name: &Name, given: &[Given]) -> Ty {
        let (of, fixed) = match of {
            Ty::Meta(of) => (&**of, true),
            _ => (of, false),
        };
        let found: Vec<Found> = self.found(of, name, fixed).into_iter().filter(|f| self.decl(f.id).annotated).collect();
        let fits = self.fitting(&found, given, false);
        let one = |fit: &Fit| self.put(&fit.ret, &self.inferred(fit, given, None));
        match fits.as_slice() {
            [] => Ty::No(Why::Member),
            [first, rest @ ..] => {
                let ty = one(first);
                if rest.iter().all(|f| one(f) == ty) { ty } else { Ty::No(Why::Mixed) }
            }
        }
    }

    fn given(&self, u: u32, call: &Call, deep: bool) -> Vec<Given> {
        let each = |a: &Arg| Given {
            name: a.name.clone(),
            ty: match &a.value {
                Ex::Site(site) if !deep => self.alone(u, *site),
                // Its place is this very call.
                Ex::Dot(name, _) if !deep => Ty::Dot(name.clone()),
                value => self.value(u, value),
            },
            trailing: a.trailing,
        };
        call.args.iter().map(each).collect()
    }

    /// Which parameter takes which argument, or `None` when the names do not fit.
    fn placed(&self, found: &Found, given: &[Given]) -> Option<Fit> {
        let (decl, func) = (self.decl(found.id), self.func(found.id));
        let count = func.keys.len();
        let sign: Vec<Ty> = self.signature(found.id).iter().map(|t| self.put(t, &found.sub)).collect();
        let open = |i: usize| decl.params[i].default.is_some() || decl.params[i].variadic;
        let takes = |i: usize| matches!(sign[i].clone().without(), Ty::Fun(..) | Ty::Var(_) | Ty::No(_) | Ty::LibObj(_) | Ty::Lib(_));
        let place = |late: bool| -> Option<Vec<usize>> {
            let (mut at, mut next) = (Vec::with_capacity(given.len()), 0);
            for (n, g) in given.iter().enumerate() {
                let name = g.name.as_deref().unwrap_or("");
                if g.trailing && g.name.is_none() {
                    // The first closure behind the parentheses goes to the first that takes one.
                    let more = given[n + 1..].iter().filter_map(|g| g.name.as_ref()).filter_map(|m| func.keys.iter().position(|k| k == m)).min();
                    let end = more.unwrap_or(count);
                    let i = if late { (next..end).rev().find(|i| takes(*i)) } else { (next..end).find(|i| takes(*i)) }?;
                    if (next..i).any(|i| !open(i)) {
                        return None;
                    }
                    at.push(i);
                    next = i + 1;
                    continue;
                }
                if name.is_empty() && next > 0 && at.last() == Some(&(next - 1)) && decl.params[next - 1].variadic {
                    at.push(next - 1);
                    continue;
                }
                let i = (next..count).find(|i| *func.keys[*i] == *name)?;
                if (next..i).any(|i| !open(i)) {
                    return None;
                }
                at.push(i);
                next = i + 1;
            }
            let whole = (0..count).all(|i| open(i) || at.contains(&i));
            whole.then_some(at)
        };
        let at = place(false).or_else(|| place(true))?;
        let omitted = (0..count).filter(|i| !at.contains(i)).count() as u32;
        let asks = at.iter().map(|i| match &sign[*i] {
            Ty::Obj(_, args) if decl.params[*i].variadic => args.first().cloned().unwrap_or_else(no),
            ty => ty.clone(),
        });
        let asks = asks.collect();
        let mut vars = decl.vars.clone();
        let ret = self.put(&self.returned(found.id), &found.sub);
        if decl.flags & (flag::CONSTRUCTOR | flag::STATIC) != 0 {
            // `Array(x)`: the call says of what.
            vars.extend(found.sub.values.iter().filter_map(|v| if let Ty::Var(v) = v { Some(v.clone()) } else { None }));
        }
        let body = self.body(found.id);
        let narrow = body.is_some_and(|b| !self.form(b).held.is_empty());
        Some(Fit { id: found.id, asks, vars, ret, omitted, rank: found.rank, narrow })
    }

    /// The declarations that take `given`, the best alone when one is.
    fn fitting(&self, found: &[Found], given: &[Given], names: bool) -> Vec<Fit> {
        let mut fits: Vec<(Fit, Vec<Fits>)> = Vec::new();
        for one in found {
            let Some(fit) = self.placed(one, given) else { continue };
            let ranks: Vec<Fits> = given.iter().zip(&fit.asks).map(|(g, want)| self.converts(&g.ty, want, &fit.vars)).collect();
            if names || !ranks.contains(&Fits::No) {
                fits.push((fit, ranks));
            }
        }
        self.best(fits, given)
    }

    /// Of what fits, what the language would choose.
    fn best(&self, fits: Vec<(Fit, Vec<Fits>)>, given: &[Given]) -> Vec<Fit> {
        if fits.len() < 2 {
            return fits.into_iter().map(|f| f.0).collect();
        }
        let blind: Vec<usize> = (0..given.len()).filter(|i| matches!(given[*i].ty, Ty::No(_))).collect();
        let beats = |a: &(Fit, Vec<Fits>), b: &(Fit, Vec<Fits>)| {
            let (mut better, mut worse) = (false, false);
            for i in (0..given.len()).filter(|i| !blind.contains(i)) {
                let (x, y) = (&a.0.asks[i], &b.0.asks[i]);
                match (a.1[i], b.1[i]) {
                    // Known to fit, against something nobody knows.
                    (p, q) if p != q && p.min(q) != Fits::Maybe => if p > q { better = true } else { worse = true },
                    _ => match self.closer(x, &a.0.vars, y, &b.0.vars) {
                        Some(true) => better = true,
                        Some(false) => worse = true,
                        None => if a.1[i] > b.1[i] { better = true } else if a.1[i] < b.1[i] { worse = true },
                    },
                }
            }
            match (better, worse) {
                (true, false) => true,
                (false, false) => {
                    let tie = |f: &Fit| (f.omitted, !f.narrow, f.rank, !f.vars.is_empty(), f.id);
                    tie(&a.0) < tie(&b.0)
                }
                _ => false,
            }
        };
        let same = |a: &Fit, b: &Fit| blind.iter().all(|i| self.alike(&a.asks[*i], &b.asks[*i]));
        let top = fits.iter().position(|a| fits.iter().all(|b| std::ptr::eq(a, b) || beats(a, b) && same(&a.0, &b.0)));
        match top {
            Some(top) => vec![fits[top].0.clone()],
            None => {
                // Without those that something else beats whatever is not known.
                let left: Vec<Fit> = fits.iter().filter(|b| !fits.iter().any(|a| !std::ptr::eq(a, *b) && beats(a, b) && same(&a.0, &b.0))).map(|f| f.0.clone()).collect();
                if left.is_empty() { fits.into_iter().map(|f| f.0).collect() } else { left }
            }
        }
    }

    /// Does `a` ask for more than `b`?
    fn closer(&self, a: &Ty, free: &[Name], b: &Ty, others: &[Name]) -> Option<bool> {
        if a == b {
            return None;
        }
        let var = |t: &Ty, free: &[Name]| matches!(t, Ty::Var(v) if free.contains(v));
        match (var(a, free), var(b, others)) {
            (true, true) => {
                let count = |t: &Ty| self.line_of(t).len();
                return match count(a).cmp(&count(b)) {
                    std::cmp::Ordering::Equal => None,
                    more => Some(more.is_gt()),
                };
            }
            (true, false) => return if matches!(b, Ty::Any) { Some(true) } else { Some(false) },
            (false, true) => return if matches!(a, Ty::Any) { Some(false) } else { Some(true) },
            _ => {}
        }
        if let (Ty::Fun(p, x), Ty::Fun(q, y)) = (a, b) {
            if p.len() == q.len() {
                return self.closer(x, free, y, others);
            }
        }
        match (self.converts(a, b, others) >= Fits::Loose, self.converts(b, a, free) >= Fits::Loose) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            _ => None,
        }
    }

    // ------------------------------------------------------------- inference

    fn unify(&self, want: &Ty, have: &Ty, vars: &[Name], out: &mut [Option<Ty>]) {
        match (want, have) {
            (_, Ty::No(_) | Ty::Nil | Ty::Never | Ty::Dot(_)) => {}
            (Ty::Var(name), _) => {
                let Some(i) = vars.iter().position(|v| v == name) else { return };
                if matches!(have, Ty::Lambda(_)) {
                    return;
                }
                let have = self.settled(have);
                out[i] = Some(match out[i].take() {
                    Some(known) if !vague(&known) || vague(&have) => known,
                    _ => have,
                });
            }
            (Ty::Opt(want), Ty::Opt(have)) => self.unify(want, have, vars, out),
            (Ty::Opt(want), have) => self.unify(want, have, vars, out),
            (_, Ty::Lit(_) | Ty::List(_) | Ty::Dict(..)) => {
                // `[1, 2]` for a `Set<T>` tells `T`.
                if let (Ty::Obj(_, wants), Ty::List(have)) = (want, have) {
                    if wants.len() == 1 {
                        return self.unify(&wants[0], &self.settled(have), vars, out);
                    }
                }
                if !matches!(have, Ty::Lit(_)) {
                    self.unify(want, &self.settled(have), vars, out);
                }
            }
            (Ty::Obj(id, wants), _) => {
                let line = self.line_of(have);
                if self.protocol(*id) {
                    for (var, want) in self.class(*id).vars.iter().zip(wants.iter()) {
                        self.unify(want, &self.assoc(have, &base(var).into()), vars, out);
                    }
                } else if let Some((_, have)) = line.iter().find(|(k, _)| k == id) {
                    for (want, have) in wants.iter().zip(have.iter()) {
                        self.unify(want, have, vars, out);
                    }
                }
            }
            (Ty::Tuple(want), Ty::Tuple(have)) => want.iter().zip(have.iter()).for_each(|(w, h)| self.unify(&w.1, &h.1, vars, out)),
            (Ty::Fun(want, ret), Ty::Fun(have, gives)) => {
                want.iter().zip(have.iter()).for_each(|(w, h)| self.unify(w, h, vars, out));
                self.unify(ret, gives, vars, out);
            }
            (Ty::Meta(want), Ty::Meta(have)) => self.unify(want, have, vars, out),
            _ => {}
        }
    }

    /// The type parameters that a call decides: from its arguments, from its place,
    /// then from what its closures give. `upto`: closures before this one only.
    fn infer(&self, fit: &Fit, given: &[Given], target: Option<&Ty>, upto: usize) -> Sub {
        let vars = &fit.vars;
        let mut out: Vec<Option<Ty>> = vec![None; vars.len()];
        if vars.is_empty() {
            return Sub::default();
        }
        for (want, g) in fit.asks.iter().zip(given) {
            self.unify(want, &g.ty, vars, &mut out);
        }
        let open = |out: &[Option<Ty>]| out.iter().any(|v| v.as_ref().is_none_or(vague));
        if let Some(target) = target.filter(|_| open(&out)) {
            let mut more = vec![None; vars.len()];
            self.unify(&fit.ret, &target.clone().without(), vars, &mut more);
            for (have, more) in out.iter_mut().zip(more) {
                if have.as_ref().is_none_or(vague) {
                    *have = more.or(have.take());
                }
            }
        }
        // `where S.Element == T`
        self.linked(vars, &mut out);
        for (want, g) in fit.asks.iter().zip(given).take(upto) {
            let (Ty::Lambda(f), Ty::Fun(params, ret)) = (&g.ty, want.clone().without()) else { continue };
            if !open(&out) {
                break;
            }
            for (want, have) in params.iter().zip(self.func(*f).params.iter()) {
                let var = &self.file(f.unit).vars[*have as usize];
                if var.ty != Type::No {
                    self.unify(want, &self.ty(f.unit, &var.ty), vars, &mut out);
                }
            }
            if vars.iter().any(|v| ret.mentions(&Ty::Var(v.clone()))) {
                self.unify(&ret, &self.returned(*f), vars, &mut out);
            }
        }
        self.linked(vars, &mut out);
        Sub { own: None, names: vars.clone(), values: out.into_iter().map(|v| v.unwrap_or_else(no)).collect() }
    }

    fn inferred(&self, fit: &Fit, given: &[Given], target: Option<&Ty>) -> Sub {
        self.infer(fit, given, target, usize::MAX)
    }

    /// What `where S.Element == T` says of `T` once `S` is known.
    fn linked(&self, vars: &[Name], out: &mut [Option<Ty>]) {
        for var in vars {
            for (u, i) in self.w.bounds.get(var).into_iter().flatten() {
                let bound = &self.file(*u).bounds[*i as usize];
                let at = vars.iter().position(|v| v == var).expect("one of them");
                if let (true, Some(have)) = (bound.same, out[at].clone()) {
                    let have = bound.path.iter().fold(have, |t, n| self.assoc(&t, n));
                    self.unify(&self.ty(*u, &bound.ty), &have, vars, out);
                } else if bound.same && bound.path.is_empty() {
                    out[at] = Some(self.ty(*u, &bound.ty));
                }
            }
        }
    }

    /// The type that call `site` asks its argument `at` to have.
    fn asks(&self, u: u32, site: u32, at: u16) -> Ty {
        self.once(&self.asked, (u, site, at), Ty::No(Why::Deep), || {
            let call = &self.file(u).calls[site as usize];
            let reach = self.reach(u, site);
            let fits = match &*reach {
                Reach::Fits(fits) => fits,
                Reach::Lib(..) => return Ty::No(Why::LibraryResult),
                Reach::Held(params, _) => return params.get(at as usize).cloned().unwrap_or_else(no),
                Reach::Built(id, ty) => return self.part_of(*id, ty, call.args[at as usize].name.as_ref()),
                Reach::No(why) => return Ty::No(*why),
            };
            let Some(want) = fits.first().and_then(|f| f.asks.get(at as usize)) else { return no() };
            // Overloads that ask for the same are as good as one.
            if fits.iter().skip(1).any(|f| f.asks.get(at as usize).is_none_or(|w| !self.agree(w, want))) {
                return Ty::No(Why::Mixed);
            }
            let fit = &fits[0];
            if fit.vars.is_empty() {
                return want.clone();
            }
            let mut given = self.given(u, call, false);
            // Not from itself.
            given[at as usize].ty = no();
            let target = self.target_of(u, call);
            let found = self.spelled(u, call, fit).unwrap_or_else(|| self.infer(fit, &given, target.as_ref(), at as usize));
            self.put(want, &found)
        })
    }

    /// The type of the property that a value built from its parts takes.
    fn part_of(&self, id: Id, ty: &Ty, name: Option<&Name>) -> Ty {
        let field = name.and_then(|n| self.w.fields.get(&id)?.get(n)?.first());
        let Some(field) = field else { return no() };
        let args = if let Ty::Obj(_, args) = ty { args.clone() } else { [].into() };
        self.put(&self.var(field.unit, field.var), &self.unheld(field.body, ty, &args))
    }

    fn agree(&self, a: &Ty, b: &Ty) -> bool {
        match (a.clone().without(), b.clone().without()) {
            (Ty::Fun(a, _), Ty::Fun(b, _)) => a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| self.alike(a, b)),
            (a, b) => self.alike(&a, &b),
        }
    }

    /// `f<A, B>()`
    fn spelled(&self, u: u32, call: &Call, fit: &Fit) -> Option<Sub> {
        let own = &self.decl(fit.id).vars;
        (!call.types.is_empty() && call.types.len() == own.len()).then(|| Sub::args(own, &call.types.iter().map(|t| self.ty(u, t)).collect::<Vec<_>>()))
    }

    /// What the place of a call asks for.
    fn target_of(&self, u: u32, call: &Call) -> Option<Ty> {
        let ty = self.place(u, &call.want);
        (!vague(&ty)).then_some(ty)
    }

    /// The result of a call without what its place asks for, nor its closures.
    fn alone(&self, u: u32, site: u32) -> Ty {
        self.once(&self.alone, (u, site), no(), || {
            let call = &self.file(u).calls[site as usize];
            if let Callee::Dot(name) = &call.callee {
                return Ty::Dot(name.clone());
            }
            self.result(u, call, &self.reach(u, site), false)
        })
    }

    fn site(&self, u: u32, site: u32) -> Ty {
        self.once(&self.sites, (u, site), Ty::No(Why::Deep), || {
            let call = &self.file(u).calls[site as usize];
            self.result(u, call, &self.reach(u, site), true)
        })
    }

    fn result(&self, u: u32, call: &Call, reach: &Reach, full: bool) -> Ty {
        let fits = match reach {
            Reach::Fits(fits) => fits,
            Reach::Built(id, ty) => return self.completed(u, call, *id, ty),
            Reach::Lib(_, ty) | Reach::Held(_, ty) => return ty.clone(),
            Reach::No(why) => return Ty::No(*why),
        };
        let Some(first) = fits.first() else { return no() };
        let one = |fit: &Fit| {
            if fit.vars.is_empty() {
                return fit.ret.clone();
            }
            let given = self.given(u, call, full);
            let target = if full { self.target_of(u, call) } else { None };
            let found = self.spelled(u, call, fit).unwrap_or_else(|| self.infer(fit, &given, target.as_ref(), if full { usize::MAX } else { 0 }));
            self.put(&fit.ret, &found)
        };
        let ty = one(first);
        if fits.len() == 1 || fits.iter().skip(1).all(|f| one(f) == ty) {
            return ty;
        }
        let alike = fits.iter().skip(1).all(|f| self.alike(&f.ret, &first.ret) && !vague(&f.ret));
        if alike && !matches!(first.ret, Ty::Var(_)) { ty } else { Ty::No(Why::Mixed) }
    }

    /// `Pair(a: 1, b: "")`: its parts, or its place, say of what.
    fn completed(&self, u: u32, call: &Call, id: Id, ty: &Ty) -> Ty {
        let Ty::Obj(_, args) = ty else { return ty.clone() };
        if !args.iter().any(vague) {
            return ty.clone();
        }
        let vars = &self.class(id).vars;
        let mut found = vec![None; vars.len()];
        for arg in &call.args {
            let field = arg.name.as_ref().and_then(|n| self.w.fields.get(&id)?.get(n)?.first());
            if let Some(field) = field {
                self.unify(&self.var(field.unit, field.var), &self.value(u, &arg.value), vars, &mut found);
            }
        }
        if let Some(target) = self.target_of(u, call) {
            self.unify(&self.whole(id), &target.without(), vars, &mut found);
        }
        Ty::Obj(id, args.iter().zip(found).map(|(a, f)| if vague(a) { f.unwrap_or_else(|| a.clone()) } else { a.clone() }).collect())
    }

    // --------------------------------------------------------------- targets

    fn reach(&self, u: u32, site: u32) -> Rc<Reach> {
        self.once(&self.reached, (u, site), Rc::new(Reach::No(Why::Deep)), || Rc::new(self.leads(u, site)))
    }

    fn leads(&self, u: u32, site: u32) -> Reach {
        let call = &self.file(u).calls[site as usize];
        match &call.callee {
            Callee::No => Reach::No(Why::Expression),
            Callee::Local(f) => {
                let found = Found { id: Id { unit: u, item: *f }, sub: Rc::default(), rank: 0 };
                self.first(u, call, &[found]).unwrap_or(Reach::No(Why::Value))
            }
            Callee::Value(value) => self.invoked(u, call, &self.value(u, value)),
            Callee::Dot(name) => match self.place(u, &call.want).without() {
                Ty::No(why) => Reach::No(if why == Why::Expression { Why::Mixed } else { why }),
                of => self.on(u, call, &Ty::Meta(of.into()), name),
            },
            Callee::Name(scope, name) => self.free(u, call, *scope, name),
            Callee::Member(of, name) => {
                let of = self.value(u, of);
                self.on(u, call, &of, name)
            }
        }
    }

    /// What takes these arguments, by their types or at least by their names.
    fn first(&self, u: u32, call: &Call, found: &[Found]) -> Option<Reach> {
        if found.is_empty() {
            return None;
        }
        let given = self.given(u, call, false);
        for names in [false, true] {
            let fits = self.fitting(found, &given, names);
            if !fits.is_empty() {
                return Some(Reach::Fits(fits));
            }
        }
        None
    }

    /// `A(…)`
    fn built(&self, u: u32, call: &Call, ty: &Ty) -> Reach {
        let ty = match ty {
            Ty::Obj(id, _) if !call.types.is_empty() => Ty::Obj(*id, call.types.iter().map(|t| self.ty(u, t)).collect()),
            ty => ty.clone(),
        };
        match &ty {
            Ty::LibObj(name) | Ty::Lib(name) => return Reach::Lib(name.clone(), Ty::LibObj(name.clone())),
            Ty::No(why) => return Reach::No(*why),
            _ => {}
        }
        // What the call has to say is still a name.
        let open = match &ty {
            Ty::Obj(id, args) if args.iter().any(vague) => {
                let vars = self.class(*id).vars.iter();
                Ty::Obj(*id, args.iter().zip(vars).map(|(a, v)| if vague(a) { Ty::Var(v.clone()) } else { a.clone() }).collect())
            }
            other => other.clone(),
        };
        let found = self.found(&open, &"init".into(), true);
        let given = self.given(u, call, false);
        let fits = self.fitting(&found, &given, false);
        if !fits.is_empty() {
            return Reach::Fits(heirs(fits, &open));
        }
        let Ty::Obj(id, _) = &ty else {
            return self.first(u, call, &found).unwrap_or(Reach::No(Why::Member));
        };
        let line = self.line(*id);
        let class = self.class(*id);
        let own = found.iter().any(|f| self.body(f.id) == Some(*id));
        if class.op == Op::Struct && class.value && !own {
            // Built from its parts, by the initializer that nobody writes.
            return Reach::Built(*id, ty.clone());
        }
        if let Some(reach) = self.first(u, call, &found) {
            return if let Reach::Fits(fits) = reach { Reach::Fits(heirs(fits, &open)) } else { reach };
        }
        match line.outside.first() {
            Some(base) if !own => Reach::Lib(format!("{base}.init").into(), ty.clone()),
            _ if class.op == Op::Interface => Reach::No(Why::Member),
            _ => Reach::Built(*id, ty.clone()),
        }
    }

    /// A value called: `block(x)`, `A.self()`.
    fn invoked(&self, u: u32, call: &Call, of: &Ty) -> Reach {
        match of {
            Ty::No(why) => Reach::No(*why),
            Ty::Opt(of) => self.invoked(u, call, of),
            Ty::Lambda(f) => Reach::Held(self.signature(*f).into(), self.returned(*f)),
            Ty::Fun(params, ret) => Reach::Held(params.clone(), (**ret).clone()),
            Ty::Meta(of) => self.built(u, call, of),
            Ty::Lib(name) | Ty::LibObj(name) => Reach::Lib(name.clone(), Ty::No(Why::LibraryResult)),
            _ => {
                let found = self.found(of, &"callAsFunction".into(), false);
                self.first(u, call, &found).unwrap_or(Reach::No(Why::Value))
            }
        }
    }

    /// `f(…)`
    fn free(&self, u: u32, call: &Call, scope: u32, name: &Name) -> Reach {
        let given = self.given(u, call, false);
        let mut outside = None;
        let mut near = Vec::new();
        for body in self.around(u, scope) {
            let of = self.inside(body);
            let mut found = self.found(&of, name, false);
            found.extend(self.found(&of, name, true).into_iter().filter(|f| !found.iter().any(|o| o.id == f.id)).collect::<Vec<_>>());
            let fits = self.fitting(&found, &given, false);
            if !fits.is_empty() {
                return Reach::Fits(fits);
            }
            if let Some(held) = self.held(&of, name) {
                return self.invoked(u, call, &held);
            }
            outside = outside.or_else(|| self.beyond(&of, name));
            near.extend(found);
        }
        if !name.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '$')) {
            return self.operator(name, &given);
        }
        let tops = self.tops(u, name);
        let fits = self.fitting(&tops, &given, false);
        if !fits.is_empty() {
            return Reach::Fits(fits);
        }
        if let Some(found) = self.look(u, scope, name) {
            let ty = match found {
                Look::Type(ty) => ty,
                Look::Decl(id) => self.instance(id, vec![]),
            };
            return self.built(u, call, &ty);
        }
        if let Some(all) = self.w.values.get(name) {
            if let Some((v, i)) = all.iter().min_by_key(|(v, i)| (World::distance(self.units, u, *v), *v, *i)) {
                return self.invoked(u, call, &self.var(*v, *i));
            }
        }
        // Our idea of the conversions is not complete: the names may be enough.
        for found in [near, tops] {
            if let Some(reach) = self.first(u, call, &found) {
                return reach;
            }
        }
        if let Some(full) = outside {
            return Reach::Lib(full, Ty::No(Why::LibraryResult));
        }
        let mut blind = self.file(u).imports.iter().filter(|m| !self.w.modules.contains(*m));
        match (blind.next(), blind.next()) {
            (Some(module), None) => Reach::Lib(format!("{module}.{name}").into(), Ty::No(Why::LibraryResult)),
            _ => Reach::No(Why::Name),
        }
    }

    /// `a <> b`: declared outside any type, or by the type of one side.
    fn operator(&self, name: &Name, given: &[Given]) -> Reach {
        let ids = self.w.tops.get(name).into_iter().flatten();
        let lines: Vec<(Ty, Vec<(Id, Rc<[Ty]>)>)> = given.iter().map(|g| self.settled(&g.ty).without()).map(|t| (t.clone(), self.line_of(&t))).collect();
        let mut found = Vec::new();
        for id in ids {
            let Some(body) = self.body(*id) else {
                found.push(Found { id: *id, sub: Rc::default(), rank: 0 });
                continue;
            };
            let key = self.key(body);
            let side = lines.iter().find_map(|(of, line)| Some((of, &line.iter().find(|l| l.0 == key)?.1)));
            match side {
                Some((of, seen)) => found.push(Found { id: *id, sub: self.unheld(body, of, seen).into(), rank: 0 }),
                None if lines.iter().any(|l| vague(&l.0)) => found.push(Found { id: *id, sub: Rc::default(), rank: 1 }),
                None => {}
            }
        }
        for names in [false, true] {
            let fits = self.fitting(&found, given, names);
            if !fits.is_empty() {
                return Reach::Fits(fits);
            }
        }
        Reach::No(Why::Name)
    }

    /// `of.name(…)`
    fn on(&self, u: u32, call: &Call, of: &Ty, name: &Name) -> Reach {
        match of {
            Ty::Module(module) => {
                let own = |id: &Id| self.file(id.unit).module == *module;
                let tops: Vec<Found> = self.tops(u, name).into_iter().filter(|f| own(&f.id)).collect();
                if let Some(found) = self.first(u, call, &tops) {
                    return found;
                }
                return match self.w.within(self.units, module, name) {
                    Some(id) => self.built(u, call, &self.instance(id, vec![])),
                    None if self.w.modules.contains(module) => Reach::No(Why::Name),
                    None => Reach::Lib(format!("{module}.{name}").into(), Ty::No(Why::LibraryResult)),
                };
            }
            Ty::Lib(path) | Ty::LibObj(path) => {
                // What an extension of the project adds to it was seen before.
                let built = name.starts_with(char::is_uppercase);
                let full: Name = if &**name == "init" { path.clone() } else { format!("{path}.{name}").into() };
                return Reach::Lib(full.clone(), if built || &**name == "init" { Ty::LibObj(full) } else { Ty::No(Why::LibraryResult) });
            }
            Ty::No(why) => return Reach::No(*why),
            Ty::Opt(inner) => {
                let whole = self.known("Optional", &[(**inner).clone()]);
                let own = self.found(&whole, name, false);
                let given = self.given(u, call, false);
                let fits = self.fitting(&own, &given, false);
                return if fits.is_empty() { self.on(u, call, inner, name) } else { Reach::Fits(fits) };
            }
            _ => {}
        }
        if let Ty::Meta(inner) = of {
            if &**name == "init" {
                return self.built(u, call, inner);
            }
            let found = self.found(inner, name, true);
            if let Some(reach) = self.first(u, call, &found) {
                return reach;
            }
            if self.inner(inner, name).is_some() {
                return self.built(u, call, &self.assoc(inner, name));
            }
        }
        let settled = self.settled(of);
        if &**name == "init" {
            // `self.init(…)`, `super.init(…)`
            return match &settled {
                Ty::Meta(_) => Reach::No(Why::Member),
                of => match self.built(u, call, of) {
                    Reach::Built(id, _) if self.line(id).types.iter().any(|t| self.w.methods.get(&t.0).is_some_and(|m| m.contains_key("init"))) => {
                        let found = self.found(of, name, true);
                        self.first(u, call, &found).unwrap_or(Reach::Built(id, of.clone()))
                    }
                    other => other,
                },
            };
        }
        let found = self.found(&settled, name, false);
        let given = self.given(u, call, false);
        let fits = self.fitting(&found, &given, false);
        if !fits.is_empty() {
            return Reach::Fits(fits);
        }
        if let Some(held) = self.held(of, name) {
            return self.invoked(u, call, &held);
        }
        if let Some(reach) = self.first(u, call, &found) {
            return reach;
        }
        match self.beyond(&settled, name) {
            Some(full) => Reach::Lib(full, Ty::No(Why::LibraryResult)),
            None => Reach::No(match settled {
                Ty::Dot(_) => Why::Mixed,
                Ty::Lambda(_) | Ty::Fun(..) => Why::Value,
                _ => Why::Member,
            }),
        }
    }

    fn answer(&self, p: &Project, u: u32, site: u32) -> Answer {
        self.fuel.set(FUEL);
        self.cut.set(false);
        let target = match &*self.reach(u, site) {
            Reach::Fits(fits) => {
                let mut ids: Vec<Id> = Vec::new();
                for fit in fits {
                    if !ids.contains(&fit.id) {
                        ids.push(fit.id);
                    }
                }
                match ids.as_slice() {
                    [] => Target::Unknown(Why::Expression),
                    [one] => Target::Function(*one),
                    many => Target::OneOf(many.iter().map(|i| Target::Function(*i)).collect()),
                }
            }
            Reach::Built(id, _) => Target::Class(*id),
            Reach::Lib(name, _) => Target::Library(name.clone()),
            Reach::Held(..) => Target::Unknown(Why::Value),
            Reach::No(why) => Target::Unknown(*why),
        };
        let likely = match (&target, &self.file(u).calls[site as usize].callee) {
            (Target::Unknown(_), Callee::Member(_, name)) => p.only_named(name),
            _ => None,
        };
        Answer { likely, ..Answer::from(target) }
    }
}

/// `UILabel()` is a label, although its class inherits the initializer.
fn heirs(mut fits: Vec<Fit>, built: &Ty) -> Vec<Fit> {
    let Ty::Obj(id, _) = built else { return fits };
    for fit in &mut fits {
        let fails = matches!(fit.ret, Ty::Opt(_));
        if matches!(fit.ret.clone().without(), Ty::Obj(of, _) if of != *id) {
            fit.ret = if fails { Ty::opt(built.clone()) } else { built.clone() };
        }
    }
    fits
}
