//! Who a Java or Kotlin call reaches, once every file is there.
use super::form::*;
use crate::link::{parallel, Answer, Id, Project, Target, Why};
use crate::unit::{ClassDecl, FnDecl, Name, Owner, Unit};
use sci_uast::{flag, Lang, Op};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

type Args = Arc<[Ty]>;

#[derive(Clone, Debug, PartialEq)]
enum Ty {
    No(Why),
    Null,
    Void,
    /// `throw`, `return`: fits everywhere.
    Never,
    /// `int`, `boolean`…
    Prim(&'static str),
    Obj(Id, Args),
    /// The class itself, as in `Math.max`.
    Class(Id),
    Array(Arc<Ty>),
    Var(Name),
    /// A function type of Kotlin; `true` when its first parameter is the receiver.
    Fun(Args, Arc<Ty>, bool),
    And(Args),
    Lambda(Id),
    /// `A::b`: the object or the class, and the name.
    Ref(Arc<Ty>, Name),
    Package(Name),
    /// A Kotlin file, seen from Java: `UtilKt`.
    Facade(u32),
    /// Something named in a library we have no description of, and an object of it.
    Lib(Name),
    LibObj(Name),
}

const PRIMS: [&str; 8] = ["byte", "short", "char", "int", "long", "float", "double", "boolean"];
const BOXES: [&str; 8] = ["Byte", "Short", "Character", "Integer", "Long", "Float", "Double", "Boolean"];
/// The same, in Kotlin.
const KOTLIN: [&str; 8] = ["Byte", "Short", "Char", "Int", "Long", "Float", "Double", "Boolean"];

/// Classes that Kotlin gives another name: its own, then that of Java. The first
/// Kotlin name is what a value coming from Java is taken for.
const TWINS: [(&str, &str); 34] = [
    ("kotlin.Any", "java.lang.Object"),
    ("kotlin.String", "java.lang.String"),
    ("kotlin.CharSequence", "java.lang.CharSequence"),
    ("kotlin.Throwable", "java.lang.Throwable"),
    ("kotlin.Number", "java.lang.Number"),
    ("kotlin.Comparable", "java.lang.Comparable"),
    ("kotlin.Enum", "java.lang.Enum"),
    ("kotlin.Annotation", "java.lang.annotation.Annotation"),
    ("kotlin.Cloneable", "java.lang.Cloneable"),
    ("kotlin.Nothing", "java.lang.Void"),
    ("kotlin.Byte", "java.lang.Byte"),
    ("kotlin.Short", "java.lang.Short"),
    ("kotlin.Char", "java.lang.Character"),
    ("kotlin.Int", "java.lang.Integer"),
    ("kotlin.Long", "java.lang.Long"),
    ("kotlin.Float", "java.lang.Float"),
    ("kotlin.Double", "java.lang.Double"),
    ("kotlin.Boolean", "java.lang.Boolean"),
    ("kotlin.collections.MutableIterable", "java.lang.Iterable"),
    ("kotlin.collections.Iterable", "java.lang.Iterable"),
    ("kotlin.collections.MutableIterator", "java.util.Iterator"),
    ("kotlin.collections.Iterator", "java.util.Iterator"),
    ("kotlin.collections.MutableListIterator", "java.util.ListIterator"),
    ("kotlin.collections.ListIterator", "java.util.ListIterator"),
    ("kotlin.collections.MutableCollection", "java.util.Collection"),
    ("kotlin.collections.Collection", "java.util.Collection"),
    ("kotlin.collections.MutableList", "java.util.List"),
    ("kotlin.collections.List", "java.util.List"),
    ("kotlin.collections.MutableSet", "java.util.Set"),
    ("kotlin.collections.Set", "java.util.Set"),
    ("kotlin.collections.MutableMap", "java.util.Map"),
    ("kotlin.collections.Map", "java.util.Map"),
    ("kotlin.collections.MutableMap.MutableEntry", "java.util.Map.Entry"),
    ("kotlin.collections.Map.Entry", "java.util.Map.Entry"),
];

/// Packages open in every file, best first.
const JAVA: &[&str] = &["java.lang"];
const DEFAULTS: &[&str] = &[
    "kotlin",
    "kotlin.collections",
    "kotlin.text",
    "kotlin.io",
    "kotlin.ranges",
    "kotlin.sequences",
    "kotlin.comparisons",
    "kotlin.annotation",
    "kotlin.jvm",
    "java.lang",
];

/// First words of packages, where nothing says that they are.
const ROOTS: [&str; 13] =
    ["java", "javax", "jakarta", "com", "org", "net", "io", "dev", "android", "androidx", "kotlin", "kotlinx", "edu"];

const MAX_DEPTH: u32 = 160;
/// Steps for one answer; what needs more is not worth the wait.
const FUEL: u32 = 200_000;

fn none() -> Args {
    Arc::new([])
}

fn no() -> Ty {
    Ty::No(Why::Expression)
}

fn join(a: &str, b: &str) -> Name {
    if a.is_empty() { b.into() } else { format!("{a}.{b}").into() }
}

fn prim(name: &str) -> Option<&'static str> {
    PRIMS.iter().copied().find(|p| *p == name)
}

fn subst(ty: &Ty, names: &[Name], values: &[Ty]) -> Ty {
    let each = |list: &Args| list.iter().map(|t| subst(t, names, values)).collect::<Args>();
    match ty {
        Ty::Var(name) => match names.iter().position(|n| n == name) {
            Some(i) => values.get(i).cloned().unwrap_or_else(no),
            None => ty.clone(),
        },
        Ty::Obj(id, args) if !args.is_empty() => Ty::Obj(*id, each(args)),
        Ty::Array(of) => Ty::Array(subst(of, names, values).into()),
        Ty::Fun(params, ret, receiver) => Ty::Fun(each(params), subst(ret, names, values).into(), *receiver),
        Ty::And(parts) => Ty::And(each(parts)),
        _ => ty.clone(),
    }
}

fn mentions(ty: &Ty, names: &[Name]) -> bool {
    match ty {
        Ty::Var(name) => names.contains(name),
        Ty::Obj(_, args) | Ty::And(args) => args.iter().any(|t| mentions(t, names)),
        Ty::Array(of) => mentions(of, names),
        Ty::Fun(params, ret, _) => params.iter().any(|t| mentions(t, names)) || mentions(ret, names),
        _ => false,
    }
}

/// Is something in it not known?
fn vague(ty: &Ty) -> bool {
    match ty {
        Ty::No(_) => true,
        Ty::Obj(_, args) | Ty::And(args) => args.iter().any(vague),
        Ty::Array(of) => vague(of),
        Ty::Fun(params, ret, _) => params.iter().any(vague) || vague(ret),
        _ => false,
    }
}

/// How many directories two files have in common.
fn shared(a: &str, b: &str) -> usize {
    a.split('/').zip(b.split('/')).take_while(|(a, b)| a == b).count()
}

/// What the files declare, before any evaluation.
#[derive(Default)]
struct World {
    /// `a.b.C.D` to its classes: one per variant of a build, most often one.
    types: HashMap<Name, Vec<Id>>,
    names: HashMap<Id, Name>,
    packages: HashSet<Name>,
    nested: HashMap<Id, HashMap<Name, Id>>,
    outer: HashMap<Id, Id>,
    methods: HashMap<Id, HashMap<Name, Vec<Id>>>,
    makers: HashMap<Id, Vec<Id>>,
    fields: HashMap<Id, HashMap<Name, u32>>,
    accessors: HashSet<(Id, Name)>,
    /// Functions outside any class, by package and name; and in one class, those
    /// that extend another type.
    tops: HashMap<(Name, Name), Vec<Id>>,
    /// Properties outside any class: unit and variable, or the getter of an extension.
    values: HashMap<(Name, Name), Vec<(u32, u32)>>,
    getters: HashMap<(Name, Name), Vec<Id>>,
    facades: HashMap<Name, u32>,
    bounds: HashMap<Name, Vec<(u32, Type)>>,
    /// Another name in Kotlin, in Java.
    kotlin: HashMap<Id, Id>,
    java: HashMap<Id, Id>,
}

fn file(unit: &Unit) -> Option<&File> {
    unit.jvm.as_deref()
}

/// Answers for the Java and the Kotlin of a project.
pub(crate) fn resolve(p: &mut Project, out: &mut [Vec<Answer>]) {
    for (u, answers, _) in all(p, None) {
        out[u as usize] = answers;
    }
}

/// For each file that is `wanted`, the classes that its calls name and that nobody describes.
pub(crate) fn missed(p: &Project, wanted: &dyn Fn(u32) -> bool) -> Vec<(u32, BTreeSet<Name>)> {
    all(p, Some(wanted)).into_iter().map(|(u, _, missed)| (u, missed)).collect()
}

/// The packages with functions outside any class.
pub(crate) fn open_packages(units: &[Unit]) -> HashSet<Name> {
    let open = |unit: &&Unit| unit.functions.iter().any(|f| f.outer.is_none() && !f.name.is_empty() && !matches!(f.owner, Owner::Class(_)));
    units.iter().filter(open).filter_map(|unit| Some(file(unit)?.package.clone())).collect()
}

/// What the files import and nobody describes.
pub(crate) fn imported(units: &[Unit]) -> Vec<String> {
    let world = World::new(units);
    let eval = Eval::new(units, &world, false);
    let mut out = BTreeSet::new();
    for (u, unit) in units.iter().enumerate().filter(|(_, u)| !u.library) {
        for i in file(unit).into_iter().flat_map(|f| &f.imports) {
            if i.star {
                if !eval.described(&i.path) {
                    out.insert(format!("{}.*", i.path));
                }
                continue;
            }
            let at = i.path.rsplit_once('.').map(|(package, name)| (Name::from(package), Name::from(name)));
            let top = at.is_some_and(|at| world.tops.contains_key(&at) || world.values.contains_key(&at) || world.getters.contains_key(&at));
            if !top && eval.path(u as u32, &i.path).is_none() {
                out.insert(i.path.to_string());
            }
        }
    }
    out.into_iter().collect()
}

/// The answers of every file, or of some to know what they miss.
fn all(p: &Project, some: Option<&dyn Fn(u32) -> bool>) -> Vec<(u32, Vec<Answer>, BTreeSet<Name>)> {
    let todo: Vec<u32> = (0..p.units.len() as u32)
        .filter(|u| some.is_none_or(|wanted| wanted(*u)) && !p.units[*u as usize].library && file(&p.units[*u as usize]).is_some_and(|f| !f.calls.is_empty()))
        .collect();
    if todo.is_empty() {
        return vec![];
    }
    let (world, watch) = (World::new(&p.units), some.is_some());
    let found = parallel(&todo, || Eval::new(&p.units, &world, watch), |eval, u| {
        // What was found for another file depends on the order of the threads.
        eval.forget();
        let calls = p.units[u as usize].calls.len() as u32;
        ((0..calls).map(|site| eval.answer(p, u, site)).collect::<Vec<Answer>>(), eval.missed.take())
    });
    found.into_iter().map(|(u, (answers, missed))| (u, answers, missed)).collect()
}

/// How a call was read, and what each of its parts is, for whoever debugs this.
pub(crate) fn explain(units: &[Unit], u: u32, site: u32) -> String {
    let world = World::new(units);
    let eval = Eval::new(units, &world, false);
    let call = &eval.file(u).calls[site as usize];
    let mut out = format!("{call:?}\n  {:?}\n", eval.reach(u, site));
    let mut ex = match &call.callee {
        Callee::Member(of, _) | Callee::Inner(of, _) | Callee::Value(of) => Some(of),
        _ => None,
    };
    while let Some(of) = ex {
        out.push_str(&format!("  of {:?}\n", eval.show(&eval.value(u, of))));
        ex = match of {
            Ex::Member(of, _) | Ex::Elem(of) | Ex::Index(of, _) | Ex::Held(of) | Ex::Part(of, _) => Some(of),
            Ex::Var(v) => {
                let var = &eval.file(u).vars[*v as usize];
                out.push_str(&format!("  var {var:?}\n"));
                Some(&var.value).filter(|v| **v != Ex::No)
            }
            Ex::Site(s) => {
                out.push_str(&explain(units, u, *s));
                None
            }
            _ => None,
        };
    }
    for arg in &call.args {
        out.push_str(&format!("  arg {:?}\n", eval.show(&eval.value(u, &arg.value))));
    }
    out
}

impl World {
    fn new(units: &[Unit]) -> Self {
        let mut w = Self::default();
        for (u, unit) in units.iter().enumerate() {
            let Some(file) = file(unit) else { continue };
            let u = u as u32;
            let mut space: &str = &file.package;
            while !space.is_empty() && w.packages.insert(space.into()) {
                space = space.rsplit_once('.').map_or("", |(up, _)| up);
            }
            w.classes(u, unit, file);
            w.functions(u, unit, file);
            for (name, var, _) in &file.tops {
                w.values.entry((file.package.clone(), name.clone())).or_default().push((u, *var));
            }
            for (name, ty) in &file.bounds {
                w.bounds.entry(name.clone()).or_default().push((u, ty.clone()));
            }
            if unit.lang == Lang::Kotlin {
                let stem = unit.path.rsplit('/').next().and_then(|n| n.split('.').next()).unwrap_or("");
                let mut letters = stem.chars();
                let name: String = letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default();
                w.facades.entry(join(&file.package, &format!("{name}Kt"))).or_insert(u);
            }
        }
        for (kotlin, java) in TWINS {
            if let (Some([k, ..]), Some([j, ..])) = (w.types.get(kotlin).map(Vec::as_slice), w.types.get(java).map(Vec::as_slice)) {
                let (k, j) = (*k, *j);
                w.kotlin.entry(j).or_insert(k);
                w.java.insert(k, j);
            }
        }
        w
    }

    fn classes(&mut self, u: u32, unit: &Unit, file: &File) {
        let near: HashSet<u32> = file.scopes.iter().flat_map(|s| s.near.iter().map(|n| n.1)).collect();
        for (c, class) in unit.classes.iter().enumerate() {
            let id = Id { unit: u, item: c as u32 };
            if class.op == Op::Namespace {
                continue;
            }
            let fields = self.fields.entry(id).or_default();
            for ((name, _), var) in class.fields.iter().zip(&file.classes[c].fields) {
                fields.entry(name.clone()).or_insert(*var);
            }
            let up = class.outer.filter(|o| unit.classes[*o as usize].op != Op::Namespace);
            if let Some(up) = up {
                self.outer.insert(id, Id { unit: u, item: up });
            }
            self.names.insert(id, class.path.clone());
            if class.name.is_empty() || near.contains(&(c as u32)) || class.vars.len() > 64 {
                continue;
            }
            if let Some(up) = up {
                self.nested.entry(Id { unit: u, item: up }).or_default().entry(class.name.clone()).or_insert(id);
            }
            self.types.entry(class.path.clone()).or_default().push(id);
        }
    }

    fn functions(&mut self, u: u32, unit: &Unit, file: &File) {
        for (f, decl) in unit.functions.iter().enumerate() {
            let (id, func) = (Id { unit: u, item: f as u32 }, &file.functions[f]);
            match decl.owner {
                Owner::Class(c) => {
                    let class = Id { unit: u, item: c };
                    if decl.flags & flag::CONSTRUCTOR != 0 {
                        self.makers.entry(class).or_default().push(id);
                    } else if decl.flags & flag::ACCESSOR != 0 {
                        self.accessors.insert((class, decl.name.clone()));
                        if func.property {
                            self.getters.entry((join("class", &class_key(class)), decl.name.clone())).or_default().push(id);
                        }
                    } else {
                        self.methods.entry(class).or_default().entry(decl.name.clone()).or_default().push(id);
                    }
                }
                _ if decl.name.is_empty() || decl.outer.is_some() => {}
                _ => {
                    let at = (file.package.clone(), decl.name.clone());
                    if decl.flags & flag::ACCESSOR == 0 {
                        self.tops.entry(at).or_default().push(id);
                    } else if func.property {
                        self.getters.entry(at).or_default().push(id);
                    }
                }
            }
        }
    }
}

fn class_key(id: Id) -> String {
    format!("{}:{}", id.unit, id.item)
}

/// A class with what it inherits: its class chain, then the interfaces.
#[derive(Default)]
struct Line {
    classes: Vec<(Id, Args)>,
    /// Bases that nobody describes.
    outside: Vec<Name>,
    /// Bases of which nothing is known.
    unknown: bool,
}

/// Functions of one name that a call may reach, asked together.
#[derive(Clone, Default)]
struct Level {
    ids: Vec<Id>,
    /// The object, for methods and for what extends it.
    receiver: Option<Ty>,
    extends: bool,
}

/// One way to read a call: which argument goes where.
#[derive(Clone, Debug)]
struct Fit {
    id: Id,
    /// The parameter of each argument, the variables of its class replaced.
    asks: Vec<Ty>,
    vars: Vec<Name>,
    ret: Ty,
    expanded: bool,
    omitted: usize,
    /// The receiver that an extension declares.
    on: Option<Ty>,
    receiver: Option<Ty>,
}

/// What stands behind the callee of a call.
#[derive(Clone, Debug)]
enum Reach {
    Fits(Vec<Fit>),
    /// An object is built and no constructor says how; with what it is.
    Built(Id, Ty),
    /// A member that the compiler writes: `values()`, the accessor of a record.
    Written(Id, Ty),
    Lib(Name, Ty),
    /// A value that holds a function: which one is not known, what it gives is.
    Held(Args, Ty),
    No(Why),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Ok {
    No,
    Maybe,
    /// Boxed, or a function taken for an interface.
    Loose,
    Yes,
}

type Memo<K, V> = RefCell<HashMap<K, Option<V>>>;

struct Eval<'p> {
    /// Whether the classes without a description are noted, and these.
    watch: bool,
    missed: RefCell<BTreeSet<Name>>,
    units: &'p [Unit],
    w: &'p World,
    lines: RefCell<HashMap<(Id, bool), Rc<Line>>>,
    lining: RefCell<HashSet<(Id, bool)>>,
    named: RefCell<HashMap<(u32, u32, Name), Option<Ty>>>,
    vars: Memo<(u32, u32), Ty>,
    returns: Memo<Id, Ty>,
    reached: Memo<(u32, u32), Rc<Reach>>,
    alone: Memo<(u32, u32), Ty>,
    sites: Memo<(u32, u32), Ty>,
    asked: Memo<(u32, u32, u16), Ty>,
    /// Busy keys, with the depth at which each was entered.
    depth: Cell<u32>,
    /// The outermost evaluation in progress that the current one asked for in vain.
    cut: Cell<u32>,
    fuel: Cell<u32>,
}

impl<'p> Eval<'p> {
    fn new(units: &'p [Unit], w: &'p World, watch: bool) -> Self {
        Self {
            watch,
            missed: RefCell::default(),
            units,
            w,
            lines: RefCell::default(),
            lining: RefCell::default(),
            named: RefCell::default(),
            vars: RefCell::default(),
            returns: RefCell::default(),
            reached: RefCell::default(),
            alone: RefCell::default(),
            sites: RefCell::default(),
            asked: RefCell::default(),
            depth: Cell::new(0),
            cut: Cell::new(u32::MAX),
            fuel: Cell::new(FUEL),
        }
    }

    /// A type in words.
    fn show(&self, ty: &Ty) -> String {
        let list = |l: &Args| l.iter().map(|t| self.show(t)).collect::<Vec<_>>().join(", ");
        match ty {
            Ty::Obj(id, args) if args.is_empty() => self.full(*id).to_owned(),
            Ty::Obj(id, args) => format!("{}<{}>", self.full(*id), list(args)),
            Ty::Class(id) => format!("class {}", self.full(*id)),
            Ty::Array(of) => format!("{}[]", self.show(of)),
            Ty::And(parts) => list(parts).replace(", ", " & "),
            Ty::Fun(params, ret, receiver) => format!("({}{}) -> {}", if *receiver { "this " } else { "" }, list(params), self.show(ret)),
            _ => format!("{ty:?}"),
        }
    }

    fn forget(&self) {
        self.vars.borrow_mut().clear();
        self.returns.borrow_mut().clear();
        self.reached.borrow_mut().clear();
        self.alone.borrow_mut().clear();
        self.sites.borrow_mut().clear();
        self.asked.borrow_mut().clear();
        self.named.borrow_mut().clear();
        self.lines.borrow_mut().clear();
    }

    /// Memoised. What needed itself to be known is not kept for others: it would
    /// depend on who asked first.
    fn once<K: std::hash::Hash + Eq + Clone, V: Clone>(&self, memo: &Memo<K, V>, key: K, deep: V, f: impl FnOnce() -> V) -> V {
        match memo.borrow().get(&key) {
            Some(Some(found)) => return found.clone(),
            Some(None) => {
                self.cut.set(0);
                return deep;
            }
            None => {}
        }
        let depth = self.depth.get();
        if depth >= MAX_DEPTH || self.fuel.get() == 0 {
            self.cut.set(0);
            return deep;
        }
        self.fuel.set(self.fuel.get() - 1);
        self.depth.set(depth + 1);
        memo.borrow_mut().insert(key.clone(), None);
        let before = self.cut.replace(u32::MAX);
        let out = f();
        self.depth.set(depth);
        // Asked again at the top, where nothing is in progress, it is final.
        if self.cut.get() == u32::MAX || depth == 0 {
            memo.borrow_mut().insert(key, Some(out.clone()));
            self.cut.set(before);
        } else {
            memo.borrow_mut().remove(&key);
        }
        out
    }

    fn unit(&self, u: u32) -> &'p Unit {
        &self.units[u as usize]
    }

    fn file(&self, u: u32) -> &'p File {
        file(&self.units[u as usize]).expect("a file of Java or Kotlin")
    }

    fn kotlin(&self, u: u32) -> bool {
        self.unit(u).lang == Lang::Kotlin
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

    /// The class `a.b.C`, the nearest to file `u` when there are several.
    fn at(&self, u: u32, full: &str) -> Option<Id> {
        let all = self.w.types.get(full)?;
        match all.as_slice() {
            [one] => Some(*one),
            many => {
                let from = &*self.unit(u).path;
                many.iter().copied().max_by_key(|id| (!self.unit(id.unit).library, shared(&self.unit(id.unit).path, from), std::cmp::Reverse(*id)))
            }
        }
    }

    fn miss(&self, full: &str) {
        if self.watch && !self.missed.borrow().contains(full) {
            self.missed.borrow_mut().insert(full.into());
        }
    }

    /// The class itself, or what stands for it.
    fn type_at(&self, u: u32, full: &str) -> Option<Ty> {
        self.at(u, full).map(Ty::Class)
    }

    fn known(&self, u: u32, full: &str, args: &[Ty]) -> Ty {
        match self.at(u, full) {
            Some(id) => self.object(id, args.to_vec()),
            None => {
                self.miss(full);
                Ty::LibObj(full.into())
            }
        }
    }

    /// `C` with its arguments; those left out are not known.
    fn object(&self, id: Id, mut args: Vec<Ty>) -> Ty {
        args.resize(self.class(id).vars.len(), no());
        Ty::Obj(id, args.into())
    }

    /// An object of a class seen from inside: its arguments are its variables.
    fn inside(&self, id: Id) -> Ty {
        Ty::Obj(id, self.class(id).vars.iter().cloned().map(Ty::Var).collect())
    }

    // ----------------------------------------------------------------- types

    /// `name` as a type, seen from `scope`: a class around, one they inherit, one
    /// that is imported, one of the package.
    fn type_named(&self, u: u32, scope: u32, name: &Name) -> Option<Ty> {
        let key = (u, scope, name.clone());
        if let Some(found) = self.named.borrow().get(&key) {
            return found.clone();
        }
        // While its own bases are being read, a class has none.
        self.named.borrow_mut().insert(key.clone(), None);
        let found = self.look(u, scope, name);
        if self.lining.borrow().is_empty() {
            self.named.borrow_mut().insert(key, found.clone());
        } else {
            self.named.borrow_mut().remove(&key);
        }
        found
    }

    fn look(&self, u: u32, scope: u32, name: &Name) -> Option<Ty> {
        let file = self.file(u);
        let mut at = scope;
        while let Some(s) = file.scopes.get(at as usize) {
            if let Some((_, c)) = s.near.iter().rev().find(|(n, _)| n == name) {
                return Some(Ty::Class(Id { unit: u, item: *c }));
            }
            if let Place::Class(c) = s.place {
                let id = Id { unit: u, item: c };
                if self.class(id).name == *name {
                    return Some(Ty::Class(id));
                }
                if let Some(found) = self.inner(id, name) {
                    return Some(Ty::Class(found));
                }
            }
            at = s.up;
        }
        let single = file.imports.iter().filter(|i| !i.star && i.name == *name);
        let mut foreign = None;
        for import in single {
            match self.path(u, &import.path) {
                Some(ty @ (Ty::Class(_) | Ty::Facade(_))) => return Some(ty),
                _ => foreign = foreign.or(Some(&import.path)),
            }
        }
        if let Some(path) = foreign {
            self.miss(path);
            return Some(Ty::Lib(path.clone()));
        }
        let own = self.type_at(u, &join(&file.package, name));
        let stars = || file.imports.iter().filter(|i| i.star);
        let star = || stars().find_map(|i| self.type_at(u, &join(&i.path, name)));
        let defaults = if self.kotlin(u) { DEFAULTS } else { JAVA };
        let usual = || defaults.iter().find_map(|p| self.type_at(u, &join(p, name)));
        let facade = || self.w.facades.get(&join(&file.package, name)).map(|u| Ty::Facade(*u));
        if let Some(found) = own.or_else(star).or_else(usual).or_else(facade) {
            return Some(found);
        }
        if self.watch && name.starts_with(char::is_uppercase) {
            stars().for_each(|i| self.miss(&join(&i.path, name)));
            self.miss(&join(&file.package, name));
        }
        // Only one package can hold it.
        let mut unknown = stars().filter(|i| !self.described(&i.path));
        match (unknown.next(), unknown.next()) {
            (Some(one), None) if name.starts_with(char::is_uppercase) => Some(Ty::Lib(join(&one.path, name))),
            _ => None,
        }
    }

    /// Is everything of this package, or class, known?
    fn described(&self, path: &Name) -> bool {
        self.w.types.contains_key(path) || self.w.packages.contains(path)
    }

    /// The class `name` in `id` or in what it inherits.
    fn inner(&self, id: Id, name: &Name) -> Option<Id> {
        let own = |id: &Id| self.w.nested.get(id).and_then(|n| n.get(name)).copied();
        own(&id).or_else(|| {
            let line = self.line(id, self.kotlin(id.unit));
            line.classes.iter().skip(1).find_map(|(c, _)| own(c))
        })
    }

    /// A full name: a class, or one inside a class.
    fn path(&self, u: u32, path: &str) -> Option<Ty> {
        if let Some(found) = self.type_at(u, path) {
            return Some(found);
        }
        if let Some(facade) = self.w.facades.get(path) {
            return Some(Ty::Facade(*facade));
        }
        let (up, name) = path.rsplit_once('.')?;
        match self.path(u, up)? {
            Ty::Class(id) => self.inner(id, &name.into()).map(Ty::Class),
            _ => None,
        }
    }

    fn ty(&self, u: u32, ty: &Type) -> Ty {
        match ty {
            Type::No => no(),
            Type::Any => no(),
            Type::Var(name) => Ty::Var(name.clone()),
            Type::Array(of) => Ty::Array(self.ty(u, of).into()),
            Type::Fun(params, ret, receiver) => {
                Ty::Fun(params.iter().map(|p| self.ty(u, p)).collect(), self.ty(u, ret).into(), *receiver)
            }
            Type::And(parts) => Ty::And(parts.iter().map(|p| self.ty(u, p)).collect()),
            Type::Own(c) => self.inside(Id { unit: u, item: *c }),
            Type::Named(scope, parts) => {
                let Some((first, args)) = parts.first() else { return no() };
                let args: Vec<Ty> = args.iter().map(|a| self.ty(u, a)).collect();
                if parts.len() == 1 && !self.kotlin(u) {
                    if let Some(prim) = prim(first) {
                        return Ty::Prim(prim);
                    }
                    if &**first == "void" {
                        return Ty::Void;
                    }
                }
                let mut at = self.type_named(u, *scope, first);
                let (mut full, mut last) = (first.to_string(), args);
                for (name, args) in &parts[1..] {
                    full = format!("{full}.{name}");
                    last = args.iter().map(|a| self.ty(u, a)).collect();
                    at = match at {
                        Some(Ty::Class(id)) => self.inner(id, name).map(Ty::Class),
                        Some(Ty::Lib(path)) => Some(Ty::Lib(join(&path, name))),
                        _ => self.type_at(u, &full),
                    };
                }
                match at {
                    Some(Ty::Class(id)) => self.instance(u, id, last),
                    Some(Ty::Lib(path)) => {
                        self.miss(&path);
                        Ty::LibObj(path)
                    }
                    None if parts.len() > 1 && first.starts_with(char::is_lowercase) => {
                        self.miss(&full);
                        Ty::LibObj(full.into())
                    }
                    _ => Ty::No(Why::Name),
                }
            }
        }
    }

    /// `C<args>`; an alias is what it names.
    fn instance(&self, u: u32, id: Id, args: Vec<Ty>) -> Ty {
        let alias = &self.form(id).alias;
        if *alias != Type::No {
            let depth = self.depth.get();
            if depth >= MAX_DEPTH {
                return no();
            }
            self.depth.set(depth + 1);
            let named = self.ty(id.unit, alias);
            self.depth.set(depth);
            return subst(&named, &self.class(id).vars, &args);
        }
        let name = self.w.names.get(&id).map_or("", |n| &**n);
        match name {
            "kotlin.Array" => Ty::Array(args.into_iter().next().unwrap_or_else(no).into()),
            "kotlin.Unit" => Ty::Void,
            "kotlin.Nothing" => Ty::Never,
            _ => {
                let array = name.strip_prefix("kotlin.").and_then(|n| n.strip_suffix("Array"));
                match array.filter(|n| KOTLIN.contains(n)) {
                    Some(of) => Ty::Array(self.known(u, &format!("kotlin.{of}"), &[]).into()),
                    None => self.object(id, args),
                }
            }
        }
    }

    /// The same class, under the name of the other language.
    fn twin(&self, id: Id, kotlin: bool) -> Id {
        let to = if kotlin { &self.w.kotlin } else { &self.w.java };
        to.get(&id).copied().unwrap_or(id)
    }

    /// One name for both.
    fn key(&self, id: Id) -> Id {
        self.twin(id, false)
    }

    fn full(&self, id: Id) -> &'p str {
        self.w.names.get(&id).map_or("", |n| n)
    }

    /// What a value is for a file of this language: `int` is `kotlin.Int`.
    fn seen(&self, u: u32, ty: &Ty) -> Ty {
        let kotlin = self.kotlin(u);
        match ty {
            Ty::Prim(name) if kotlin => {
                let at = PRIMS.iter().position(|p| p == name).unwrap_or(3);
                self.known(u, &format!("kotlin.{}", KOTLIN[at]), &[])
            }
            Ty::Obj(id, args) => {
                if !kotlin {
                    if let Some(at) = self.full(*id).strip_prefix("kotlin.").and_then(|n| KOTLIN.iter().position(|k| *k == n)) {
                        return Ty::Prim(PRIMS[at]);
                    }
                }
                Ty::Obj(self.twin(*id, kotlin), args.clone())
            }
            _ => ty.clone(),
        }
    }

    fn boxed(&self, u: u32, ty: &Ty) -> Ty {
        match ty {
            Ty::Prim(name) => {
                let at = PRIMS.iter().position(|p| p == name).unwrap_or(3);
                self.known(u, &format!("java.lang.{}", BOXES[at]), &[])
            }
            _ => ty.clone(),
        }
    }

    fn unboxed(&self, ty: &Ty) -> Option<&'static str> {
        match ty {
            Ty::Prim(name) => Some(name),
            Ty::Obj(id, _) => {
                let full = self.full(*id);
                let java = full.strip_prefix("java.lang.").and_then(|n| BOXES.iter().position(|b| *b == n));
                let kotlin = || full.strip_prefix("kotlin.").and_then(|n| KOTLIN.iter().position(|b| *b == n));
                java.or_else(kotlin).map(|i| PRIMS[i])
            }
            _ => None,
        }
    }

    fn line(&self, id: Id, kotlin: bool) -> Rc<Line> {
        let id = self.twin(id, kotlin);
        if let Some(line) = self.lines.borrow().get(&(id, kotlin)) {
            return line.clone();
        }
        if !self.lining.borrow_mut().insert((id, kotlin)) {
            return Rc::default();
        }
        let vars = self.class(id).vars.iter().cloned().map(Ty::Var).collect();
        let mut line = Line { classes: vec![(id, vars)], ..Line::default() };
        let (mut above, mut later): (Vec<Rc<Line>>, Vec<_>) = (Vec::new(), Vec::new());
        let decl = self.class(id);
        for base in &self.form(id).bases {
            match self.ty(id.unit, base) {
                Ty::Obj(up, args) => {
                    let up = self.twin(up, kotlin);
                    let of = self.line(up, kotlin);
                    let vars = &self.class(up).vars;
                    let moved = of.classes.iter().map(|(c, a)| (*c, a.iter().map(|t| subst(t, vars, &args)).collect::<Args>()));
                    // The class, then the interfaces.
                    if self.class(up).op == Op::Interface { later.extend(moved) } else { line.classes.extend(moved) }
                    above.push(of);
                }
                Ty::LibObj(name) => line.outside.push(name),
                Ty::Fun(..) => {}
                _ => line.unknown = true,
            }
        }
        line.classes.extend(later);
        for of in above {
            line.outside.extend(of.outside.iter().cloned());
            line.unknown |= of.unknown;
        }
        let top = |name: &str| self.at(id.unit, name).map(|t| self.twin(t, kotlin));
        if decl.op == Op::Enum {
            if let Some(up) = top("java.lang.Enum") {
                line.classes.push((up, vec![Ty::Obj(id, none())].into()));
            }
        }
        if decl.op == Op::Record {
            line.classes.extend(top("java.lang.Record").map(|up| (up, none())));
        }
        if let Some(up) = top("java.lang.Object") {
            line.classes.retain(|c| c.0 != up);
            line.classes.push((up, none()));
        }
        let mut seen = HashSet::new();
        line.classes.retain(|c| seen.insert(c.0));
        self.lining.borrow_mut().remove(&(id, kotlin));
        let line = Rc::new(line);
        // While others are being read, their bases are missing here.
        if self.lining.borrow().is_empty() {
            self.lines.borrow_mut().insert((id, kotlin), line.clone());
        }
        line
    }

    /// The arguments of `owner`, seen from an object.
    fn view(&self, of: &Ty, owner: Id) -> Option<Args> {
        let Ty::Obj(id, args) = of else { return None };
        let owner = self.key(owner);
        if self.key(*id) == owner {
            return Some(args.clone());
        }
        [self.kotlin(id.unit), !self.kotlin(id.unit)].into_iter().find_map(|kotlin| {
            let twin = self.twin(*id, kotlin);
            let vars = &self.class(twin).vars;
            let line = self.line(twin, kotlin);
            let found = line.classes.iter().find(|(c, _)| self.key(*c) == owner)?;
            Some(found.1.iter().map(|t| subst(t, vars, args)).collect())
        })
    }

    /// What a type parameter is known to be.
    fn bound(&self, u: u32, var: &Name) -> Ty {
        match self.w.bounds.get(var).map(Vec::as_slice) {
            Some([(u, one)]) => self.ty(*u, one),
            Some(many) if !many.is_empty() => Ty::And(many.iter().map(|(u, t)| self.ty(*u, t)).collect()),
            _ => self.known(u, "java.lang.Object", &[]),
        }
    }

    // ----------------------------------------------------------- conversions

    fn converts(&self, u: u32, from: &Ty, to: &Ty) -> Ok {
        match (from, to) {
            (Ty::No(_), _) | (_, Ty::No(_)) => Ok::Maybe,
            (Ty::Never, _) => Ok::Yes,
            (Ty::Null, Ty::Prim(_)) => Ok::No,
            (Ty::Null, _) => Ok::Yes,
            (Ty::Prim(a), Ty::Prim(b)) => {
                let rank = |p: &str| PRIMS.iter().position(|x| *x == p).unwrap_or(0);
                let (a, b) = (rank(a), rank(b));
                match a == b || a < 7 && b < 7 && a < b && !(b == 2 && a < 2) && !(a == 2 && b < 3) {
                    true => Ok::Yes,
                    false => Ok::No,
                }
            }
            (Ty::Prim(_), Ty::Obj(..)) => match (self.unboxed(to), self.unboxed(from)) {
                (Some(a), Some(b)) => if a == b { Ok::Loose } else { Ok::No },
                _ => self.converts(u, &self.boxed(u, from), to).min(Ok::Loose),
            },
            (Ty::Obj(..), Ty::Prim(_)) => match self.unboxed(from) {
                Some(prim) => self.converts(u, &Ty::Prim(prim), to).min(Ok::Loose),
                None => Ok::No,
            },
            (_, Ty::Var(var)) => match from {
                Ty::Var(own) if own == var => Ok::Yes,
                _ => match self.converts(u, &self.boxed(u, from), &self.bound(u, var)) {
                    Ok::No => Ok::No,
                    _ => Ok::Maybe,
                },
            },
            (Ty::Var(var), _) => self.converts(u, &self.bound(u, var), to),
            (Ty::And(parts), _) => parts.iter().map(|p| self.converts(u, p, to)).max().unwrap_or(Ok::Maybe),
            (_, Ty::And(parts)) => parts.iter().map(|p| self.converts(u, from, p)).min().unwrap_or(Ok::Maybe),
            (Ty::Lambda(f), _) => self.lambda_fits(u, *f, to),
            (Ty::Ref(of, name), _) => match self.interface(u, to) {
                Some((wants, ..)) if self.kotlin(u) => self.counts(u, of, name, wants.len()),
                Some(_) => Ok::Yes,
                None => if self.top(to) && self.kotlin(u) { Ok::Loose } else if self.solid(to) { Ok::No } else { Ok::Maybe },
            },
            (Ty::Fun(params, _, _), _) => match self.interface(u, to) {
                Some((wants, ..)) => if wants.len() == params.len() { Ok::Yes } else { Ok::No },
                None if self.top(to) => Ok::Loose,
                None => if matches!(to, Ty::LibObj(_)) { Ok::Maybe } else { Ok::No },
            },
            (Ty::Array(a), Ty::Array(b)) => match (&**a, &**b) {
                (Ty::Prim(x), Ty::Prim(y)) => if x == y { Ok::Yes } else { Ok::No },
                (Ty::Prim(_), _) | (_, Ty::Prim(_)) => if self.unboxed(a).is_some() && self.unboxed(a) == self.unboxed(b) && self.kotlin(u) { Ok::Yes } else if vague(a) || vague(b) { Ok::Maybe } else { Ok::No },
                (a, b) => self.converts(u, a, b),
            },
            (Ty::Array(_), _) => if self.top(to) { Ok::Yes } else if matches!(to, Ty::LibObj(_)) { Ok::Maybe } else { Ok::No },
            (Ty::Obj(..), Ty::Array(_)) => Ok::No,
            (Ty::Obj(id, _), Ty::Obj(..)) => {
                if self.top(to) {
                    return Ok::Yes;
                }
                let Ty::Obj(want, wants) = to else { return Ok::No };
                match self.view(from, *want) {
                    Some(have) => {
                        // `List<A>` is no `List<B>`, unless one of them is not known.
                        let off = have.iter().zip(wants.iter()).any(|(h, w)| self.apart(u, h, w));
                        if off { Ok::No } else { Ok::Yes }
                    }
                    None => {
                        let line = self.line(*id, self.kotlin(id.unit));
                        if line.unknown || !line.outside.is_empty() && self.unit(want.unit).library { Ok::Maybe } else { Ok::No }
                    }
                }
            }
            (Ty::Obj(id, _), Ty::LibObj(_)) => {
                let line = self.line(*id, self.kotlin(id.unit));
                if line.unknown || !line.outside.is_empty() { Ok::Maybe } else { Ok::No }
            }
            (Ty::LibObj(a), Ty::LibObj(b)) => if a == b { Ok::Yes } else { Ok::Maybe },
            (Ty::LibObj(_), _) => if self.top(to) { Ok::Yes } else if matches!(to, Ty::Prim(_) | Ty::Array(_)) || self.closed(to) { Ok::No } else { Ok::Maybe },
            (Ty::Void, Ty::Obj(..)) if self.top(to) => Ok::Loose,
            _ => if from == to { Ok::Yes } else { Ok::No },
        }
    }

    /// Two types that cannot be the same argument of a class.
    fn apart(&self, u: u32, a: &Ty, b: &Ty) -> bool {
        match (a, b) {
            (Ty::Obj(..), Ty::Obj(..)) => self.converts(u, a, b) == Ok::No && self.converts(u, b, a) == Ok::No,
            (Ty::Array(_), Ty::Obj(..)) => !self.top(b),
            (Ty::Obj(..), Ty::Array(_)) => !self.top(a),
            _ => false,
        }
    }

    /// `Object`, `Any`
    fn top(&self, ty: &Ty) -> bool {
        matches!(ty, Ty::Obj(id, _) if matches!(self.full(*id), "java.lang.Object" | "kotlin.Any"))
    }

    /// Nothing outside the language is one: `String`, `Integer`.
    fn closed(&self, ty: &Ty) -> bool {
        self.unboxed(ty).is_some() || matches!(ty, Ty::Obj(id, _) if matches!(self.full(*id), "java.lang.String" | "kotlin.String" | "java.lang.Class"))
    }

    fn solid(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Obj(id, _) => {
                let line = self.line(*id, self.kotlin(id.unit));
                !line.unknown && line.outside.is_empty()
            }
            Ty::Prim(_) | Ty::Array(_) | Ty::Void => true,
            _ => false,
        }
    }

    /// Parameters and result of a function type, or of the only method that an
    /// interface leaves open; `true` when the first parameter is the receiver.
    fn interface(&self, u: u32, ty: &Ty) -> Option<(Vec<Ty>, Ty, bool)> {
        match ty {
            Ty::Fun(params, ret, receiver) => Some((params.to_vec(), (**ret).clone(), *receiver)),
            Ty::Obj(id, args) if self.class(*id).op == Op::Interface => {
                let line = self.line(*id, self.kotlin(id.unit));
                let mut open: Option<(Id, Args)> = None;
                let object = self.at(u, "java.lang.Object").and_then(|o| self.w.methods.get(&o));
                let mut closed: Vec<(&Name, usize)> = Vec::new();
                for (class, own) in &line.classes {
                    let methods = self.w.methods.get(class).into_iter().flatten();
                    let mut methods: Vec<Id> = methods.flat_map(|(_, ids)| ids.iter().copied()).collect();
                    methods.sort_unstable();
                    for m in methods {
                        let (decl, count) = (self.decl(m), self.func(m).params.len());
                        if decl.flags & flag::STATIC != 0 || closed.contains(&(&decl.name, count)) {
                            continue;
                        }
                        if decl.flags & flag::DECLARATION == 0 {
                            closed.push((&decl.name, count));
                            continue;
                        }
                        let of_object = object.and_then(|o| o.get(&decl.name)).is_some_and(|ids| ids.iter().any(|i| self.func(*i).params.len() == count));
                        if of_object {
                            continue;
                        }
                        if open.is_some() {
                            return None;
                        }
                        closed.push((&decl.name, count));
                        open = Some((m, own.clone()));
                    }
                }
                let (m, own) = open?;
                let class = match self.decl(m).owner {
                    Owner::Class(c) => Id { unit: m.unit, item: c },
                    _ => return None,
                };
                let (vars, own) = (&self.class(class).vars, own.iter().map(|t| subst(t, &self.class(*id).vars, args)).collect::<Vec<_>>());
                let params = self.signature(m).iter().map(|t| subst(t, vars, &own)).collect();
                Some((params, subst(&self.returned(m), vars, &own), false))
            }
            _ => None,
        }
    }

    fn lambda_fits(&self, u: u32, f: Id, to: &Ty) -> Ok {
        let Some((params, ret, receiver)) = self.interface(u, to) else {
            return if self.top(to) && self.kotlin(u) { Ok::Loose } else if self.solid(to) { Ok::No } else { Ok::Maybe };
        };
        let (count, wants) = (self.func(f).params.len(), params.len() - usize::from(receiver).min(params.len()));
        if self.kotlin(u) {
            // Without names it takes one value, or none.
            let decl = self.decl(f);
            let bare = count == 0 || count == 1 && decl.params.first().is_some_and(|p| &*p.name == "it");
            return if count == wants || bare && wants <= 1 { Ok::Yes } else { Ok::No };
        }
        if count != wants {
            return Ok::No;
        }
        let gives = &self.func(f).gives;
        let value = gives.iter().any(|g| *g != Ex::Lit(Op::Void));
        let expression = value && !self.unit(f.unit).functions[f.item as usize].annotated && self.short(f);
        match (ret == Ty::Void, value) {
            // `x -> f(x)` may give nothing, `x -> x + 1` may not.
            (true, true) => if expression && gives.iter().all(|g| matches!(g, Ex::Site(_) | Ex::Var(_) | Ex::Member(..))) { Ok::Yes } else { Ok::No },
            (false, false) if gives.iter().any(|g| *g == Ex::Lit(Op::Void)) || gives.is_empty() && !self.throws(f) => Ok::No,
            _ => Ok::Yes,
        }
    }

    /// `x -> e`, without braces.
    fn short(&self, f: Id) -> bool {
        self.func(f).gives.len() == 1
    }

    /// A body that gives nothing back may only throw.
    fn throws(&self, _: Id) -> bool {
        false
    }

    // ------------------------------------------------------------- functions

    /// The types of the parameters, that of the receiver left out.
    fn signature(&self, id: Id) -> Vec<Ty> {
        let file = self.file(id.unit);
        self.func(id).params.iter().map(|p| self.ty(id.unit, &file.vars[*p as usize].ty)).collect()
    }

    fn returned(&self, id: Id) -> Ty {
        let (func, decl) = (self.func(id), self.decl(id));
        if func.ret != Type::No {
            return self.ty(id.unit, &func.ret);
        }
        if decl.flags & flag::DECLARATION != 0 || func.gives.is_empty() {
            return if decl.flags & flag::LAMBDA != 0 { Ty::Void } else { no() };
        }
        self.once(&self.returns, id, no(), || self.common(func.gives.iter().map(|g| self.value(id.unit, g)).collect()))
    }

    /// One type for several values.
    fn common(&self, parts: Vec<Ty>) -> Ty {
        let mut out: Option<Ty> = None;
        for part in parts {
            out = Some(match (out, part) {
                (None | Some(Ty::Never | Ty::Null), part) => part,
                (Some(have), Ty::Never | Ty::Null) => have,
                (Some(have), part) if have == part => have,
                (Some(have), part) => {
                    let u = 0;
                    if vague(&have) && !vague(&part) || self.above(u, &part, &have) { part } else { have }
                }
            });
        }
        out.unwrap_or_else(no)
    }

    /// Is every `b` an `a`?
    fn above(&self, _: u32, a: &Ty, b: &Ty) -> bool {
        match (a, b) {
            (Ty::Obj(id, _), Ty::Obj(..)) => self.top(a) || self.view(b, *id).is_some(),
            (Ty::Prim(_), Ty::Prim(_)) => self.converts(0, b, a) == Ok::Yes,
            _ => false,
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
                None => match &var.value {
                    Ex::No => Ty::No(Why::Parameter),
                    value => match self.value(u, value) {
                        Ty::Null => no(),
                        ty => ty,
                    },
                },
            }
        })
    }

    /// Parameter `i` of lambda `f`: what its place says.
    fn taken(&self, u: u32, f: u32, i: u16) -> Ty {
        let id = Id { unit: u, item: f };
        let want = self.place(u, f);
        let Some((params, _, receiver)) = self.interface(u, &want) else {
            return Ty::No(if matches!(want, Ty::LibObj(_) | Ty::No(Why::LibraryResult)) { Why::LibraryResult } else { Why::Parameter });
        };
        let at = i as usize + usize::from(receiver);
        // `it` of the lambda around, when this one takes nothing.
        if at >= params.len() && &*self.decl(id).params[i as usize].name == "it" {
            let mut up = self.decl(id).outer;
            while let Some(o) = up {
                let outer = Id { unit: u, item: o };
                let own = self.decl(outer).params.iter().position(|p| &*p.name == "it");
                if let Some(at) = own {
                    return self.var(u, self.func(outer).params[at]);
                }
                up = self.decl(outer).outer;
            }
        }
        params.get(at).cloned().unwrap_or(Ty::No(Why::Parameter))
    }

    /// The type that the place of lambda `f` asks for.
    fn place(&self, u: u32, f: u32) -> Ty {
        let func = &self.file(u).functions[f as usize];
        match func.passed {
            Some((site, arg)) => self.asks(u, site, arg),
            None => self.ty(u, &func.wanted),
        }
    }

    fn value(&self, u: u32, ex: &Ex) -> Ty {
        let depth = self.depth.get();
        if depth >= MAX_DEPTH || self.fuel.get() == 0 {
            self.cut.set(0);
            return Ty::No(Why::Deep);
        }
        self.fuel.set(self.fuel.get() - 1);
        self.depth.set(depth + 1);
        let out = self.evaluate(u, ex);
        self.depth.set(depth);
        out
    }

    fn literal(&self, u: u32, op: Op) -> Ty {
        let (kotlin, plain) = (self.kotlin(u), |p| Ty::Prim(p));
        let ty = match op {
            Op::Int => plain("int"),
            Op::Float => plain("double"),
            Op::Bool => plain("boolean"),
            Op::Char => plain("char"),
            Op::Str => return self.known(u, if kotlin { "kotlin.String" } else { "java.lang.String" }, &[]),
            Op::Null => return Ty::Null,
            Op::Void => return Ty::Void,
            _ => return no(),
        };
        self.seen(u, &ty)
    }

    fn evaluate(&self, u: u32, ex: &Ex) -> Ty {
        match ex {
            Ex::No => no(),
            Ex::Never => Ty::Never,
            Ex::Lit(op) => self.literal(u, *op),
            Ex::Plain(name) => self.seen(u, &Ty::Prim(prim(name).unwrap_or("int"))),
            Ex::Name(scope, name) => self.name(u, *scope, name),
            Ex::This(scope, label) => self.this(u, *scope, label.as_ref()),
            Ex::Super(scope, label) => {
                if let Some(label) = label {
                    if let Some(Ty::Class(id)) = self.type_named(u, *scope, label) {
                        return self.object(id, vec![]);
                    }
                }
                self.super_of(u, *scope)
            }
            Ex::Var(v) => self.var(u, *v),
            Ex::Member(of, name) => {
                let of = self.value(u, of);
                self.member(u, &of, name)
            }
            Ex::Ref(of, name) => {
                let of = if **of == Ex::No { Ty::Package("".into()) } else { self.value(u, of) };
                Ty::Ref(of.into(), name.clone())
            }
            Ex::Site(site) => self.site(u, *site),
            Ex::Made(ty) => self.ty(u, ty),
            Ex::Static(ty) => match self.ty(u, ty) {
                Ty::Obj(id, _) => Ty::Class(id),
                Ty::LibObj(name) => Ty::Lib(name),
                other => other,
            },
            Ex::Class(of, kotlin) => {
                let of = match self.value(u, of) {
                    Ty::Class(id) => self.object(id, vec![]),
                    Ty::Lib(name) => Ty::LibObj(name),
                    other => other,
                };
                self.known(u, if *kotlin { "kotlin.reflect.KClass" } else { "java.lang.Class" }, &[self.boxed(u, &of)])
            }
            Ex::Index(of, at) => match self.value(u, of) {
                Ty::Array(of) => (*of).clone(),
                of if self.kotlin(u) => {
                    let args: Vec<Ty> = at.iter().map(|a| self.value(u, a)).collect();
                    self.called(u, &of, "get", &args)
                }
                _ => no(),
            },
            Ex::Elem(of) => {
                let of = self.value(u, of);
                self.element(u, &of)
            }
            Ex::Part(of, i) => {
                let of = self.value(u, of);
                self.part(u, &of, *i as usize)
            }
            Ex::Either(parts) => self.common(parts.iter().map(|p| self.value(u, p)).collect()),
            Ex::Binary(op, a, b) => {
                let (a, b) = (self.value(u, a), self.value(u, b));
                self.operation(u, *op, a, b)
            }
            Ex::Lambda(f) => Ty::Lambda(Id { unit: u, item: *f }),
            Ex::Held(of) => {
                let of = self.value(u, of);
                match self.view_named(u, &of, "kotlin.Lazy") {
                    Some(args) => args.first().cloned().unwrap_or_else(no),
                    None => match self.called(u, &of, "getValue", &[no(), no()]) {
                        Ty::No(_) if matches!(of, Ty::LibObj(_) | Ty::No(Why::LibraryResult)) => Ty::No(Why::LibraryResult),
                        ty => ty,
                    },
                }
            }
            Ex::Returns(f) => self.returned(Id { unit: u, item: *f }),
            Ex::Narrowed(of, ty) => {
                let (of, ty) = (self.value(u, of), self.ty(u, ty));
                match (&of, &ty) {
                    (_, Ty::No(_)) => of,
                    (Ty::Obj(..), Ty::Obj(id, _)) if self.view(&of, *id).is_none() && !self.above(u, &of, &ty) => Ty::And(vec![ty, of].into()),
                    // `is List<*>`: the arguments are those it had.
                    (Ty::Obj(a, _), Ty::Obj(b, _)) if self.key(*a) == self.key(*b) => of,
                    _ => ty,
                }
            }
            Ex::List(parts) => {
                let of = self.common(parts.iter().map(|p| self.value(u, p)).collect());
                Ty::Array(of.into())
            }
        }
    }

    fn view_named(&self, u: u32, of: &Ty, full: &str) -> Option<Args> {
        self.view(of, self.at(u, full)?)
    }

    fn element(&self, u: u32, of: &Ty) -> Ty {
        match of {
            Ty::Array(of) => (**of).clone(),
            Ty::Var(var) => self.element(u, &self.bound(u, var)),
            Ty::And(parts) => parts.iter().map(|p| self.element(u, p)).find(|t| !vague(t)).unwrap_or_else(no),
            Ty::LibObj(_) | Ty::No(Why::LibraryResult) => Ty::No(Why::LibraryResult),
            Ty::Obj(..) => {
                if let Some(args) = self.view_named(u, of, "java.lang.Iterable") {
                    return args.first().cloned().unwrap_or_else(no);
                }
                if !self.kotlin(u) {
                    return no();
                }
                if let Some(args) = self.view_named(u, of, "java.util.Map") {
                    return self.known(u, "kotlin.collections.Map.Entry", &args);
                }
                if let Some(args) = self.view_named(u, of, "kotlin.sequences.Sequence") {
                    return args.first().cloned().unwrap_or_else(no);
                }
                if self.view_named(u, of, "kotlin.CharSequence").is_some() {
                    return self.known(u, "kotlin.Char", &[]);
                }
                let iterator = self.called(u, of, "iterator", &[]);
                match self.view_named(u, &iterator, "java.util.Iterator") {
                    Some(args) => args.first().cloned().unwrap_or_else(no),
                    None => self.called(u, &iterator, "next", &[]),
                }
            }
            _ => no(),
        }
    }

    /// Component `i` of `val (a, b) = x`, of `Point(a, b)`.
    fn part(&self, u: u32, of: &Ty, i: usize) -> Ty {
        if let Ty::Obj(id, args) = of {
            if let Some(var) = self.form(*id).parts.get(i) {
                let ty = self.var(id.unit, *var);
                return subst(&ty, &self.class(*id).vars, args);
            }
            if let Some(args) = self.view_named(u, of, "java.util.Map.Entry") {
                return args.get(i).cloned().unwrap_or_else(no);
            }
            if let Some(args) = self.view_named(u, of, "java.util.List") {
                return args.first().cloned().unwrap_or_else(no);
            }
        }
        if let Ty::Array(of) = of {
            return (**of).clone();
        }
        self.called(u, of, &format!("component{}", i + 1), &[])
    }

    fn operation(&self, u: u32, op: Op, a: Ty, b: Ty) -> Ty {
        let string = |t: &Ty| matches!(t, Ty::Obj(id, _) if matches!(self.full(*id), "java.lang.String" | "kotlin.String"));
        if op == Op::Add && (string(&a) || string(&b) && !self.kotlin(u)) {
            return self.literal(u, Op::Str);
        }
        if op == Op::None {
            let range = match self.unboxed(&a) {
                Some("char") => "kotlin.ranges.CharRange",
                Some("long") => "kotlin.ranges.LongRange",
                Some(_) => "kotlin.ranges.IntRange",
                None => return self.known(u, "kotlin.ranges.ClosedRange", &[a]),
            };
            return self.known(u, range, &[]);
        }
        if let (Some(x), Some(y)) = (self.unboxed(&a), self.unboxed(&b)) {
            let rank = |p: &str| PRIMS.iter().position(|x| *x == p).unwrap_or(0).max(3);
            let shift = matches!(op, Op::Shl | Op::Shr | Op::UShr);
            let at = if shift { rank(x) } else { rank(x).max(rank(y)) };
            // `'a' + 1` is a `Char` in Kotlin.
            if self.kotlin(u) && x == "char" {
                return if y == "char" { self.literal(u, Op::Int) } else { a };
            }
            return self.seen(u, &Ty::Prim(PRIMS[at]));
        }
        if self.kotlin(u) {
            let name = match op {
                Op::Add => "plus",
                Op::Sub => "minus",
                Op::Mul => "times",
                Op::Div => "div",
                Op::Mod => "rem",
                _ => return a,
            };
            return match self.called(u, &a, name, &[b]) {
                Ty::No(_) => a,
                ty => ty,
            };
        }
        a
    }

    /// The object at `scope`: that of the class around, or the receiver of a function.
    fn this(&self, u: u32, scope: u32, label: Option<&Name>) -> Ty {
        for (ty, scope) in self.receivers(u, scope) {
            let Some(label) = label else { return ty };
            let named = match &self.file(u).scopes[scope as usize].place {
                Place::Class(c) => self.unit(u).classes[*c as usize].name == *label,
                Place::Function(f) => {
                    let func = &self.file(u).functions[*f as usize];
                    let by = |(site, _): (u32, u16)| match &self.file(u).calls[site as usize].callee {
                        Callee::Name(_, n) | Callee::Member(_, n) => n == label,
                        _ => false,
                    };
                    self.unit(u).functions[*f as usize].name == *label || func.passed.is_some_and(by)
                }
                Place::File => false,
            };
            if named {
                return ty;
            }
        }
        no()
    }

    /// Every object in reach without a name, the nearest first, with its scope.
    fn receivers(&self, u: u32, scope: u32) -> Vec<(Ty, u32)> {
        let (file, mut out, mut at) = (self.file(u), Vec::new(), scope);
        let mut fixed = false;
        while let Some(s) = file.scopes.get(at as usize) {
            match s.place {
                Place::Class(c) => {
                    let id = Id { unit: u, item: c };
                    if !fixed {
                        out.push((self.inside(id), at));
                    } else if self.kotlin(u) {
                        // What its companion holds is still there.
                        out.push((Ty::Class(id), at));
                    }
                    if self.kotlin(u) {
                        if let (false, Some(c)) = (fixed, self.form(id).companion) {
                            out.push((self.inside(Id { unit: u, item: c }), at));
                        }
                        fixed |= s.fixed;
                    }
                }
                Place::Function(f) if self.kotlin(u) => {
                    let func = &file.functions[f as usize];
                    if let Some(ty) = &func.receiver {
                        out.push((self.ty(u, ty), at));
                    } else if self.unit(u).functions[f as usize].flags & flag::LAMBDA != 0 {
                        match self.place(u, f) {
                            Ty::Fun(params, _, true) => out.extend(params.first().map(|p| (p.clone(), at))),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
            at = s.up;
        }
        out
    }

    fn super_of(&self, u: u32, scope: u32) -> Ty {
        let mut at = scope;
        while let Some(s) = self.file(u).scopes.get(at as usize) {
            if let Place::Class(c) = s.place {
                return self.base(Id { unit: u, item: c });
            }
            at = s.up;
        }
        no()
    }

    /// The class above, an interface when there is no other.
    fn base(&self, id: Id) -> Ty {
        let bases: Vec<Ty> = self.form(id).bases.iter().map(|b| self.ty(id.unit, b)).collect();
        let class = bases.iter().find(|b| !matches!(b, Ty::Obj(id, _) if self.class(*id).op == Op::Interface));
        match class {
            Some(class) => class.clone(),
            None if bases.len() == 1 => bases[0].clone(),
            None if bases.is_empty() => self.known(id.unit, "java.lang.Object", &[]),
            None => Ty::And(bases.into()),
        }
    }

    /// A name that no variable of a function has.
    fn name(&self, u: u32, scope: u32, name: &Name) -> Ty {
        let file = self.file(u);
        for (of, _) in self.receivers(u, scope) {
            if let Some(ty) = self.held(u, &of, name) {
                return ty;
            }
        }
        // A static member of the classes around, in Java, needs no object.
        for import in file.imports.iter().filter(|i| !i.star && i.name == *name) {
            if let Some(ty) = self.imported(u, &import.path) {
                return ty;
            }
        }
        if let Some(ty) = self.type_named(u, scope, name).filter(|t| matches!(t, Ty::Class(_) | Ty::Facade(_))) {
            return ty;
        }
        if let Some(ty) = self.top_value(u, &file.package, name) {
            return ty;
        }
        for import in file.imports.iter().filter(|i| i.star) {
            if let Some(ty) = self.imported(u, &join(&import.path, name)) {
                return ty;
            }
        }
        if let Some(import) = file.imports.iter().find(|i| !i.star && i.name == *name) {
            return Ty::Lib(import.path.clone());
        }
        if self.w.packages.contains(name) || ROOTS.contains(&&**name) {
            return Ty::Package(name.clone());
        }
        match self.type_named(u, scope, name) {
            Some(ty) => ty,
            None => Ty::No(Why::Name),
        }
    }

    fn top_value(&self, u: u32, package: &str, name: &str) -> Option<Ty> {
        let all = self.w.values.get(&(package.into(), name.into()))?;
        let from = &*self.unit(u).path;
        let best = all.iter().max_by_key(|(v, _)| (shared(&self.unit(*v).path, from), std::cmp::Reverse(*v)))?;
        Some(self.var(best.0, best.1))
    }

    /// `import a.B.c`, `import a.c`: a field, a constant, a property.
    fn imported(&self, u: u32, path: &str) -> Option<Ty> {
        let (up, name) = path.rsplit_once('.')?;
        if let Some(ty) = self.top_value(u, up, name) {
            return Some(ty);
        }
        match self.path(u, up)? {
            of @ Ty::Class(_) => self.held(u, &of, &name.into()),
            _ => None,
        }
    }

    /// The field or property `name` of an object or of a class.
    fn held(&self, u: u32, of: &Ty, name: &Name) -> Option<Ty> {
        match of {
            Ty::Obj(id, args) => {
                let own = self.twin(*id, self.kotlin(u));
                let line = self.line(own, self.kotlin(u));
                line.classes.iter().find_map(|(class, view)| {
                    let var = *self.w.fields.get(class)?.get(name)?;
                    let view: Vec<Ty> = view.iter().map(|t| subst(t, &self.class(own).vars, args)).collect();
                    Some(subst(&self.var(class.unit, var), &self.class(*class).vars, &view))
                })
            }
            Ty::Class(id) => {
                let form = self.form(*id);
                if form.alias != Type::No {
                    return match self.instance(u, *id, vec![]) {
                        Ty::Obj(id, _) => self.held(u, &Ty::Class(id), name),
                        _ => None,
                    };
                }
                let companion = form.companion.map(|c| Id { unit: id.unit, item: c });
                let object = |id: Id| self.held(u, &self.inside(id), name);
                match companion {
                    Some(c) if &*self.class(c).name == &**name => Some(self.inside(c)),
                    // Constants of an `enum` are of the class itself.
                    Some(c) => object(c).or_else(|| object(*id)),
                    None => object(*id),
                }
            }
            Ty::Var(var) => match self.bound(u, var) {
                Ty::Var(_) => None,
                bound => self.held(u, &bound, name),
            },
            Ty::And(parts) => parts.iter().find_map(|p| self.held(u, p, name)),
            _ => None,
        }
    }

    /// `a.b`
    fn member(&self, u: u32, of: &Ty, name: &Name) -> Ty {
        let of = &self.seen(u, of);
        if let Some(ty) = self.held(u, of, name) {
            return ty;
        }
        match of {
            Ty::Array(_) if matches!(&**name, "length" | "size") => return self.literal(u, Op::Int),
            Ty::Class(id) => {
                if let Some(inner) = self.inner(*id, name) {
                    return Ty::Class(inner);
                }
                if self.form(*id).single || self.form(*id).companion.is_some() {
                    return self.member(u, &self.inside(self.form(*id).companion.map_or(*id, |c| Id { unit: id.unit, item: c })), name);
                }
            }
            Ty::Package(package) => {
                let full = join(package, name);
                return match self.type_at(u, &full) {
                    Some(ty) => ty,
                    None => match self.w.facades.get(&full) {
                        Some(facade) => Ty::Facade(*facade),
                        None if name.starts_with(char::is_uppercase) => Ty::Lib(full),
                        None => self.top_value(u, package, name).unwrap_or(Ty::Package(full)),
                    },
                };
            }
            Ty::Facade(unit) => return self.top_value(*unit, &self.file(*unit).package, name).unwrap_or_else(no),
            // `R.string.x`, a constant, a nested class.
            Ty::Lib(path) => return Ty::Lib(join(path, name)),
            Ty::LibObj(_) | Ty::No(Why::LibraryResult) => return Ty::No(Why::LibraryResult),
            Ty::No(why) => return Ty::No(*why),
            _ => {}
        }
        if self.kotlin(u) {
            // `view.text` is `view.getText()`.
            let mut letters = name.chars();
            let tail: String = letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default();
            for getter in [format!("get{tail}"), name.to_string()] {
                let by_name = *getter == **name && !name.starts_with("is");
                if by_name {
                    continue;
                }
                match self.called(u, of, &getter, &[]) {
                    Ty::No(_) => {}
                    ty => return ty,
                }
            }
            if let Some(ty) = self.extended(u, of, name) {
                return ty;
            }
        }
        Ty::No(Why::Member)
    }

    /// `val A.x get() = …`
    fn extended(&self, u: u32, of: &Ty, name: &Name) -> Option<Ty> {
        for getter in self.spaces(u, name).iter().filter_map(|key| self.w.getters.get(key)).flatten() {
            let func = self.func(*getter);
            let on = self.ty(getter.unit, func.receiver.as_ref()?);
            let vars = &self.decl(*getter).vars;
            let mut found = vec![None; vars.len()];
            self.unify(u, &on, of, vars, &mut found);
            let values: Vec<Ty> = found.into_iter().map(|v| v.unwrap_or_else(no)).collect();
            if self.converts(u, of, &subst(&on, vars, &values)) >= Ok::Maybe {
                return Some(subst(&self.returned(*getter), vars, &values));
            }
        }
        None
    }

    /// The packages where a top-level `name` may be, in order, with its own name there.
    fn spaces(&self, u: u32, name: &Name) -> Vec<(Name, Name)> {
        let file = self.file(u);
        let single = file.imports.iter().filter(|i| !i.star && i.name == *name);
        let mut out: Vec<(Name, Name)> = single.filter_map(|i| i.path.rsplit_once('.')).map(|(p, n)| (p.into(), n.into())).collect();
        out.push((file.package.clone(), name.clone()));
        out.extend(file.imports.iter().filter(|i| i.star).map(|i| (i.path.clone(), name.clone())));
        if self.kotlin(u) {
            out.extend(DEFAULTS.iter().map(|p| ((*p).into(), name.clone())));
        }
        out
    }

    // ----------------------------------------------------------------- calls

    /// The methods `name` of an object or of a class, nearest first; those that
    /// another one replaces are left out.
    fn methods(&self, u: u32, of: &Ty, name: &str) -> Vec<Id> {
        let (id, args) = match of {
            Ty::Obj(id, args) => (*id, args.clone()),
            Ty::Class(id) => (*id, none()),
            _ => return Vec::new(),
        };
        let kotlin = self.kotlin(u);
        let line = self.line(id, kotlin);
        let own = self.twin(id, kotlin);
        // With the class it stands in: two of the same class never replace each other.
        let mut out: Vec<(Id, Id, Vec<Ty>)> = Vec::new();
        for (class, view) in &line.classes {
            let Some(ids) = self.w.methods.get(class).and_then(|m| m.get(name)) else { continue };
            let view: Vec<Ty> = view.iter().map(|t| subst(t, &self.class(own).vars, &args)).collect();
            for m in ids {
                let sign: Vec<Ty> = self.signature(*m).iter().map(|t| subst(t, &self.class(*class).vars, &view)).collect();
                let hides = |(over, at, with): &(Id, Id, Vec<Ty>)| {
                    at != class && self.func(*over).receiver.is_some() == self.func(*m).receiver.is_some() && with.len() == sign.len() && with.iter().zip(&sign).all(|(a, b)| self.alike(a, b))
                };
                if !out.iter().any(hides) {
                    out.push((*m, *class, sign));
                }
            }
        }
        // One that this file may not call is no overload for it.
        let closed = |(m, class, _): &(Id, Id, Vec<Ty>)| self.decl(*m).flags & super::PROTECTED != 0 && !self.below(u, *class);
        let shut: Vec<bool> = out.iter().map(closed).collect();
        let all = shut.iter().all(|s| *s);
        out.into_iter().zip(shut).filter(|(_, shut)| all || !shut).map(|(o, _)| o.0).collect()
    }

    /// Is a class of this file below `class`?
    fn below(&self, u: u32, class: Id) -> bool {
        (0..self.units[u as usize].classes.len() as u32).any(|item| self.line(Id { unit: u, item }, self.kotlin(u)).classes.iter().any(|(c, _)| *c == class))
    }

    /// The same once their arguments are forgotten: one method replaces the other.
    fn alike(&self, a: &Ty, b: &Ty) -> bool {
        match (a, b) {
            (Ty::Obj(a, _), Ty::Obj(b, _)) => self.key(*a) == self.key(*b),
            (Ty::Array(a), Ty::Array(b)) => self.alike(a, b),
            (Ty::Prim(a), Ty::Prim(b)) => a == b,
            (Ty::Prim(_), Ty::Obj(..)) | (Ty::Obj(..), Ty::Prim(_)) => self.unboxed(a) == self.unboxed(b),
            (Ty::LibObj(a), Ty::LibObj(b)) => a == b,
            (Ty::Array(_) | Ty::Prim(_), Ty::Array(_) | Ty::Prim(_)) => false,
            (Ty::Obj(..), Ty::Array(_) | Ty::LibObj(_)) | (Ty::Array(_) | Ty::LibObj(_), Ty::Obj(..)) => false,
            _ => true,
        }
    }

    /// What a method gives, asked for by its name: `x[i]`, `x.y`, `a + b`.
    fn called(&self, u: u32, of: &Ty, name: &str, args: &[Ty]) -> Ty {
        let given: Vec<Given> = args.iter().map(|a| Given { name: None, ty: a.clone(), trailing: false, spread: false }).collect();
        for level in self.levels(u, of, &name.into(), None) {
            let fits = self.fitting(u, &level, &given, &[]);
            if let Some(fit) = fits.first() {
                let found = self.infer(u, fit, &given, None, usize::MAX);
                return subst(&fit.ret, &fit.vars, &found);
            }
        }
        no()
    }

    /// Where `of.name()` may lead, the first that fits having the last word.
    fn levels(&self, u: u32, of: &Ty, name: &Name, scope: Option<u32>) -> Vec<Level> {
        let of = self.seen(u, of);
        let mut out = Vec::new();
        let parts: Vec<Ty> = match &of {
            Ty::And(parts) => parts.iter().map(|p| self.seen(u, p)).collect(),
            Ty::Var(var) => match self.bound(u, var) {
                Ty::And(parts) => parts.to_vec(),
                bound => vec![self.seen(u, &bound)],
            },
            Ty::Array(_) => vec![self.known(u, if self.kotlin(u) { "kotlin.Array" } else { "java.lang.Object" }, &[self.element(u, &of)])],
            _ => vec![of.clone()],
        };
        for part in &parts {
            let mut own = vec![part.clone()];
            if let Ty::Class(id) = part {
                let form = self.form(*id);
                let near = form.companion.map(|c| Id { unit: id.unit, item: c });
                own = near.into_iter().map(|c| self.inside(c)).chain(own).collect();
                if form.single {
                    own = vec![self.inside(*id)];
                }
                if form.alias != Type::No {
                    if let Ty::Obj(id, _) = self.instance(u, *id, vec![]) {
                        own.push(Ty::Class(id));
                    }
                }
            }
            for part in own {
                let ids = self.methods(u, &part, name);
                if !ids.is_empty() {
                    let ids = ids.into_iter().filter(|i| self.func(*i).receiver.is_none()).collect();
                    out.push(Level { ids, receiver: Some(part), extends: false });
                }
            }
        }
        if !self.kotlin(u) {
            return out;
        }
        let object = match &of {
            Ty::Class(id) => match self.form(*id).companion {
                Some(c) => self.inside(Id { unit: id.unit, item: c }),
                None if self.form(*id).single => self.inside(*id),
                None => return out,
            },
            _ => of.clone(),
        };
        // What the classes around add to it, then what the file has in reach.
        for (around, _) in scope.map(|s| self.receivers(u, s)).unwrap_or_default() {
            let ids: Vec<Id> = self.methods(u, &around, name).into_iter().filter(|i| self.func(*i).receiver.is_some()).collect();
            if !ids.is_empty() {
                out.push(Level { ids, receiver: Some(object.clone()), extends: true });
            }
        }
        for ids in self.tops(u, name) {
            let ids: Vec<Id> = ids.into_iter().filter(|i| self.func(*i).receiver.is_some()).collect();
            if !ids.is_empty() {
                out.push(Level { ids, receiver: Some(object.clone()), extends: true });
            }
        }
        out
    }

    /// Functions outside any class, as the imports of `u` give them.
    fn tops(&self, u: u32, name: &Name) -> Vec<Vec<Id>> {
        let mut out = Vec::new();
        for (package, name) in self.spaces(u, name) {
            if let Some(ids) = self.w.tops.get(&(package.clone(), name.clone())) {
                // One per variant of a build: the nearest.
                let from = &*self.unit(u).path;
                let near = ids.iter().map(|i| shared(&self.unit(i.unit).path, from)).max().unwrap_or(0);
                let twice = |i: &Id| {
                    let same = |j: &&Id| {
                        **j != *i && self.unit(j.unit).path.rsplit('/').next() == self.unit(i.unit).path.rsplit('/').next() && shared(&self.unit(j.unit).path, from) > shared(&self.unit(i.unit).path, from)
                    };
                    near > 0 && ids.iter().any(|j| same(&j))
                };
                out.push(ids.iter().copied().filter(|i| !twice(i)).collect());
            } else if let Some(Ty::Class(id)) = self.path(u, &package).filter(|_| self.w.types.contains_key(&package)) {
                // `import a.Object.f`
                let of = if self.form(id).single { self.inside(id) } else { Ty::Class(id) };
                let companion = self.form(id).companion.map(|c| self.inside(Id { unit: id.unit, item: c }));
                let mut ids = self.methods(u, &of, &name);
                ids.extend(companion.into_iter().flat_map(|c| self.methods(u, &c, &name)));
                if !ids.is_empty() {
                    out.push(ids);
                }
            }
        }
        out
    }

    fn given(&self, u: u32, call: &Call, deep: bool) -> Vec<Given> {
        let each = |a: &Arg| Given {
            name: a.name.clone(),
            ty: match &a.value {
                Ex::Site(site) if !deep => self.alone(u, *site),
                value => self.value(u, value),
            },
            trailing: a.trailing,
            spread: a.spread,
        };
        call.args.iter().map(each).collect()
    }

    /// Which parameter takes which argument, or `None` when the count is wrong.
    fn placed(&self, u: u32, id: Id, level: &Level, given: &[Given]) -> Option<Fit> {
        let (decl, func) = (self.decl(id), self.func(id));
        let sign = self.signature(id);
        let own: Vec<&crate::unit::ParamDecl> = decl.params.iter().filter(|p| !p.receiver).collect();
        let count = sign.len();
        let many = own.iter().position(|p| p.variadic);
        let mut at = Vec::with_capacity(given.len());
        let mut next = 0;
        for g in given {
            at.push(match &g.name {
                Some(name) => {
                    let i = own.iter().position(|p| p.name == *name)?;
                    next = i + 1;
                    i
                }
                None if g.trailing => count.checked_sub(1)?,
                None => {
                    let i = next.min(many.unwrap_or(usize::MAX));
                    if i >= count {
                        return None;
                    }
                    next = if many == Some(i) { i } else { i + 1 };
                    i
                }
            });
        }
        let mut omitted = 0;
        for (i, p) in own.iter().enumerate() {
            if !at.contains(&i) {
                if p.default.is_none() && !p.variadic && !self.inherits_default(id, i, count) {
                    return None;
                }
                omitted += 1;
            } else if !p.variadic && at.iter().filter(|a| **a == i).count() > 1 {
                return None;
            }
        }
        let class = match decl.owner {
            Owner::Class(c) => Some(Id { unit: id.unit, item: c }),
            _ => None,
        };
        // The variables of the class, as the object has them.
        let view = class.and_then(|c| self.view(level.receiver.as_ref().filter(|_| !level.extends)?, c));
        let (names, values): (&[Name], Args) = match (class, view) {
            (Some(c), Some(view)) => (&self.class(c).vars, view),
            _ => (&[], none()),
        };
        // An array may go where several values do.
        let whole = |i: usize| {
            many == Some(i) && at.iter().filter(|a| **a == i).count() == 1 && {
                let g = &given[at.iter().position(|a| *a == i).expect("counted")];
                g.spread || !self.kotlin(u) && matches!(g.ty, Ty::Array(_) | Ty::Null) && self.converts(u, &g.ty, &subst(&sign[i], names, &values)) != Ok::No
            }
        };
        let expanded = many.is_some_and(|i| !whole(i));
        let asks = at.iter().map(|i| {
            let ty = subst(&sign[*i], names, &values);
            match ty {
                Ty::Array(of) if many == Some(*i) && expanded => (*of).clone(),
                ty => ty,
            }
        });
        let asks = asks.collect();
        let mut vars = decl.vars.clone();
        let mut ret = subst(&self.returned(id), names, &values);
        if decl.flags & flag::CONSTRUCTOR != 0 {
            if let Some(c) = class {
                vars.extend(self.class(c).vars.iter().cloned());
                ret = self.inside(c);
            }
        }
        let on = func.receiver.as_ref().map(|r| self.ty(id.unit, r));
        Some(Fit { id, asks, vars, ret, expanded, omitted, on, receiver: level.receiver.clone() })
    }

    /// The functions of a level that take `given`, the best alone when one is.
    /// In Kotlin only the first declaration of a method says its default values.
    fn inherits_default(&self, id: Id, at: usize, count: usize) -> bool {
        let Owner::Class(c) = self.decl(id).owner else { return false };
        if !self.kotlin(id.unit) {
            return false;
        }
        let line = self.line(Id { unit: id.unit, item: c }, true);
        let above = line.classes.iter().skip(1).filter_map(|(class, _)| self.w.methods.get(class)?.get(&self.decl(id).name));
        let mut above = above.flatten().map(|m| self.decl(*m).params.iter().filter(|p| !p.receiver));
        above.any(|own| own.clone().count() == count && own.clone().nth(at).is_some_and(|p| p.default.is_some()))
    }

    fn fitting(&self, u: u32, level: &Level, given: &[Given], types: &[Ty]) -> Vec<Fit> {
        let mut fits: Vec<(Fit, Vec<Ok>)> = Vec::new();
        for id in &level.ids {
            let Some(fit) = self.placed(u, *id, level, given) else { continue };
            if !types.is_empty() && !fit.vars.is_empty() && types.len() > fit.vars.len() {
                continue;
            }
            if let (Some(on), Some(receiver)) = (&fit.on, &fit.receiver) {
                if self.takes(u, receiver, on, &fit.vars) == Ok::No {
                    continue;
                }
            }
            let ranks: Vec<Ok> = given.iter().zip(&fit.asks).map(|(g, want)| self.takes(u, &g.ty, want, &fit.vars)).collect();
            if !ranks.contains(&Ok::No) {
                fits.push((fit, ranks));
            }
        }
        // Without boxing if possible, one by one only when nothing else does.
        if !self.kotlin(u) {
            let phase = |(fit, ranks): &(Fit, Vec<Ok>)| if fit.expanded { 2 } else { u8::from(ranks.contains(&Ok::Loose)) };
            let first = fits.iter().filter(|f| !f.1.contains(&Ok::Maybe) || phase(f) == 0).map(phase).min();
            if let Some(first) = first {
                fits.retain(|f| phase(f) <= first);
            }
        }
        self.best(u, fits, given)
    }

    fn takes(&self, u: u32, have: &Ty, want: &Ty, vars: &[Name]) -> Ok {
        match want {
            Ty::Var(name) if vars.contains(name) => {
                if matches!(have, Ty::Void) && !self.kotlin(u) {
                    return Ok::No;
                }
                match self.w.bounds.contains_key(name) {
                    true => {
                        let bound = self.bound(u, name);
                        // `T extends Comparable<T>`
                        let open: Vec<Ty> = vars.iter().map(|_| no()).collect();
                        let ok = self.converts(u, &self.boxed(u, have), &subst(&bound, vars, &open));
                        if matches!(have, Ty::Prim(_)) { ok.min(Ok::Loose) } else { ok }
                    }
                    false => if matches!(have, Ty::Prim(_)) { Ok::Loose } else if vague(have) { Ok::Maybe } else { Ok::Yes },
                }
            }
            _ => {
                let open: Vec<Ty> = vars.iter().map(|_| no()).collect();
                self.converts(u, have, &subst(want, vars, &open))
            }
        }
    }

    /// Of what fits, what asks for the most.
    fn best(&self, u: u32, fits: Vec<(Fit, Vec<Ok>)>, given: &[Given]) -> Vec<Fit> {
        if fits.len() < 2 {
            return fits.into_iter().map(|f| f.0).collect();
        }
        let beats = |a: &(Fit, Vec<Ok>), b: &(Fit, Vec<Ok>)| {
            let (mut better, mut worse) = (false, false);
            for (i, (x, y)) in a.0.asks.iter().zip(&b.0.asks).enumerate() {
                match self.closer(u, x, y, given.get(i).map(|g| &g.ty)) {
                    Some(true) => better = true,
                    Some(false) => worse = true,
                    None => {}
                }
            }
            if let (Some(x), Some(y)) = (&a.0.on, &b.0.on) {
                match self.closer(u, x, y, None) {
                    Some(true) => better = true,
                    Some(false) => worse = true,
                    None => {}
                }
            }
            match (better, worse) {
                (true, false) => true,
                (false, false) => {
                    let tie = |f: &Fit| (f.expanded, f.omitted, !f.vars.is_empty());
                    tie(&a.0) < tie(&b.0)
                }
                _ => false,
            }
        };
        // An argument of which nothing is known could go to any of them.
        let sure = |f: &(Fit, Vec<Ok>)| !f.1.contains(&Ok::Maybe);
        let blind = given.iter().any(|g| matches!(g.ty, Ty::No(_)));
        let top = fits.iter().position(|a| fits.iter().all(|b| std::ptr::eq(a, b) || beats(a, b)));
        if let Some(top) = top.filter(|t| !blind || self.same_but(&fits, given, *t)) {
            return vec![fits[top].0.clone()];
        }
        let certain: Vec<Fit> = fits.iter().filter(|f| sure(f)).map(|f| f.0.clone()).collect();
        if certain.len() == 1 && !blind {
            return certain;
        }
        fits.into_iter().map(|f| f.0).collect()
    }

    /// Do all the fits ask for the same where nothing is known of the argument?
    fn same_but(&self, fits: &[(Fit, Vec<Ok>)], given: &[Given], top: usize) -> bool {
        given.iter().enumerate().filter(|(_, g)| matches!(g.ty, Ty::No(_))).all(|(i, _)| {
            fits.iter().all(|f| match (f.0.asks.get(i), fits[top].0.asks.get(i)) {
                (Some(a), Some(b)) => self.alike(a, b),
                _ => false,
            })
        })
    }

    /// Does `a` ask for more than `b`?
    fn closer(&self, u: u32, a: &Ty, b: &Ty, have: Option<&Ty>) -> Option<bool> {
        if a == b {
            return None;
        }
        if let Some(Ty::Lambda(f)) = have {
            // `Function` before `Consumer` when there is a value.
            let (x, y) = (self.interface(u, a), self.interface(u, b));
            if let (Some(x), Some(y)) = (x, y) {
                let gives = self.func(*f).gives.iter().any(|g| *g != Ex::Lit(Op::Void));
                return match (x.1 == Ty::Void, y.1 == Ty::Void) {
                    (true, false) => Some(!gives),
                    (false, true) => Some(gives),
                    _ => match (&x.1, &y.1) {
                        (Ty::Prim(_), Ty::Prim(_)) => None,
                        (Ty::Prim(_), _) => self.primitive(*f),
                        (_, Ty::Prim(_)) => self.primitive(*f).map(|p| !p),
                        _ => None,
                    },
                };
            }
        }
        match (a, b) {
            (Ty::Var(_), Ty::Var(_)) => return None,
            (Ty::Var(v), _) if !self.w.bounds.contains_key(v) => return Some(false),
            (_, Ty::Var(v)) if !self.w.bounds.contains_key(v) => return Some(true),
            // For `null` and the like, an array or a string before `Object`.
            _ => {}
        }
        match (self.converts(u, a, b) >= Ok::Loose, self.converts(u, b, a) >= Ok::Loose) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            _ => None,
        }
    }

    /// Does the lambda give a primitive: `mapToInt` before `map`, `comparingInt`.
    fn primitive(&self, f: Id) -> Option<bool> {
        match self.returned(f) {
            Ty::Prim(_) => Some(true),
            Ty::No(_) => None,
            _ => Some(false),
        }
    }

    // ------------------------------------------------------------- inference

    fn unify(&self, u: u32, want: &Ty, have: &Ty, vars: &[Name], out: &mut [Option<Ty>]) {
        match (want, have) {
            (_, Ty::No(_) | Ty::Null | Ty::Never) => {}
            (Ty::Var(name), _) => {
                let Some(i) = vars.iter().position(|v| v == name) else { return };
                let have = if self.kotlin(u) { self.seen(u, have) } else { self.boxed(u, have) };
                if matches!(have, Ty::Lambda(_) | Ty::Ref(..)) {
                    return;
                }
                out[i] = Some(match out[i].take() {
                    None => have,
                    Some(known) if vague(&known) && !vague(&have) => have,
                    Some(known) => if self.above(u, &have, &known) && !self.above(u, &known, &have) { have } else { known },
                });
            }
            (Ty::Array(want), Ty::Array(have)) => self.unify(u, want, have, vars, out),
            (Ty::Obj(id, wants), Ty::Obj(..)) => {
                if let Some(have) = self.view(have, *id) {
                    for (want, have) in wants.iter().zip(have.iter()) {
                        self.unify(u, want, have, vars, out);
                    }
                }
            }
            (_, Ty::Var(var)) => {
                let bound = self.bound(u, var);
                if !matches!(bound, Ty::Var(_)) {
                    self.unify(u, want, &bound, vars, out);
                }
            }
            (_, Ty::And(parts)) => parts.iter().for_each(|p| self.unify(u, want, p, vars, out)),
            (_, Ty::Fun(params, ret, _)) => {
                if let Some((wants, gives, _)) = self.interface(u, want) {
                    for (want, have) in wants.iter().zip(params.iter()) {
                        self.unify(u, want, have, vars, out);
                    }
                    self.unify(u, &gives, ret, vars, out);
                }
            }
            _ => {}
        }
    }

    /// The type parameters of `fit`, from the receiver and the arguments, from the
    /// place of the call `target`, and from the lambdas before argument `upto`.
    fn infer(&self, u: u32, fit: &Fit, given: &[Given], target: Option<&Ty>, upto: usize) -> Vec<Ty> {
        let vars = &fit.vars;
        let mut out: Vec<Option<Ty>> = vec![None; vars.len()];
        if !vars.is_empty() {
            if let (Some(on), Some(receiver)) = (&fit.on, &fit.receiver) {
                self.unify(u, on, &self.seen(u, receiver), vars, &mut out);
            }
            for (want, g) in fit.asks.iter().zip(given) {
                self.unify(u, want, &g.ty, vars, &mut out);
            }
            if let Some(target) = target.filter(|_| out.iter().any(|v| v.as_ref().is_none_or(vague))) {
                let mut more = vec![None; vars.len()];
                self.unify(u, &fit.ret, target, vars, &mut more);
                for (have, more) in out.iter_mut().zip(more) {
                    if have.as_ref().is_none_or(vague) {
                        *have = more.or(have.take());
                    }
                }
            }
            for (i, (want, g)) in fit.asks.iter().zip(given).enumerate() {
                if i >= upto || !matches!(g.ty, Ty::Lambda(_) | Ty::Ref(..)) || !mentions(want, vars) {
                    continue;
                }
                let Some((params, ret, receiver)) = self.interface(u, want) else { continue };
                match &g.ty {
                    Ty::Lambda(f) => {
                        // Parameters written in full teach their types.
                        for (want, have) in params[usize::from(receiver).min(params.len())..].iter().zip(self.signature(*f)) {
                            self.unify(u, want, &have, vars, &mut out);
                        }
                        if mentions(&ret, vars) {
                            self.unify(u, &ret, &self.returned(*f), vars, &mut out);
                        }
                    }
                    Ty::Ref(of, name) => {
                        let known: Vec<Ty> = out.iter().map(|v| v.clone().unwrap_or_else(no)).collect();
                        let params: Vec<Ty> = params.iter().map(|p| subst(p, vars, &known)).collect();
                        self.unify(u, &ret, &self.referred(u, of, name, &params), vars, &mut out);
                    }
                    _ => {}
                }
            }
        }
        out.into_iter().map(|v| v.unwrap_or_else(no)).collect()
    }

    /// Does `A::b`, or `::A`, take that many values?
    fn counts(&self, u: u32, of: &Ty, name: &Name, wants: usize) -> Ok {
        let (mut ids, mut on) = (Vec::new(), 0);
        match of {
            Ty::Package(_) => {
                ids.extend(self.tops(u, name).into_iter().next().unwrap_or_default());
                if let Some(Ty::Class(id)) = self.type_named(u, 0, name).filter(|_| ids.is_empty()) {
                    match self.w.makers.get(&id).filter(|m| !m.is_empty()) {
                        Some(makers) => ids.extend(makers),
                        None => return if wants == 0 { Ok::Yes } else { Ok::No },
                    }
                }
            }
            Ty::Class(_) => {
                on = 1;
                ids = self.methods(u, of, name);
            }
            _ => ids = self.methods(u, of, name),
        }
        let fits = ids.iter().map(|id| {
            let decl = self.decl(*id);
            let own = || decl.params.iter().filter(|p| !p.receiver);
            let least = own().filter(|p| p.default.is_none() && !p.variadic).count();
            let first = usize::from(self.func(*id).receiver.is_some()).max(if decl.flags & flag::STATIC != 0 { 0 } else { on });
            match own().count() + first {
                all if all == wants => Ok::Yes,
                all if (least + first..all).contains(&wants) => Ok::Maybe,
                _ => Ok::No,
            }
        });
        // `::f` may also be the method of this name.
        let member = matches!(of, Ty::Package(_)) && !name.starts_with(char::is_uppercase);
        fits.max().unwrap_or(Ok::Yes).max(if member { Ok::Maybe } else { Ok::No })
    }

    /// What `A::b` gives when it takes `params`.
    fn referred(&self, u: u32, of: &Ty, name: &Name, params: &[Ty]) -> Ty {
        match of {
            Ty::Class(id) if &**name == "new" => return self.object(*id, vec![]),
            Ty::Array(_) if &**name == "new" => return of.clone(),
            Ty::Lib(_) | Ty::LibObj(_) => return Ty::No(Why::LibraryResult),
            Ty::Package(_) => {
                let level = self.tops(u, name).into_iter().next().map(|ids| Level { ids, ..Level::default() });
                return match level.and_then(|l| self.fitting(u, &l, &plain(params), &[]).into_iter().next()) {
                    Some(fit) => fit.ret,
                    None => match self.type_named(u, 0, name) {
                        Some(Ty::Class(id)) => self.object(id, vec![]),
                        _ => no(),
                    },
                };
            }
            _ => {}
        }
        // `String::length` is called on its first parameter, `this::f` on `this`.
        if let Ty::Class(id) = of {
            let all = self.methods(u, of, name);
            let (fixed, bound): (Vec<Id>, Vec<Id>) = all.into_iter().partition(|m| self.decl(*m).flags & flag::STATIC != 0);
            let level = Level { ids: fixed, receiver: Some(of.clone()), extends: false };
            if let Some(fit) = self.fitting(u, &level, &plain(params), &[]).first() {
                let found = self.infer(u, fit, &plain(params), None, usize::MAX);
                return subst(&fit.ret, &fit.vars, &found);
            }
            let on = match params.first() {
                Some(first @ Ty::Obj(..)) => first.clone(),
                _ => self.object(*id, vec![]),
            };
            let level = Level { ids: bound, receiver: Some(on.clone()), extends: false };
            let rest = plain(params.get(1..).unwrap_or(&[]));
            if let Some(fit) = self.fitting(u, &level, &rest, &[]).first() {
                let found = self.infer(u, fit, &rest, None, usize::MAX);
                return subst(&fit.ret, &fit.vars, &found);
            }
            return self.held(u, &on, name).unwrap_or_else(no);
        }
        self.called(u, of, name, params)
    }

    /// The type that call `site` asks its argument `at` to have.
    fn asks(&self, u: u32, site: u32, at: u16) -> Ty {
        self.once(&self.asked, (u, site, at), Ty::No(Why::Deep), || {
            let call = &self.file(u).calls[site as usize];
            let reach = self.reach(u, site);
            let fits = match &*reach {
                Reach::Fits(fits) => fits,
                // `Runnable { … }`
                Reach::Built(_, ty) if self.kotlin(u) => return ty.clone(),
                Reach::Lib(..) => return Ty::No(Why::LibraryResult),
                Reach::Held(params, _) => return params.get(at as usize).cloned().unwrap_or_else(no),
                Reach::No(why) => return Ty::No(*why),
                _ => return no(),
            };
            let Some(fit) = fits.first() else { return no() };
            let Some(want) = fit.asks.get(at as usize) else { return no() };
            // Overloads that ask for the same are as good as one.
            if fits.iter().skip(1).any(|f| f.asks.get(at as usize).is_none_or(|w| !self.agree(u, w, want))) {
                return Ty::No(Why::Mixed);
            }
            if !mentions(want, &fit.vars) {
                return want.clone();
            }
            let mut given = self.given(u, call, false);
            // Not from itself.
            given[at as usize].ty = no();
            let target = self.target_of(u, call);
            let found = self.spelled(u, call, fit).unwrap_or_else(|| self.infer(u, fit, &given, target.as_ref(), at as usize));
            subst(want, &fit.vars, &found)
        })
    }

    fn agree(&self, u: u32, a: &Ty, b: &Ty) -> bool {
        match (self.interface(u, a), self.interface(u, b)) {
            (Some(a), Some(b)) => a.0.len() == b.0.len() && a.0.iter().zip(&b.0).all(|(a, b)| self.alike(a, b) || matches!((a, b), (Ty::Var(_), _) | (_, Ty::Var(_)))),
            _ => self.alike(a, b),
        }
    }

    /// `f<A, B>()`
    fn spelled(&self, u: u32, call: &Call, fit: &Fit) -> Option<Vec<Ty>> {
        (!call.types.is_empty() && call.types.len() == fit.vars.len()).then(|| call.types.iter().map(|t| self.ty(u, t)).collect())
    }

    /// What the place of a call asks for.
    fn target_of(&self, u: u32, call: &Call) -> Option<Ty> {
        let ty = match call.passed {
            Some((site, at)) => self.asks(u, site, at),
            None if call.wanted != Type::No => self.ty(u, &call.wanted),
            None => return None,
        };
        (!matches!(ty, Ty::No(_))).then_some(ty)
    }

    /// The result of a call without what its place asks for, nor its lambdas.
    fn alone(&self, u: u32, site: u32) -> Ty {
        self.once(&self.alone, (u, site), no(), || {
            let call = &self.file(u).calls[site as usize];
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
            Reach::Built(_, ty) | Reach::Written(_, ty) | Reach::Lib(_, ty) | Reach::Held(_, ty) => {
                // `new ArrayList<>()`: its place knows of what.
                if let (Callee::New(_), Ty::Obj(id, args)) = (&call.callee, ty) {
                    if full && args.iter().any(vague) {
                        return self.completed(u, call, *id, args);
                    }
                }
                return ty.clone();
            }
            Reach::No(why) => return Ty::No(*why),
        };
        let Some(first) = fits.first() else { return no() };
        let one = |fit: &Fit| {
            let given = self.given(u, call, false);
            let (target, upto) = if full { (self.target_of(u, call), usize::MAX) } else { (None, 0) };
            if fit.vars.is_empty() {
                return fit.ret.clone();
            }
            let given = if full && given.iter().any(|g| vague(&g.ty)) { self.given(u, call, true) } else { given };
            let written = match (&call.callee, &fit.ret) {
                (Callee::New(ty), _) => match self.ty(u, ty) {
                    made @ Ty::Obj(..) if !vague(&made) => return made,
                    _ => None,
                },
                _ => self.spelled(u, call, fit),
            };
            let found = written.unwrap_or_else(|| self.infer(u, fit, &given, target.as_ref(), upto));
            subst(&fit.ret, &fit.vars, &found)
        };
        let ty = one(first);
        // `getClass()` is a `Class` of what it is asked of.
        if &*self.decl(first.id).name == "getClass" && first.asks.is_empty() {
            if let Some(receiver) = &first.receiver {
                return self.known(u, "java.lang.Class", &[receiver.clone()]);
            }
        }
        if fits.len() == 1 || fits.iter().skip(1).all(|f| one(f) == ty) {
            return ty;
        }
        // Of overloads that all give the same class, that class.
        let alike = fits.iter().skip(1).all(|f| self.alike(&f.ret, &first.ret) && !vague(&f.ret));
        if alike && !matches!(first.ret, Ty::Var(_)) { ty } else { Ty::No(Why::Mixed) }
    }

    fn completed(&self, u: u32, call: &Call, id: Id, args: &Args) -> Ty {
        let vars = &self.class(id).vars;
        let mut found = vec![None; vars.len()];
        if let Some(target) = self.target_of(u, call) {
            self.unify(u, &self.inside(id), &target, vars, &mut found);
            // `List<A> x = new ArrayList<>()`: through what `ArrayList` is.
            if let Ty::Obj(want, wants) = &target {
                if let Some(have) = self.view(&self.inside(id), *want) {
                    for (have, want) in have.iter().zip(wants.iter()) {
                        self.unify(u, have, want, vars, &mut found);
                    }
                }
            }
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
                let level = Level { ids: vec![Id { unit: u, item: *f }], ..Level::default() };
                self.first(u, call, vec![level]).unwrap_or(Reach::No(Why::Value))
            }
            Callee::Value(value) => {
                let of = self.value(u, value);
                self.invoked(u, call, &of)
            }
            Callee::New(ty) => self.built(u, call, self.ty(u, ty)),
            Callee::Inner(of, name) => match self.seen(u, &self.value(u, of)) {
                Ty::Obj(id, _) => match self.inner(id, name) {
                    Some(id) => self.built(u, call, self.object(id, vec![])),
                    None => Reach::No(Why::Member),
                },
                Ty::No(why) => Reach::No(why),
                _ => Reach::No(Why::Expression),
            },
            Callee::Again(class, above) => {
                let id = Id { unit: u, item: *class };
                let of = match self.base(id) {
                    _ if !*above => self.inside(id),
                    // `super()` below nothing but interfaces.
                    Ty::Obj(base, _) if self.class(base).op == Op::Interface => self.known(u, "java.lang.Object", &[]),
                    Ty::And(_) => self.known(u, "java.lang.Object", &[]),
                    base => base,
                };
                self.built(u, call, of)
            }
            Callee::Name(scope, name) => self.free(u, call, *scope, name),
            Callee::Member(of, name) => {
                let ty = self.value(u, of);
                self.on(u, call, &ty, name)
            }
        }
    }

    /// The first level that has something for these arguments.
    fn first(&self, u: u32, call: &Call, levels: Vec<Level>) -> Option<Reach> {
        let given = self.given(u, call, false);
        let types: Vec<Ty> = call.types.iter().map(|t| self.ty(u, t)).collect();
        for level in &levels {
            let fits = self.fitting(u, level, &given, &types);
            if !fits.is_empty() {
                return Some(Reach::Fits(fits));
            }
        }
        // Our idea of the conversions is not complete: the count may be enough.
        let own = levels.iter().filter(|l| !l.extends);
        for level in own {
            let fits: Vec<Fit> = level.ids.iter().filter_map(|id| self.placed(u, *id, level, &given)).collect();
            if !fits.is_empty() {
                return Some(Reach::Fits(fits));
            }
        }
        None
    }

    fn built(&self, u: u32, call: &Call, ty: Ty) -> Reach {
        match ty {
            Ty::Obj(id, _) => {
                let makers = self.w.makers.get(&id).cloned().unwrap_or_default();
                if makers.is_empty() || self.class(id).op == Op::Interface {
                    return Reach::Built(id, ty);
                }
                let level = Level { ids: makers, receiver: None, extends: false };
                self.first(u, call, vec![level]).unwrap_or(Reach::Built(id, ty))
            }
            Ty::LibObj(ref name) => Reach::Lib(name.clone(), ty),
            Ty::No(why) => Reach::No(why),
            _ => Reach::No(Why::Expression),
        }
    }

    /// A value called: `block(x)`, or an object with `invoke`.
    fn invoked(&self, u: u32, call: &Call, of: &Ty) -> Reach {
        match of {
            Ty::No(why) => Reach::No(*why),
            Ty::Obj(..) if self.kotlin(u) => {
                self.first(u, call, self.levels(u, of, &"invoke".into(), Some(call.scope))).unwrap_or(Reach::No(Why::Value))
            }
            Ty::Lambda(f) => Reach::Held([].into(), self.returned(*f)),
            Ty::Fun(params, ret, receiver) => Reach::Held(if *receiver { [].into() } else { params.clone() }, (**ret).clone()),
            _ => Reach::No(Why::Value),
        }
    }

    /// `f(…)`
    fn free(&self, u: u32, call: &Call, scope: u32, name: &Name) -> Reach {
        let file = self.file(u);
        let mut outside = None;
        let mut unknown = false;
        let mut levels = Vec::new();
        for (of, _) in self.receivers(u, scope) {
            let own = self.levels(u, &of, name, Some(scope));
            // In Java the nearest class that has the name decides.
            if !own.is_empty() && !self.kotlin(u) {
                if let Some(found) = self.first(u, call, own) {
                    return found;
                }
                continue;
            }
            levels.extend(own.into_iter().filter(|l| !l.extends || self.kotlin(u)));
            if let Some(written) = self.generated(u, &of, name) {
                return written;
            }
            let id = match &of {
                Ty::Obj(id, _) | Ty::Class(id) => *id,
                Ty::LibObj(lib) => {
                    outside = outside.or(Some(lib.clone()));
                    continue;
                }
                _ => {
                    unknown |= matches!(of, Ty::No(_));
                    continue;
                }
            };
            let line = self.line(id, self.kotlin(u));
            outside = outside.or_else(|| line.outside.first().cloned());
            unknown |= line.unknown;
        }
        let tops: Vec<Level> = self.tops(u, name).into_iter().map(|ids| {
            Level { ids: ids.into_iter().filter(|i| self.func(*i).receiver.is_none()).collect(), receiver: None, extends: false }
        }).filter(|l| !l.ids.is_empty()).collect();
        // A class and a function may share a name: the nearer one is meant.
        let class = if self.kotlin(u) { self.type_named(u, scope, name) } else { None };
        let imported = file.imports.iter().find(|i| !i.star && i.name == *name);
        levels.extend(tops);
        let known = !levels.is_empty();
        if let Some(Ty::Class(id)) = class {
            let id = match self.instance(u, id, vec![]) {
                Ty::Obj(id, _) => id,
                Ty::LibObj(name) => return Reach::Lib(name.clone(), Ty::LibObj(name)),
                _ => id,
            };
            if known {
                let given = self.given(u, call, false);
                let types: Vec<Ty> = call.types.iter().map(|t| self.ty(u, t)).collect();
                for level in &levels {
                    let fits = self.fitting(u, level, &given, &types);
                    if !fits.is_empty() {
                        return Reach::Fits(fits);
                    }
                }
            }
            if let Some(c) = self.form(id).companion.filter(|_| self.class(id).op == Op::Interface) {
                let of = self.inside(Id { unit: id.unit, item: c });
                return self.invoked(u, call, &of);
            }
            if self.form(id).single {
                return self.invoked(u, call, &self.inside(id));
            }
            let args = call.types.iter().map(|t| self.ty(u, t)).collect();
            return self.built(u, call, self.object(id, args));
        }
        if known {
            if let Some(found) = self.first(u, call, levels) {
                return found;
            }
        }
        if let Some(import) = imported {
            // `import static a.B.c`, `import a.c`
            return Reach::Lib(import.path.clone(), if name.starts_with(char::is_uppercase) { Ty::LibObj(import.path.clone()) } else { Ty::No(Why::LibraryResult) });
        }
        if let Some(Ty::Lib(path)) = class {
            return Reach::Lib(path.clone(), Ty::LibObj(path));
        }
        // A property that holds a function.
        if self.kotlin(u) {
            match self.name(u, scope, name) {
                Ty::No(_) | Ty::Package(_) | Ty::Class(_) | Ty::Lib(_) => {}
                of => return self.invoked(u, call, &of),
            }
        }
        if let Some(base) = outside {
            return Reach::Lib(join(&base, name), Ty::No(Why::LibraryResult));
        }
        let mut stars = file.imports.iter().filter(|i| i.star && !self.described(&i.path));
        match (stars.next(), stars.next()) {
            _ if unknown => Reach::No(Why::Member),
            (Some(one), None) => {
                let full = join(&one.path, name);
                Reach::Lib(full.clone(), if name.starts_with(char::is_uppercase) { Ty::LibObj(full) } else { Ty::No(Why::LibraryResult) })
            }
            _ => Reach::No(Why::Name),
        }
    }

    /// Members that no source shows.
    fn generated(&self, u: u32, of: &Ty, name: &str) -> Option<Reach> {
        let (id, fixed) = match of {
            Ty::Obj(id, _) => (*id, false),
            Ty::Class(id) => (*id, true),
            _ => return None,
        };
        let made = |ty| Some(Reach::Written(id, ty));
        let (class, form) = (self.class(id), self.form(id));
        match name {
            "values" if fixed && class.op == Op::Enum => return made(Ty::Array(self.inside(id).into())),
            "valueOf" if fixed && class.op == Op::Enum => return made(self.inside(id)),
            "copy" if !form.parts.is_empty() && self.kotlin(id.unit) => return made(of.clone()),
            _ => {}
        }
        let line = self.line(id, self.kotlin(u));
        for (owner, _) in &line.classes {
            let field = |name: &str| {
                let var = *self.w.fields.get(owner)?.get(name)?;
                Some(Reach::Written(*owner, self.held(u, of, &name.into()).unwrap_or_else(|| self.var(owner.unit, var))))
            };
            if self.class(*owner).op == Op::Record {
                let found = field(name);
                if found.is_some() {
                    return found;
                }
            }
            if self.kotlin(owner.unit) {
                if let Some(i) = name.strip_prefix("component").and_then(|n| n.parse::<usize>().ok()) {
                    if i > 0 && i <= self.form(*owner).parts.len() {
                        return made(self.part(u, of, i - 1));
                    }
                }
                // Java reads the properties of Kotlin through methods.
                if !self.kotlin(u) {
                    let tail = name.strip_prefix("get").or_else(|| name.strip_prefix("set"));
                    let mut letters = tail.unwrap_or("").chars();
                    let own: String = letters.next().map(|c| c.to_lowercase().chain(letters).collect()).unwrap_or_default();
                    let found = field(if name.starts_with("is") { name } else { &own });
                    if found.is_some() {
                        return found;
                    }
                }
            }
        }
        None
    }

    /// `of.name(…)`
    fn on(&self, u: u32, call: &Call, of: &Ty, name: &Name) -> Reach {
        let of = &self.seen(u, of);
        let kotlin = self.kotlin(u);
        match of {
            Ty::Package(package) => {
                let full = join(package, name);
                if let Some(ids) = self.w.tops.get(&(package.clone(), name.clone())) {
                    let level = Level { ids: ids.clone(), receiver: None, extends: false };
                    if let Some(found) = self.first(u, call, vec![level]) {
                        return found;
                    }
                }
                return match self.type_at(u, &full) {
                    Some(Ty::Class(id)) => self.built(u, call, self.object(id, vec![])),
                    _ if self.w.packages.contains(package) => Reach::No(Why::Name),
                    _ => Reach::Lib(full, Ty::No(Why::LibraryResult)),
                };
            }
            Ty::Facade(unit) => {
                let ids = self.w.tops.get(&(self.file(*unit).package.clone(), name.clone())).into_iter().flatten();
                let ids: Vec<Id> = ids.copied().filter(|i| i.unit == *unit).collect();
                // The receiver of an extension is its first argument in Java.
                return match ids.as_slice() {
                    [] => Reach::No(Why::Member),
                    [one] => Reach::Fits(vec![Fit { id: *one, asks: vec![], vars: vec![], ret: self.returned(*one), expanded: false, omitted: 0, on: None, receiver: None }]),
                    many => {
                        let count = |i: &&Id| self.func(**i).params.len() + usize::from(self.func(**i).receiver.is_some()) == call.args.len();
                        let fits: Vec<Fit> = many.iter().filter(count).map(|i| Fit { id: *i, asks: vec![], vars: vec![], ret: self.returned(*i), expanded: false, omitted: 0, on: None, receiver: None }).collect();
                        if fits.is_empty() { Reach::No(Why::Member) } else { Reach::Fits(fits) }
                    }
                };
            }
            _ => {}
        }
        let levels = self.levels(u, of, name, Some(call.scope));
        let blind = matches!(of, Ty::No(_) | Ty::LibObj(_) | Ty::Lib(_) | Ty::Null);
        if !blind {
            // What extends a type gives way to its own members, known or not.
            let own = levels.iter().any(|l| !l.extends);
            if !own {
                if let Some(written) = self.generated(u, of, name) {
                    return written;
                }
            }
            if let Some(found) = self.first(u, call, levels) {
                return found;
            }
        } else if kotlin && !matches!(of, Ty::Lib(_)) {
            // Whatever it is, `let` is what the language gives to every value;
            // and somebody imported this function by its name.
            let any = |l: &Level| {
                let ids = l.ids.iter().filter(|i| self.func(**i).receiver.is_some());
                let open = |i: &Id| matches!(self.func(*i).receiver, Some(Type::Var(_)));
                let named = self.file(u).imports.iter().any(|i| !i.star && i.name == *name);
                l.extends && !l.ids.is_empty() && (named || ids.clone().all(open))
            };
            if let Some(level) = levels.into_iter().find(any) {
                if let Some(found) = self.first(u, call, vec![level]) {
                    return found;
                }
            }
        }
        let imported = || self.file(u).imports.iter().find(|i| kotlin && !i.star && i.name == *name && self.path(u, &i.path).is_none());
        if let Some(import) = imported() {
            return Reach::Lib(import.path.clone(), Ty::No(Why::LibraryResult));
        }
        match of {
            Ty::Class(id) => {
                // `Outer.Inner(…)`
                if let Some(inner) = self.inner(*id, name).filter(|_| kotlin) {
                    return self.built(u, call, self.object(inner, vec![]));
                }
                self.beyond(u, *id, name)
            }
            Ty::Obj(id, _) => {
                if let Some(held) = self.held(u, of, name).filter(|_| kotlin) {
                    return self.invoked(u, call, &held);
                }
                // `outer.Inner(…)`
                if let Some(inner) = self.inner(*id, name).filter(|_| kotlin) {
                    return self.built(u, call, self.object(inner, vec![]));
                }
                self.beyond(u, *id, name)
            }
            Ty::Lib(path) | Ty::LibObj(path) => {
                let full = join(path, name);
                let built = kotlin && name.starts_with(char::is_uppercase);
                Reach::Lib(full.clone(), if built { Ty::LibObj(full) } else { Ty::No(Why::LibraryResult) })
            }
            Ty::Var(var) => match self.bound(u, var) {
                bound @ (Ty::LibObj(_) | Ty::Obj(..)) => self.on(u, call, &bound, name),
                _ => Reach::No(Why::Member),
            },
            Ty::And(parts) => {
                let lib = parts.iter().find_map(|p| match p {
                    Ty::LibObj(path) => Some(join(path, name)),
                    _ => None,
                });
                lib.map_or(Reach::No(Why::Member), |l| Reach::Lib(l, Ty::No(Why::LibraryResult)))
            }
            Ty::Fun(_, ret, _) if &**name == "invoke" => Reach::Lib("kotlin.Function.invoke".into(), (**ret).clone()),
            Ty::No(why) => Reach::No(*why),
            _ => Reach::No(Why::Member),
        }
    }

    /// A member that a class does not show: that of a base nobody describes.
    fn beyond(&self, u: u32, id: Id, name: &str) -> Reach {
        let line = self.line(id, self.kotlin(u));
        match line.outside.first() {
            Some(base) if !line.unknown => Reach::Lib(join(base, name), Ty::No(Why::LibraryResult)),
            _ => Reach::No(Why::Member),
        }
    }

    fn answer(&self, p: &Project, u: u32, site: u32) -> Answer {
        self.fuel.set(FUEL);
        self.cut.set(u32::MAX);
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
            Reach::Built(id, _) | Reach::Written(id, _) => Target::Class(*id),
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

#[derive(Clone)]
struct Given {
    name: Option<Name>,
    ty: Ty,
    trailing: bool,
    spread: bool,
}

fn plain(types: &[Ty]) -> Vec<Given> {
    types.iter().map(|t| Given { name: None, ty: t.clone(), trailing: false, spread: false }).collect()
}
