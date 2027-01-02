//! Who a C or C++ call reaches, once every file is there.
use super::form::*;
use crate::link::{parallel, Answer, Id, Target, Why};
use crate::unit::{Name, Unit, WEAK};
use sci_uast::{flag, Lang, Op};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

/// The type of a value.
#[derive(Clone, Debug, PartialEq)]
enum Ty {
    No(Why),
    Class(Id, Arc<[Ty]>),
    /// `true`: what it points to does not change.
    Ptr(Arc<Ty>, bool),
    /// A type of the language, by its name in `form::primitive`.
    Plain(Name),
    /// A function: what it returns, what it takes.
    Fun(Arc<Ty>, Arc<[Ty]>),
    Lambda(Id),
    /// A type parameter.
    Var(Name),
    /// A class of a library nobody described.
    Lib(Name, Arc<[Ty]>),
    /// A number given to a template.
    Number(Name),
    /// Known once its parameters are.
    Of(Rule, Arc<[Ty]>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Rule {
    /// `__pointee<T>`: what `*t` is.
    Pointee,
    /// `__result<F>`: what `f()` gives.
    Result,
    /// `__part<N, T>`: element `N` of a tuple.
    Part,
    /// `__begin<T>`: what `t.begin()` gives.
    Begin,
}

#[derive(Clone, Debug, PartialEq)]
struct V {
    ty: Ty,
    fixed: bool,
    /// It has a name or a place: not a passing value.
    left: bool,
}

const fn no(why: Why) -> V {
    V {
        ty: Ty::No(why),
        fixed: false,
        left: false,
    }
}

fn made(ty: Ty) -> V {
    V {
        ty,
        fixed: false,
        left: false,
    }
}

fn lib(name: Name) -> Den {
    Den::Lib(name, Arc::new([]))
}

fn plain(name: &str) -> V {
    made(Ty::Plain(name.into()))
}

/// Does this type hold a type parameter?
fn has_var(ty: &Ty) -> bool {
    match ty {
        Ty::Var(_) => true,
        Ty::Class(_, args) | Ty::Lib(_, args) | Ty::Of(_, args) => args.iter().any(has_var),
        Ty::Ptr(inner, _) | Ty::Fun(inner, _) => has_var(inner) || matches!(ty, Ty::Fun(_, args) if args.iter().any(has_var)),
        _ => false,
    }
}

/// What a name or an expression stands for.
#[derive(Clone, Debug)]
enum Den {
    Space(Name),
    /// The type, and the alias it was named by.
    Type(Ty, Option<Id>),
    Value(V),
    Functions(Vec<Id>, Option<Rc<Own>>),
    /// Only a library nobody described can know it; the arguments of its class.
    Lib(Name, Arc<[Ty]>),
    No(Why),
}

/// The class a method was found in, and the object it was asked of.
#[derive(Clone, Debug)]
struct Own {
    args: Vec<(Name, Ty)>,
    object: V,
}

/// Where a type or an expression is written.
#[derive(Clone, Copy)]
struct At<'a> {
    file: u32,
    scope: u32,
    vars: &'a [Name],
    bind: Option<&'a Bind<'a>>,
}

/// The arguments of a macro being unfolded.
struct Bind<'a> {
    file: u32,
    params: &'a [u32],
    names: Vec<Name>,
    args: Vec<Den>,
}

#[derive(Clone, Copy)]
struct Entry {
    file: u32,
    index: u32,
    /// Seen only where it is included.
    local: bool,
}

/// Names of a member, with the arguments of the class that holds it.
struct Found<'p> {
    file: u32,
    whats: Vec<&'p What>,
    args: Vec<(Name, Ty)>,
}

enum Held<'p> {
    Found(Found<'p>),
    /// A base is not known: the member may be there.
    Beyond(Ty),
    Nothing,
}

#[derive(Clone)]
struct Done {
    answer: Answer,
    value: V,
}

/// What one file says of the libraries nobody described.
#[derive(Default)]
struct Votes {
    /// What a call was kept as, and the arguments it equals.
    kept: Vec<(Name, Ty, Vec<usize>)>,
    loose: Vec<Name>,
    held: Vec<Name>,
}

type Spread = Vec<HashMap<(u32, Name), Vec<u32>>>;

pub struct World<'p> {
    units: &'p [Unit],
    files: Vec<Option<&'p File>>,
    includes: Vec<Vec<u32>>,
    included: Vec<Vec<u32>>,
    /// Files with an include nobody can follow.
    open: Vec<bool>,
    /// Names of files and namespaces by their full path.
    names: HashMap<Name, Vec<Entry>>,
    /// Names of classes and functions, by scope.
    inner: Spread,
    usings: HashMap<Name, Vec<(u32, &'p Using)>>,
    /// `T A::f() { … }` and free functions with a body, by full path.
    bodies: HashMap<Name, Vec<Id>>,
    /// Class of `A` in `A::f`.
    owners: HashMap<Id, Id>,
    settled: bool,
    /// Methods of the project by their name alone.
    methods: HashMap<Name, Vec<Id>>,
    /// Simple names of files and namespaces of the project.
    known: HashSet<Name>,
    stamped: HashMap<Name, Id>,
    /// Types the project writes, by the names it gives them.
    typed: HashSet<Name>,
    wrapped: HashMap<(u32, u32), u32>,
    /// What `operator T()` makes of a class, by its path: the file, the scope, `T`.
    casts: HashMap<Name, Vec<(u32, u32, Type)>>,
    /// Methods asked of objects and classes nobody described.
    held: HashSet<Name>,
    /// Names called where no class is around: a base nobody described does not hold them.
    loose: HashSet<Name>,
    /// What the functions nobody described return, as the project keeps it.
    kept: HashMap<Name, Ty>,
    below: Vec<OnceLock<Box<[u64]>>>,
    around: Vec<OnceLock<Box<[u64]>>>,
}

fn dir(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |p| p.0)
}

fn join(path: &str, name: &str) -> Name {
    if path.is_empty() {
        name.into()
    } else {
        format!("{path}.{name}").into()
    }
}

/// `a/b/../c` → `a/c`
fn normal(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if out.last().is_some_and(|l| *l != "..") => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out.join("/")
}

/// Directories two paths share.
fn near(a: &str, b: &str) -> usize {
    dir(a)
        .split('/')
        .zip(dir(b).split('/'))
        .take_while(|(x, y)| x == y)
        .count()
}

/// `API`: the name of a macro.
fn loud(name: &str) -> bool {
    name.len() > 2 && !name.bytes().any(|b| b.is_ascii_lowercase())
}

/// Stands for argument `i` of the class or of the call.
fn hole(i: usize) -> Name {
    format!("#{i}").into()
}

/// `va_list`
fn is_list(ty: &Type) -> bool {
    match ty {
        Type::Named(path) => path.parts.last().is_some_and(|p| p.0.ends_with("va_list")),
        _ => false,
    }
}

fn holds_auto(ty: &Type) -> bool {
    match ty {
        Type::Auto => true,
        Type::Const(t) | Type::Ref(t, _) | Type::Ptr(t) | Type::Pack(t) => holds_auto(t),
        _ => false,
    }
}

/// Is a class of this name made from a text?
fn texts(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["string", "string_view", "stringview", "stringref"]
        .iter()
        .any(|end| name.ends_with(end))
}

/// Integers a library may name without being described.
fn number(name: &str) -> Option<&'static str> {
    Some(match name {
        "int" | "int32_t" | "int16_t" | "int8_t" | "pid_t" | "int_fast32_t" | "int_least32_t" => {
            "int"
        }
        "uint" | "uint32_t" | "uint16_t" | "uint_fast32_t" | "uint_least32_t" => "uint",
        "uchar" | "uint8_t" => "uchar",
        "long" | "int64_t" | "ssize_t" | "ptrdiff_t" | "off_t" | "intptr_t" | "time_t"
        | "intmax_t" => "long",
        "ulong" | "uint64_t" | "size_t" | "uintptr_t" | "uintmax_t" => "ulong",
        "void" => "void",
        "bool" | "_Bool" => "bool",
        "char" => "char",
        "wchar" => "wchar",
        "short" => "short",
        "ushort" => "ushort",
        "longlong" => "longlong",
        "ulonglong" => "ulonglong",
        "float" => "float",
        "double" => "double",
        "longdouble" => "longdouble",
        "null" | "nullptr_t" => "null",
        _ => return None,
    })
}

impl<'p> World<'p> {
    pub fn new(units: &'p [Unit]) -> Self {
        let files: Vec<Option<&File>> = units.iter().map(|u| u.c.as_deref()).collect();
        let n = units.len();
        let mut w = Self {
            units,
            files,
            includes: vec![Vec::new(); n],
            included: vec![Vec::new(); n],
            open: vec![false; n],
            names: HashMap::new(),
            inner: vec![HashMap::new(); n],
            usings: HashMap::new(),
            bodies: HashMap::new(),
            owners: HashMap::new(),
            settled: false,
            methods: HashMap::new(),
            known: HashSet::new(),
            stamped: HashMap::new(),
            typed: HashSet::new(),
            wrapped: HashMap::new(),
            casts: HashMap::new(),
            held: HashSet::new(),
            loose: HashSet::new(),
            kept: HashMap::new(),
            below: (0..n).map(|_| OnceLock::new()).collect(),
            around: (0..n).map(|_| OnceLock::new()).collect(),
        };
        w.link_includes();
        w.collect();
        w.type_names();
        w.wrap();
        w.stamp();
        w.own();
        w
    }

    /// Methods written outside their class, once names can be looked up.
    fn own(&mut self) {
        let mut found = Vec::new();
        let eval = Eval::new(self);
        for (u, file) in self.files.iter().enumerate() {
            let Some(file) = file else { continue };
            for (i, _) in file
                .functions
                .iter()
                .enumerate()
                .filter(|f| f.1.owner.is_some())
            {
                let id = Id {
                    unit: u as u32,
                    item: i as u32,
                };
                found.push((id, eval.owner(id)));
                eval.settle();
            }
        }
        drop(eval);
        for (id, class) in found {
            if let Some(class) = class {
                self.owners.insert(id, class);
            }
            let decl = &self.units[id.unit as usize].functions[id.item as usize];
            if decl.flags & (flag::DECLARATION | flag::MACRO) == 0 && !self.library(id.unit) {
                // `Demo::f`: `Demo` is a namespace, no class owns it; its
                // written path is the one its prototype is looked up by.
                let path = match class {
                    Some(class) => join(&self.units[class.unit as usize].classes[class.item as usize].path, &decl.name),
                    None => decl.path.clone(),
                };
                self.bodies.entry(path).or_default().push(id);
            }
        }
        self.settled = true;
    }

    fn file(&self, u: u32) -> &'p File {
        self.files[u as usize].expect("a C unit")
    }

    fn func(&self, id: Id) -> &'p Func {
        &self.file(id.unit).functions[id.item as usize]
    }

    fn class(&self, id: Id) -> &'p Class {
        &self.file(id.unit).classes[id.item as usize]
    }

    fn flags(&self, id: Id) -> u16 {
        self.units[id.unit as usize].functions[id.item as usize].flags
    }

    fn library(&self, u: u32) -> bool {
        self.units[u as usize].library
    }

    fn link_includes(&mut self) {
        let mut tails: HashMap<&str, Vec<u32>> = HashMap::new();
        let mut paths: HashMap<&str, u32> = HashMap::new();
        for (i, u) in self.units.iter().enumerate().filter(|(_, u)| u.c.is_some()) {
            // `cxx/vector.hpp` describes `<vector>`.
            let path: &str = if u.library {
                u.path.strip_suffix(".hpp").unwrap_or(&u.path)
            } else {
                &u.path
            };
            tails
                .entry(path.rsplit('/').next().unwrap_or(""))
                .or_default()
                .push(i as u32);
            if !u.library {
                paths.insert(&u.path, i as u32);
            }
        }
        for (i, unit) in self.units.iter().enumerate() {
            let Some(file) = &unit.c else { continue };
            for (written, angle) in &file.includes {
                let mut found: Vec<u32> = Vec::new();
                let beside = normal(&format!("{}/{written}", dir(&unit.path)));
                if !angle && !unit.library {
                    found.extend(paths.get(beside.as_str()));
                }
                let clean = normal(written);
                let clean = clean.trim_start_matches("../");
                if found.is_empty() {
                    let all = tails
                        .get(clean.rsplit('/').next().unwrap_or(""))
                        .map_or(&[][..], |v| v);
                    let fits = |u: &&u32| {
                        let other = &self.units[**u as usize];
                        let path: &str = if other.library {
                            other.path.trim_end_matches(".hpp")
                        } else {
                            &other.path
                        };
                        **u != i as u32
                            && path
                                .strip_suffix(clean)
                                .is_some_and(|p| p.is_empty() || p.ends_with('/'))
                            && (!unit.library || other.library)
                    };
                    let list: Vec<u32> = all.iter().filter(fits).copied().collect();
                    let library = list.iter().any(|u| self.library(*u));
                    // `<string.h>` is the one of the system, `"string.h"` the one of the project.
                    let own = list.iter().any(|u| !self.library(*u));
                    let want = if library && own { *angle } else { library };
                    let list = list.into_iter().filter(|u| self.library(*u) == want);
                    let score = |u: &u32| {
                        let path = &self.units[*u as usize].path;
                        (near(path, &unit.path), std::cmp::Reverse(path.len()))
                    };
                    found.extend(list.max_by_key(score));
                }
                if found.is_empty() {
                    self.open[i] = true;
                }
                for f in found {
                    if !self.includes[i].contains(&f) {
                        self.includes[i].push(f);
                        self.included[f as usize].push(i as u32);
                    }
                }
            }
        }
    }

    fn collect(&mut self) {
        for (u, file) in self.files.clone().into_iter().enumerate() {
            let Some(file) = file else { continue };
            let library = self.units[u].library;
            let decls = &self.units[u].functions;
            for (i, named) in file.names.iter().enumerate() {
                let scope = &file.scopes[named.scope as usize];
                if matches!(scope.place, Place::Class(_) | Place::Function(_)) {
                    let key = (named.scope, named.name.clone());
                    self.inner[u].entry(key).or_default().push(i as u32);
                    if let (What::Function(_), Place::Class(c), Some(to)) = (
                        &named.what,
                        scope.place,
                        named.name.strip_prefix("operator "),
                    ) {
                        if !matches!(to, "new" | "delete" | "bool" | "new[]" | "delete[]") {
                            let path = self.units[u].classes[c as usize].path.clone();
                            let made = (u as u32, named.scope, Parser::new(to).whole());
                            self.casts.entry(path).or_default().push(made);
                        }
                    }
                    if let (What::Function(f), Place::Class(_), false) =
                        (&named.what, scope.place, library)
                    {
                        let id = Id {
                            unit: u as u32,
                            item: *f,
                        };
                        self.methods.entry(named.name.clone()).or_default().push(id);
                    }
                    continue;
                }
                if !library {
                    self.known.insert(named.name.clone());
                }
                let local = scope.hidden
                    || match &named.what {
                        What::Function(f) => decls[*f as usize].flags & flag::PRIVATE != 0,
                        What::Var(v) => file.vars[*v as usize].local,
                        _ => false,
                    };
                let path = join(&scope.path, &named.name);
                if let What::Function(f) = &named.what {
                    if !library && decls[*f as usize].flags & (flag::DECLARATION | flag::MACRO) == 0
                    {
                        let id = Id {
                            unit: u as u32,
                            item: *f,
                        };
                        self.bodies.entry(path.clone()).or_default().push(id);
                    }
                }
                self.names.entry(path).or_default().push(Entry {
                    file: u as u32,
                    index: i as u32,
                    local,
                });
            }
            for using in &file.usings {
                let path = &file.scopes[using.scope as usize].path;
                self.usings
                    .entry(path.clone())
                    .or_default()
                    .push((u as u32, using));
            }
        }
    }

    fn type_names(&mut self) {
        fn walk(ty: &Type, out: &mut HashSet<Name>) {
            match ty {
                Type::Named(path) => {
                    let mut full = Name::from("");
                    for (name, args) in &path.parts {
                        full = join(&full, name);
                        args.iter().for_each(|a| walk(a, out));
                    }
                    out.insert(full);
                }
                Type::Const(t) | Type::Ref(t, _) | Type::Ptr(t) | Type::Pack(t) => walk(t, out),
                Type::Fun(ret, params) => {
                    walk(ret, out);
                    params.iter().for_each(|p| walk(p, out));
                }
                _ => {}
            }
        }
        let mut out = HashSet::new();
        for (u, file) in self.files.iter().enumerate() {
            let Some(file) = file.filter(|_| !self.units[u].library) else {
                continue;
            };
            file.vars.iter().for_each(|v| walk(&v.ty, &mut out));
            file.functions.iter().for_each(|f| walk(&f.ret, &mut out));
            file.classes
                .iter()
                .flat_map(|c| &c.bases)
                .for_each(|b| walk(b, &mut out));
        }
        // `#include <QFileInfo>` is named after its class.
        for unit in self.units.iter().filter(|u| !u.library) {
            let Some(file) = &unit.c else { continue };
            for (path, _) in &file.includes {
                let last = path.rsplit('/').next().unwrap_or("");
                if last.starts_with(|c: char| c.is_ascii_uppercase()) && !last.contains('.') {
                    out.insert(last.into());
                }
            }
        }
        self.typed = out;
    }

    /// `m(x)` of `EXPECT_CALL(a, m(x))`: the call around it, where `a` may hold `m`.
    fn wrap(&mut self) {
        for (u, file) in self.files.iter().enumerate() {
            let Some(file) = file.filter(|_| !self.units[u].library) else {
                continue;
            };
            for (o, site) in file.sites.iter().enumerate() {
                if !matches!(&site.callee, Ex::Name(n) if loud(n)) {
                    continue;
                }
                for arg in &site.args {
                    let Ex::Site(k) = arg else { continue };
                    if matches!(file.sites[*k as usize].callee, Ex::Name(_)) {
                        self.wrapped.insert((u as u32, *k), o as u32);
                    }
                }
            }
        }
    }

    /// Keeps what most of the project agrees on.
    fn tell(&mut self, votes: Vec<(u32, Votes)>) {
        self.loose
            .extend(votes.iter().flat_map(|v| v.1.loose.iter().cloned()));
        self.held
            .extend(votes.iter().flat_map(|v| v.1.held.iter().cloned()));
        let mut all: HashMap<Name, (usize, Vec<(Ty, usize)>)> = HashMap::new();
        for (name, ty, same) in votes.into_iter().flat_map(|v| v.1.kept) {
            let last: Name = name.rsplit('.').next().unwrap_or("").into();
            let lone = last == name;
            let mut add = |name: Name, ty: Ty, fresh: bool| {
                let (sum, list) = all.entry(name).or_default();
                *sum += usize::from(fresh);
                match list.iter_mut().find(|l| l.0 == ty) {
                    Some(one) => one.1 += 1,
                    None => list.push((ty, 1)),
                }
            };
            for i in same {
                add(name.clone(), Ty::Var(hole(i)), false);
            }
            if !lone {
                add(format!(".{last}").into(), ty.clone(), true);
            }
            add(name, ty, true);
        }
        self.kept.clear();
        for (name, (sum, list)) in all {
            let free = |t: &Ty| matches!(t, Ty::Var(_));
            let Some((ty, count)) = list.into_iter().max_by_key(|l| (l.1, free(&l.0))) else {
                continue;
            };
            // One method name for all classes needs more agreement.
            let (least, name) = match name.strip_prefix('.') {
                Some(last) => (3.max(sum * 9 / 10), last.into()),
                None => ((sum * 2).div_ceil(3), name),
            };
            if count >= least {
                self.kept.entry(name).or_insert(ty);
            }
        }
    }

    /// Functions written by macros: `kh_##name##_get` with `KHASH_INIT(str)`.
    fn stamp(&mut self) {
        // Macro → its parameters, the functions it writes, the macros it uses.
        type Mold<'p> = (Vec<Name>, Vec<(Name, Id)>, Vec<&'p Stamp>);
        let mut molds: HashMap<Name, Mold<'p>> = HashMap::new();
        for (u, file) in self.files.iter().enumerate() {
            let Some(file) = file else { continue };
            let decls = &self.units[u].functions;
            let mut own: HashMap<u32, Mold<'p>> = HashMap::new();
            for (i, f) in decls.iter().enumerate() {
                let Some(outer) = f
                    .outer
                    .filter(|o| decls[*o as usize].flags & flag::MACRO != 0)
                else {
                    continue;
                };
                if !f.name.is_empty() {
                    let id = Id {
                        unit: u as u32,
                        item: i as u32,
                    };
                    own.entry(outer).or_default().1.push((f.name.clone(), id));
                }
            }
            for stamp in &file.stamps {
                if let Some(outer) = stamp.inside {
                    own.entry(outer).or_default().2.push(stamp);
                }
            }
            for (outer, mut mold) in own {
                let decl = &decls[outer as usize];
                mold.0 = decl.params.iter().map(|p| p.name.clone()).collect();
                let known = molds.entry(decl.name.clone()).or_default();
                if known.1.len() + known.2.len() < mold.1.len() + mold.2.len() {
                    *known = mold;
                }
            }
        }
        if molds.is_empty() {
            return;
        }
        let mut out = HashMap::new();
        for file in self.files.iter().flatten() {
            for stamp in file.stamps.iter().filter(|s| s.inside.is_none()) {
                let mut queue = vec![(stamp.name.clone(), stamp.args.clone(), 0)];
                while let Some((name, args, depth)) = queue.pop() {
                    let Some((params, writes, uses)) = molds.get(&name) else {
                        continue;
                    };
                    let fill = |text: &str| -> String {
                        let mut text = text.to_owned();
                        for (p, a) in params.iter().zip(&args) {
                            if text == **p {
                                return a.to_string();
                            }
                            for glue in [format!("__{p}__"), format!("##{p}##")] {
                                text = text.replace(&glue, a);
                            }
                            for glue in [format!("__{p}"), format!("## {p}"), format!("##{p}")] {
                                if let Some(start) = text.strip_suffix(glue.as_str()) {
                                    text = format!("{}{a}", start.trim_end());
                                }
                            }
                            for glue in [format!("{p}__"), format!("{p} ##"), format!("{p}##")] {
                                if let Some(end) = text.strip_prefix(glue.as_str()) {
                                    text = format!("{a}{}", end.trim_start());
                                }
                            }
                        }
                        text
                    };
                    for (written, id) in writes {
                        let text = fill(written);
                        if text != **written {
                            out.entry(Name::from(text)).or_insert(*id);
                        } else {
                            out.entry(written.clone()).or_insert(*id);
                        }
                    }
                    if depth < 6 {
                        for used in uses {
                            let args = used.args.iter().map(|a| fill(a).into()).collect();
                            queue.push((used.name.clone(), args, depth + 1));
                        }
                    }
                }
            }
        }
        self.known.extend(out.keys().cloned());
        self.stamped = out;
    }

    fn reach(&self, start: &[u32]) -> Box<[u64]> {
        let mut seen = vec![0u64; self.units.len().div_ceil(64)].into_boxed_slice();
        let mut stack = start.to_vec();
        while let Some(u) = stack.pop() {
            let (word, bit) = (u as usize / 64, 1u64 << (u % 64));
            if seen[word] & bit == 0 {
                seen[word] |= bit;
                stack.extend(&self.includes[u as usize]);
            }
        }
        seen
    }

    /// Files `u` includes, itself first.
    fn below(&self, u: u32) -> &[u64] {
        self.below[u as usize].get_or_init(|| self.reach(&[u]))
    }

    /// Does `u` see a header nobody can read?
    fn blind(&self, u: u32) -> bool {
        let set = self.around(u);
        (0..self.units.len() as u32).any(|f| bit(set, f) && self.open[f as usize])
    }

    /// What the files that include `u` see.
    fn around(&self, u: u32) -> &[u64] {
        self.around[u as usize].get_or_init(|| {
            let (mut seen, mut stack) = (HashSet::from([u]), vec![u]);
            while let Some(v) = stack.pop() {
                stack.extend(
                    self.included[v as usize]
                        .iter()
                        .filter(|i| seen.insert(**i)),
                );
            }
            self.reach(&seen.into_iter().collect::<Vec<_>>())
        })
    }
}

fn bit(set: &[u64], u: u32) -> bool {
    set[u as usize / 64] >> (u % 64) & 1 == 1
}

type Members<'p> = HashMap<(Id, Name), Option<Rc<Held<'p>>>>;

struct Eval<'w, 'p> {
    w: &'w World<'p>,
    sites: RefCell<HashMap<(u32, u32), Option<Done>>>,
    vars: RefCell<HashMap<(u32, u32), Option<V>>>,
    results: RefCell<HashMap<Id, Option<V>>>,
    params: RefCell<HashMap<Id, Rc<Vec<V>>>>,
    members: RefCell<Members<'p>>,
    bases: RefCell<HashMap<Id, Rc<Vec<Ty>>>>,
    free: RefCell<HashMap<(u32, u32, Name, bool), Den>>,
    owned: RefCell<HashMap<Id, Option<Id>>>,
    depth: Cell<u32>,
    steps: Cell<u32>,
    /// Something was cut short: what depends on it is kept for one question only.
    cut: Cell<bool>,
    brief: RefCell<Vec<Brief>>,
}

enum Brief {
    Site(u32, u32),
    Var(u32, u32),
    Result(Id),
    Free((u32, u32, Name, bool)),
    Member(Id, Name),
}

const DEEPEST: u32 = 60;
/// Steps one call may take: macros in macros would double for ever.
const LONGEST: u32 = 20_000;

impl<'w, 'p> Eval<'w, 'p> {
    fn new(w: &'w World<'p>) -> Self {
        Self {
            w,
            sites: RefCell::default(),
            vars: RefCell::default(),
            results: RefCell::default(),
            params: RefCell::default(),
            members: RefCell::default(),
            bases: RefCell::default(),
            free: RefCell::default(),
            owned: RefCell::default(),
            depth: Cell::new(0),
            steps: Cell::new(0),
            cut: Cell::new(false),
            brief: RefCell::default(),
        }
    }

    /// Forgets what was computed in the middle of something else.
    fn settle(&self) {
        for one in self.brief.borrow_mut().drain(..) {
            match one {
                Brief::Site(f, i) => drop(self.sites.borrow_mut().remove(&(f, i))),
                Brief::Var(f, i) => drop(self.vars.borrow_mut().remove(&(f, i))),
                Brief::Result(id) => drop(self.results.borrow_mut().remove(&id)),
                Brief::Free(key) => drop(self.free.borrow_mut().remove(&key)),
                Brief::Member(id, name) => drop(self.members.borrow_mut().remove(&(id, name))),
            }
        }
        self.cut.set(false);
        self.steps.set(0);
    }

    fn deeper<T>(&self, or: T, f: impl FnOnce() -> T) -> T {
        self.steps.set(self.steps.get() + 1);
        if self.depth.get() >= DEEPEST || self.steps.get() > LONGEST {
            self.cut.set(true);
            return or;
        }
        self.depth.set(self.depth.get() + 1);
        let out = stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, f);
        self.depth.set(self.depth.get() - 1);
        out
    }

    // Names.

    /// The entries of one path that `file` sees, nearest first.
    fn seen(&self, file: u32, path: &str) -> Vec<(u32, &'p What)> {
        let Some(all) = self.w.names.get(path) else {
            return Vec::new();
        };
        let what = |e: &Entry| (e.file, &self.w.file(e.file).names[e.index as usize].what);
        let below = self.w.below(file);
        let near: Vec<_> = all
            .iter()
            .filter(|e| bit(below, e.file))
            .map(what)
            .collect();
        if !near.is_empty() {
            return near;
        }
        let around = self.w.around(file);
        let near: Vec<_> = all
            .iter()
            .filter(|e| bit(around, e.file))
            .map(what)
            .collect();
        if !near.is_empty() {
            return near;
        }
        // Included by a way not seen, else by another header of the library.
        let far = |library: bool| -> Vec<(u32, &'p What)> {
            let fits = |e: &&Entry| {
                let what = &self.w.file(e.file).names[e.index as usize].what;
                self.w.library(e.file) == library && !e.local && !matches!(what, What::Macro(_))
            };
            all.iter().filter(fits).map(what).collect()
        };
        let own = far(false);
        if own.is_empty() {
            far(true)
        } else {
            own
        }
    }

    /// Path `path.name`, through the `using` of `path`.
    fn within(&self, file: u32, path: &str, name: &str, kind: bool, depth: u32) -> Option<Den> {
        let full = join(path, name);
        let hits = self.seen(file, &full);
        if let Some(den) = self.pick(file, &hits, kind, &full) {
            return Some(den);
        }
        if depth > 5 {
            return None;
        }
        let below = self.w.below(file);
        for (from, using) in self.w.usings.get(path).map_or(&[][..], |v| v) {
            if !bit(below, *from) && *from != file {
                continue;
            }
            if let Some(den) = self.through(file, path, using, name, kind, depth) {
                return Some(den);
            }
        }
        None
    }

    fn through(
        &self,
        file: u32,
        path: &str,
        using: &Using,
        name: &str,
        kind: bool,
        depth: u32,
    ) -> Option<Den> {
        if &*using.name != "*" && &*using.name != name {
            return None;
        }
        let mut around = path;
        loop {
            let space = if using.path.is_empty() {
                Name::from("")
            } else {
                join(around, &using.path)
            };
            let same = &*space == path;
            let real = if &*using.name == "*" {
                self.w.names.contains_key(&space)
            } else {
                true
            };
            if real && !same {
                if let Some(den) = self.within(file, &space, name, kind, depth + 1) {
                    return Some(den);
                }
            }
            if around.is_empty() {
                return None;
            }
            around = around.rsplit_once('.').map_or("", |p| p.0);
        }
    }

    fn pick(&self, file: u32, hits: &[(u32, &'p What)], kind: bool, full: &str) -> Option<Den> {
        if hits.is_empty() {
            return None;
        }
        if !kind {
            let mut functions: Vec<Id> = Vec::new();
            for (unit, what) in hits {
                if let What::Function(item) = what {
                    functions.push(Id {
                        unit: *unit,
                        item: *item,
                    });
                }
            }
            if !functions.is_empty() {
                // A function and a macro of one name: either, by configuration.
                let real = |id: &Id| self.w.flags(*id) & flag::MACRO == 0;
                let far = |id: &Id| self.w.library(id.unit);
                let hidden = functions.iter().any(|f| !real(f) && !far(f))
                    && !functions.iter().any(|f| real(f) && !far(f));
                if hidden {
                    // `#define read my_read` hides what the library has.
                    let other = hits
                        .iter()
                        .find(|(u, w)| matches!(w, What::Macro(_)) && !self.w.library(*u));
                    if let Some(den) = other.and_then(|h| self.pick(file, &[*h], false, full)) {
                        return Some(den);
                    }
                    functions.retain(|f| !far(f));
                } else if functions.iter().any(real) {
                    functions.retain(real);
                }
                return Some(Den::Functions(functions, None));
            }
            for (unit, what) in hits {
                match what {
                    What::Var(v) => return Some(Den::Value(self.var(*unit, *v))),
                    What::Macro(v) => {
                        let var = &self.w.file(*unit).vars[*v as usize];
                        if let Ex::Name(other) = &var.value {
                            if full.rsplit('.').next() == Some(other) {
                                continue;
                            }
                            let at = At {
                                file,
                                scope: 0,
                                vars: &[],
                                bind: None,
                            };
                            return Some(
                                self.deeper(Den::No(Why::Deep), || self.lookup(at, other, false)),
                            );
                        }
                        let at = At {
                            file: *unit,
                            scope: 0,
                            vars: &[],
                            bind: None,
                        };
                        return Some(self.deeper(Den::No(Why::Deep), || self.ex(at, &var.value)));
                    }
                    _ => {}
                }
            }
        }
        self.pick_type(file, hits, full)
    }

    fn pick_type(&self, file: u32, hits: &[(u32, &'p What)], full: &str) -> Option<Den> {
        let classes = hits.iter().filter_map(|(unit, what)| match what {
            What::Class(item) => Some(Id {
                unit: *unit,
                item: *item,
            }),
            _ => None,
        });
        let path = &self.w.units[file as usize].path;
        let score = |id: &Id| {
            let class = self.w.class(*id);
            (
                !class.forward,
                !class.special,
                near(path, &self.w.units[id.unit as usize].path),
            )
        };
        if let Some(mut class) = classes.max_by_key(score) {
            let alias = hits.iter().any(|h| matches!(h.1, What::Alias(..)));
            if self.w.class(class).forward && !alias {
                // Only announced here: the class itself may be further.
                let own = &self.w.units[class.unit as usize].classes[class.item as usize].path;
                let all = self.w.names.get(own).map_or(&[][..], |v| v);
                let all = all.iter().filter_map(|e| {
                    match &self.w.file(e.file).names[e.index as usize].what {
                        What::Class(item) => Some(Id {
                            unit: e.file,
                            item: *item,
                        }),
                        _ => None,
                    }
                });
                class = all.max_by_key(score).unwrap_or(class);
            }
            if !alias && self.w.class(class).forward {
                // Announced everywhere, written nowhere: somebody else's.
                let path = &self.w.units[class.unit as usize].classes[class.item as usize].path;
                return Some(Den::Type(Ty::Lib(path.clone(), Arc::new([])), None));
            }
            if !self.w.class(class).forward {
                return Some(Den::Type(Ty::Class(class, Arc::new([])), None));
            }
        }
        for (unit, what) in hits {
            match what {
                What::Alias(ty, vars, item) => {
                    let id = Id {
                        unit: *unit,
                        item: *item,
                    };
                    let at = At {
                        file: *unit,
                        scope: self.w.class(id).scope,
                        vars,
                        bind: None,
                    };
                    if let Type::Named(path) = &**ty {
                        if let Den::Space(space) =
                            self.deeper(Den::No(Why::Deep), || self.path(at, path, true))
                        {
                            return Some(Den::Space(space));
                        }
                    }
                    let v = self.deeper(no(Why::Deep), || self.ty(at, ty));
                    return Some(Den::Type(v.ty, Some(id)));
                }
                What::Space => return Some(Den::Space(full.into())),
                _ => {}
            }
        }
        None
    }

    /// `kind`: a type is wanted.
    fn lookup(&self, at: At<'_>, name: &Name, kind: bool) -> Den {
        if at.vars.contains(name) {
            return Den::Type(Ty::Var(name.clone()), None);
        }
        if let Some(bind) = at.bind {
            if let Some(i) = bind.names.iter().position(|n| n == name) {
                return bind.args[i].clone();
            }
        }
        let key = (at.file, at.scope, name.clone(), kind);
        if let Some(den) = self.free.borrow().get(&key) {
            return den.clone();
        }
        let before = self.cut.replace(false);
        let den = self.find(at, name, kind);
        if self.cut.get() {
            self.brief.borrow_mut().push(Brief::Free(key.clone()));
        }
        self.free.borrow_mut().insert(key, den.clone());
        self.cut.set(before | self.cut.get());
        den
    }

    /// `A` of `A::b`: seldom something a base nobody described holds.
    fn outer(&self, at: At<'_>, name: &Name) -> Den {
        match self.lookup(at, name, true) {
            Den::Lib(full, _) if full != *name => lib(name.clone()),
            den => den,
        }
    }

    fn whats(&self, file: u32, scope: u32, name: &Name) -> Vec<&'p What> {
        let list = self.w.inner[file as usize].get(&(scope, name.clone()));
        let names = &self.w.file(file).names;
        list.map_or(Vec::new(), |l| {
            l.iter().map(|i| &names[*i as usize].what).collect()
        })
    }

    fn find(&self, at: At<'_>, name: &Name, kind: bool) -> Den {
        let file = self.w.file(at.file);
        let mut scope = at.scope;
        let mut beyond = None;
        loop {
            let here = &file.scopes[scope as usize];
            match here.place {
                Place::Function(f) => {
                    let whats = self.whats(at.file, scope, name);
                    if whats.iter().any(|w| matches!(w, What::Param)) {
                        return Den::Type(Ty::Var(name.clone()), None);
                    }
                    let hits: Vec<_> = whats.into_iter().map(|w| (at.file, w)).collect();
                    if let Some(den) = self.pick(at.file, &hits, kind, name) {
                        return den;
                    }
                    for using in file.usings.iter().filter(|u| u.scope == scope) {
                        if let Some(den) = self.through(at.file, &here.path, using, name, kind, 0) {
                            return den;
                        }
                    }
                    let func = &file.functions[f as usize];
                    let id = Id {
                        unit: at.file,
                        item: f,
                    };
                    if let Some(class) = self.owner(id) {
                        if let Some(den) = self.in_class(at, class, name, kind, &mut beyond) {
                            return den;
                        }
                        // The namespaces and classes around it.
                        let mut path: &str = &self.w.file(class.unit).scopes
                            [self.w.class(class).scope as usize]
                            .path;
                        while let Some((up, _)) = path.rsplit_once('.') {
                            if let Some(den) = self.within(at.file, up, name, kind, 0) {
                                return den;
                            }
                            path = up;
                        }
                    } else if let Some(owner) = &func.owner {
                        // `Demo::f`: the body stands in the namespace its
                        // name is written with, though no scope says so.
                        let owner = owner.clone();
                        let mut path: &str = &owner;
                        loop {
                            if let Some(den) = self.within(at.file, path, name, kind, 0) {
                                return den;
                            }
                            match path.rsplit_once('.') {
                                Some((up, _)) => path = up,
                                None => break,
                            }
                        }
                    }
                    if let Some(host) = &func.host {
                        let up = At {
                            scope: here.up,
                            ..at
                        };
                        if let Den::Type(Ty::Class(class, _), _) = self.lookup(up, host, true) {
                            if let Some(den) = self.in_class(at, class, name, kind, &mut beyond) {
                                return den;
                            }
                        }
                    }
                }
                Place::Class(c) => {
                    let class = Id {
                        unit: at.file,
                        item: c,
                    };
                    if let Some(den) = self.in_class(at, class, name, kind, &mut beyond) {
                        return den;
                    }
                }
                Place::Space | Place::File => {
                    if let Some(den) = self.within(at.file, &here.path, name, kind, 0) {
                        return den;
                    }
                }
            }
            if scope == 0 {
                break;
            }
            scope = here.up;
        }
        if let (Some(id), false) = (self.w.stamped.get(name), kind) {
            return Den::Functions(vec![*id], None);
        }
        let apart =
            loud(name) || self.w.typed.contains(name) || !kind && self.w.loose.contains(name);
        if apart && !self.w.known.contains(name) {
            return lib(name.clone());
        }
        match beyond {
            Some(Ty::Lib(base, _)) if !self.w.known.contains(name) || !kind => {
                return lib(self.lent(&base, name));
            }
            Some(Ty::Var(_)) => return Den::No(Why::Parameter),
            _ => {}
        }
        self.absent(at.file, name)
    }

    /// The base nobody described may hold `name`: it does when objects of a library are asked for it.
    fn lent(&self, base: &Name, name: &Name) -> Name {
        if self.w.held.contains(name) {
            join(base, name)
        } else {
            name.clone()
        }
    }

    /// A name no file of the project gives.
    fn absent(&self, file: u32, name: &Name) -> Den {
        if name.starts_with("__builtin_")
            || name.starts_with("__sync_")
            || name.starts_with("__atomic_")
        {
            return lib(name.clone());
        }
        if self.w.known.contains(name) || self.w.library(file) {
            return Den::No(Why::Name);
        }
        lib(name.clone())
    }

    /// The class `f` belongs to, in its body or outside.
    fn owner(&self, f: Id) -> Option<Id> {
        let func = self.w.func(f);
        let owner = func.owner.as_ref()?;
        if self.w.settled {
            return self.w.owners.get(&f).copied();
        }
        if let Some(known) = self.owned.borrow().get(&f) {
            return *known;
        }
        self.owned.borrow_mut().insert(f, None);
        let up = self.w.file(f.unit).scopes[func.scope as usize].up;
        let mut at = At {
            file: f.unit,
            scope: up,
            vars: &[],
            bind: None,
        };
        let mut den = None;
        for part in owner.split('.') {
            den = Some(match den {
                None => self.lookup(at, &part.into(), true),
                Some(den) => self.member(&mut at, den, &part.into(), Via::Scope, true),
            });
        }
        let class = match den {
            Some(Den::Type(Ty::Class(id, _), _)) => Some(id),
            _ => None,
        };
        self.owned.borrow_mut().insert(f, class);
        class
    }

    /// The class around the code at `scope`, and the method.
    fn this(&self, file: u32, mut scope: u32) -> Option<(Id, Option<Id>)> {
        let scopes = &self.w.file(file).scopes;
        loop {
            let here = &scopes[scope as usize];
            match here.place {
                Place::Function(f) => {
                    let id = Id {
                        unit: file,
                        item: f,
                    };
                    if let Some(class) = self.owner(id) {
                        return Some((class, Some(id)));
                    }
                    if let Some(host) = &self.w.func(id).host {
                        let at = At {
                            file,
                            scope: here.up,
                            vars: &[],
                            bind: None,
                        };
                        if let Den::Type(Ty::Class(class, _), _) = self.lookup(at, host, true) {
                            return Some((class, None));
                        }
                    }
                    if let Place::Class(c) = scopes[here.up as usize].place {
                        return Some((
                            Id {
                                unit: file,
                                item: c,
                            },
                            Some(id),
                        ));
                    }
                }
                Place::Class(c) => {
                    return Some((
                        Id {
                            unit: file,
                            item: c,
                        },
                        None,
                    ))
                }
                _ => {}
            }
            if scope == 0 {
                return None;
            }
            scope = here.up;
        }
    }

    fn in_class(
        &self,
        at: At<'_>,
        class: Id,
        name: &Name,
        kind: bool,
        beyond: &mut Option<Ty>,
    ) -> Option<Den> {
        if self
            .whats(class.unit, self.w.class(class).scope, name)
            .iter()
            .any(|w| matches!(w, What::Param))
        {
            return Some(Den::Type(Ty::Var(name.clone()), None));
        }
        let args: Vec<Ty> = self
            .w
            .class(class)
            .vars
            .iter()
            .map(|v| Ty::Var(v.clone()))
            .collect();
        let fixed = self
            .this(at.file, at.scope)
            .and_then(|t| t.1)
            .is_some_and(|f| self.w.func(f).constant);
        let object = V {
            ty: Ty::Class(class, args.into()),
            fixed,
            left: true,
        };
        match self.of_class(&object, name, kind) {
            Den::No(Why::Member) => self.injected(class, name, 0).map(|t| Den::Type(t, None)),
            Den::No(Why::LibraryResult) => {
                if beyond.is_none() {
                    *beyond = self.beyond(class);
                }
                self.injected(class, name, 0).map(|t| Den::Type(t, None))
            }
            Den::No(Why::Parameter) => {
                beyond.get_or_insert(Ty::Var("".into()));
                None
            }
            den => Some(den),
        }
    }

    /// A class knows its bases by their short names.
    fn injected(&self, class: Id, name: &Name, depth: u32) -> Option<Ty> {
        self.bases(class).iter().find_map(|base| {
            let Ty::Class(id, _) = base else { return None };
            let decl = &self.w.units[id.unit as usize].classes[id.item as usize];
            if decl.name == *name {
                return Some(base.clone());
            }
            (depth < 8 && *id != class)
                .then(|| self.injected(*id, name, depth + 1))
                .flatten()
        })
    }

    /// The first base nobody described.
    fn beyond(&self, class: Id) -> Option<Ty> {
        match &*self.held(class, &"".into())? {
            Held::Beyond(ty) => Some(ty.clone()),
            _ => None,
        }
    }

    // Members.

    fn held(&self, class: Id, name: &Name) -> Option<Rc<Held<'p>>> {
        let key = (class, name.clone());
        if let Some(found) = self.members.borrow().get(&key) {
            return found.clone();
        }
        self.members.borrow_mut().insert(key.clone(), None);
        let before = self.cut.replace(false);
        let found = Rc::new(self.deeper(Held::Nothing, || self.hold(class, name)));
        if self.cut.get() {
            self.brief
                .borrow_mut()
                .push(Brief::Member(key.0, key.1.clone()));
        }
        self.cut.set(before | self.cut.get());
        self.members.borrow_mut().insert(key, Some(found.clone()));
        Some(found)
    }

    fn bases(&self, class: Id) -> Rc<Vec<Ty>> {
        if let Some(known) = self.bases.borrow().get(&class) {
            return known.clone();
        }
        self.bases.borrow_mut().insert(class, Rc::default());
        let decl = self.w.class(class);
        // The names of the class itself do not count yet.
        let up = self.w.file(class.unit).scopes[decl.scope as usize].up;
        let at = At {
            file: class.unit,
            scope: up,
            vars: &decl.vars,
            bind: None,
        };
        let list: Rc<Vec<Ty>> = Rc::new(decl.bases.iter().map(|b| self.ty(at, b).ty).collect());
        self.bases.borrow_mut().insert(class, list.clone());
        list
    }

    fn hold(&self, class: Id, name: &Name) -> Held<'p> {
        let decl = self.w.class(class);
        let file = self.w.file(class.unit);
        let own = self.whats(class.unit, decl.scope, name);
        let lifted = file
            .usings
            .iter()
            .any(|u| u.scope == decl.scope && u.name == *name);
        if !own.is_empty() && !lifted {
            return Held::Found(Found {
                file: class.unit,
                whats: own,
                args: Vec::new(),
            });
        }
        let mut beyond = None;
        for base in self.bases(class).iter().cloned() {
            match base {
                Ty::Class(id, args) if id != class => match self.held(id, name).as_deref() {
                    Some(Held::Found(found)) => {
                        let map = self
                            .w
                            .class(id)
                            .vars
                            .iter()
                            .cloned()
                            .zip(args.iter().cloned());
                        let map: Vec<_> = map.collect();
                        let mut args: Vec<_> = found
                            .args
                            .iter()
                            .map(|a| (a.0.clone(), self.subst(&a.1, &map)))
                            .collect();
                        args.extend(map);
                        let mut whats = found.whats.clone();
                        if found.file == class.unit {
                            whats.extend(&own);
                        }
                        return Held::Found(Found {
                            file: found.file,
                            whats,
                            args,
                        });
                    }
                    Some(Held::Beyond(ty)) => {
                        let map: Vec<_> = self
                            .w
                            .class(id)
                            .vars
                            .iter()
                            .cloned()
                            .zip(args.iter().cloned())
                            .collect();
                        beyond = beyond.or_else(|| Some(self.subst(ty, &map)));
                    }
                    _ => {}
                },
                Ty::Var(name) => beyond = beyond.or(Some(Ty::Var(name))),
                Ty::Lib(name, args) => beyond = beyond.or(Some(Ty::Lib(name, args))),
                Ty::No(Why::Parameter) => beyond = beyond.or(Some(Ty::Var("".into()))),
                _ => {}
            }
        }
        if !own.is_empty() {
            return Held::Found(Found {
                file: class.unit,
                whats: own,
                args: Vec::new(),
            });
        }
        match beyond {
            Some(ty) => Held::Beyond(ty),
            None => Held::Nothing,
        }
    }

    /// `No(Member)` when it is not there, `No(LibraryResult)` when a base is not known.
    fn of_class(&self, object: &V, name: &Name, kind: bool) -> Den {
        let Ty::Class(class, args) = &object.ty else {
            return Den::No(Why::Member);
        };
        let decl = self.w.class(*class);
        let Some(held) = self.held(*class, name) else {
            self.cut.set(true);
            return Den::No(Why::Deep);
        };
        let found = match &*held {
            Held::Found(found) => found,
            Held::Beyond(base @ Ty::Var(_)) => {
                // `template <class T> class Nice : public T`
                let map: Vec<_> = decl
                    .vars
                    .iter()
                    .cloned()
                    .zip(args.iter().cloned())
                    .collect();
                let base = self.subst(base, &map);
                if !matches!(base, Ty::Class(id, _) if id != *class) {
                    return Den::No(Why::Parameter);
                }
                let object = V {
                    ty: base,
                    ..object.clone()
                };
                return self.deeper(Den::No(Why::Deep), || {
                    self.outside(&object, self.of_class(&object, name, kind), name)
                });
            }
            Held::Beyond(_) => return Den::No(Why::LibraryResult),
            Held::Nothing if decl.forward => return Den::No(Why::LibraryResult),
            Held::Nothing => return Den::No(Why::Member),
        };
        let mut map: Vec<(Name, Ty)> = decl
            .vars
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        if !found.args.is_empty() {
            map = found
                .args
                .iter()
                .map(|a| (a.0.clone(), self.subst(&a.1, &map)))
                .collect();
        }
        let hits: Vec<_> = found.whats.iter().map(|w| (found.file, *w)).collect();
        match self.pick(found.file, &hits, kind, "") {
            Some(Den::Functions(list, _)) => Den::Functions(
                list,
                Some(Rc::new(Own {
                    args: map,
                    object: object.clone(),
                })),
            ),
            Some(Den::Value(v)) => {
                let fixed = v.fixed || object.fixed;
                Den::Value(V {
                    ty: self.subst(&v.ty, &map),
                    fixed,
                    left: true,
                })
            }
            Some(Den::Type(ty, alias)) => Den::Type(self.subst(&ty, &map), alias),
            Some(other) => other,
            None => Den::No(Why::Member),
        }
    }

    fn member(&self, at: &mut At<'_>, of: Den, name: &Name, via: Via, kind: bool) -> Den {
        match of {
            Den::Space(path) => match self.within(at.file, &path, name, kind, 0) {
                Some(den) => den,
                None => {
                    let full = join(&path, name);
                    let own = self
                        .w
                        .names
                        .get(&path)
                        .is_some_and(|l| l.iter().any(|e| !self.w.library(e.file)));
                    if own && !self.w.blind(at.file) {
                        Den::No(Why::Name)
                    } else {
                        lib(full)
                    }
                }
            },
            Den::Type(ty, _) => match &ty {
                Ty::Class(id, args) => {
                    let decl = self.w.class(*id);
                    if decl.vars.is_empty() || !args.is_empty() {
                        let object = made(ty.clone());
                        return self.outside(&object, self.of_class(&object, name, kind), name);
                    }
                    let args: Vec<Ty> = decl.vars.iter().map(|v| Ty::Var(v.clone())).collect();
                    let object = made(Ty::Class(*id, args.into()));
                    self.outside(&object, self.of_class(&object, name, kind), name)
                }
                Ty::Lib(class, args) => Den::Lib(join(class, name), args.clone()),
                Ty::Var(_) | Ty::Of(..) => Den::No(Why::Parameter),
                Ty::No(why) => Den::No(*why),
                _ => Den::No(Why::Member),
            },
            Den::Value(v) => {
                let object = match (via, &v.ty) {
                    (Via::Arrow, _) => self.arrow(&v),
                    (_, Ty::Ptr(..)) if via == Via::Unsure => self.deref(&v),
                    _ => v,
                };
                match &object.ty {
                    Ty::Class(..) => {
                        self.outside(&object, self.of_class(&object, name, kind), name)
                    }
                    Ty::Lib(class, args) => Den::Lib(join(class, name), args.clone()),
                    Ty::Var(_) | Ty::Of(..) => Den::No(Why::Parameter),
                    Ty::No(why) => Den::No(*why),
                    _ => Den::No(Why::Member),
                }
            }
            Den::Functions(..) => Den::No(Why::Expression),
            Den::Lib(path, args) => match via {
                Via::Scope => lib(join(&path, name)),
                _ => match self.kept(&path, &args) {
                    Ty::No(why) => Den::No(why),
                    ty => self.member(at, Den::Value(made(ty)), name, via, kind),
                },
            },
            Den::No(why) => Den::No(why),
        }
    }

    /// What a function nobody described returns: `QString s = box.text();` tells it.
    fn kept(&self, name: &Name, args: &[Ty]) -> Ty {
        let last = || self.w.kept.get(name.rsplit('.').next().unwrap_or(""));
        let Some(ty) = self.w.kept.get(name).or_else(last) else {
            return Ty::No(Why::LibraryResult);
        };
        let holes: Vec<_> = args
            .iter()
            .enumerate()
            .map(|(i, a)| (hole(i), a.clone()))
            .collect();
        match self.subst(ty, &holes) {
            Ty::Var(_) => Ty::No(Why::LibraryResult),
            ty => ty,
        }
    }

    /// Is every class around the code at `scope` known, bases included?
    fn alone(&self, file: u32, mut scope: u32) -> bool {
        if let Some((class, _)) = self.this(file, scope) {
            return self.whole(class, 0);
        }
        let known = self.w.file(file);
        while scope != 0 {
            let here = &known.scopes[scope as usize];
            if let Place::Function(f) = here.place {
                let func = &known.functions[f as usize];
                if func.owner.is_some() || func.host.is_some() {
                    return false;
                }
            }
            scope = here.up;
        }
        true
    }

    fn whole(&self, class: Id, depth: u32) -> bool {
        let base =
            |b: &Ty| matches!(b, Ty::Class(id, _) if *id != class && self.whole(*id, depth + 1));
        depth < 12 && !self.w.class(class).forward && self.bases(class).iter().all(base)
    }

    /// The variables of `file` that say what a library returned.
    fn votes(&self, file: u32) -> Votes {
        let known = self.w.file(file);
        let mut out = Votes::default();
        for site in &known.sites {
            match &site.callee {
                Ex::Name(name)
                    if !site.builds
                        && !self.w.loose.contains(name)
                        && self.alone(file, site.scope) =>
                {
                    out.loose.push(name.clone());
                }
                Ex::Member(of, name, _) if !self.w.held.contains(name) => {
                    let at = At {
                        file,
                        scope: site.scope,
                        vars: &[],
                        bind: None,
                    };
                    let known = **of != Ex::This && matches!(self.callee(at, site), Den::Lib(..));
                    if known {
                        out.held.push(name.clone());
                    }
                }
                _ => {}
            }
            self.settle();
        }
        for var in &known.vars {
            let at = At {
                file,
                scope: var.scope,
                vars: &[],
                bind: None,
            };
            let (name, args) = match &var.value {
                _ if var.ty == Type::No || holds_auto(&var.ty) => continue,
                Ex::Site(i) => {
                    let site = &known.sites[*i as usize];
                    let at = At {
                        scope: site.scope,
                        ..at
                    };
                    match self.callee(at, site) {
                        Den::Lib(name, of) if !site.builds && !self.w.typed.contains(&name) => {
                            let types: Arc<[Ty]> =
                                site.types.iter().map(|t| self.ty(at, t).ty).collect();
                            (name, if types.is_empty() { of } else { types })
                        }
                        _ => continue,
                    }
                }
                value @ Ex::Member(..) => match self.ex(at, value) {
                    Den::Lib(name, of) => (name, of),
                    _ => continue,
                },
                _ => continue,
            };
            let ty = self.ty(at, &var.ty).ty;
            let core = match &ty {
                Ty::Ptr(inner, _) => &**inner,
                other => other,
            };
            if matches!(core, Ty::Lib(..) | Ty::Class(..)) {
                let same = args
                    .iter()
                    .enumerate()
                    .filter(|a| *a.1 == ty)
                    .map(|a| a.0)
                    .collect();
                out.kept.push((name, ty, same));
            }
            self.settle();
        }
        out
    }

    /// Members of a base nobody described are named after it.
    fn outside(&self, object: &V, den: Den, name: &Name) -> Den {
        match (&den, &object.ty) {
            // The description leaves some bases out.
            (Den::No(Why::Member), Ty::Class(id, _)) if self.w.library(id.unit) => {
                let path = &self.w.units[id.unit as usize].classes[id.item as usize].path;
                lib(join(path, name))
            }
            (Den::No(Why::LibraryResult), Ty::Class(id, _)) => match self.beyond(*id) {
                Some(Ty::Lib(base, args)) => Den::Lib(join(&base, name), args),
                _ => den,
            },
            _ => den,
        }
    }

    /// `ty` with its parameters replaced.
    fn subst(&self, ty: &Ty, map: &[(Name, Ty)]) -> Ty {
        if map.is_empty() {
            return ty.clone();
        }
        let all = |args: &[Ty]| {
            args.iter()
                .map(|a| self.subst(a, map))
                .collect::<Arc<[Ty]>>()
        };
        match ty {
            Ty::Var(name) => map
                .iter()
                .find(|m| m.0 == *name)
                .map_or_else(|| ty.clone(), |m| m.1.clone()),
            Ty::Class(id, args) if !args.is_empty() => Ty::Class(*id, all(args)),
            Ty::Lib(id, args) if !args.is_empty() => Ty::Lib(id.clone(), all(args)),
            Ty::Ptr(inner, fixed) => Ty::Ptr(self.subst(inner, map).into(), *fixed),
            Ty::Fun(ret, params) => Ty::Fun(self.subst(ret, map).into(), all(params)),
            Ty::Of(rule, args) => self.computed(*rule, all(args)),
            _ => ty.clone(),
        }
    }

    /// Types the description of a library asks to compute.
    fn computed(&self, rule: Rule, args: Arc<[Ty]>) -> Ty {
        let Some(last) = args.last() else {
            return Ty::No(Why::Expression);
        };
        if matches!(last, Ty::Var(_) | Ty::Of(..)) {
            return Ty::Of(rule, args);
        }
        match rule {
            Rule::Begin => match last {
                Ty::Class(..) => self.method(&made(last.clone()), "begin", &[]).ty,
                other => other.clone(),
            },
            Rule::Pointee => self.deref(&made(last.clone())).ty,
            Rule::Result => match last {
                Ty::Fun(ret, _) => (**ret).clone(),
                Ty::Ptr(inner, _) => match &**inner {
                    Ty::Fun(ret, _) => (**ret).clone(),
                    _ => Ty::No(Why::Expression),
                },
                Ty::Lambda(f) => self.result(*f).ty,
                _ => Ty::No(Why::Expression),
            },
            Rule::Part => match (&args[0], last) {
                (Ty::Number(n), Ty::Class(_, parts)) => {
                    let i = n.parse::<usize>().ok();
                    let alike = i.is_none() && parts.windows(2).all(|w| w[0] == w[1]);
                    let i = if alike { Some(0) } else { i };
                    // Every part of an array is alike.
                    let list = parts.len() == 2 && matches!(parts[1], Ty::Number(_));
                    let part = i.and_then(|i| parts.get(if list { 0 } else { i }));
                    part.cloned().unwrap_or(Ty::No(Why::Parameter))
                }
                (Ty::Var(_), _) => Ty::Of(rule, args.clone()),
                (_, Ty::No(why)) => Ty::No(*why),
                _ => Ty::No(Why::Parameter),
            },
        }
    }

    fn arrow(&self, v: &V) -> V {
        let mut v = v.clone();
        for _ in 0..6 {
            match &v.ty {
                Ty::Class(..) => match self.of_class(&v, &"operator->".into(), false) {
                    Den::Functions(list, own) => {
                        v = self.invoke(&list, own.as_deref(), &[], &[], false).1
                    }
                    Den::No(Why::Member) => return no(Why::Member),
                    Den::No(why) => return no(why),
                    _ => return no(Why::Expression),
                },
                Ty::Lib(_, args) if args.len() == 1 => {
                    return V {
                        ty: args[0].clone(),
                        fixed: false,
                        left: true,
                    }
                }
                Ty::Lib(..) => return no(Why::LibraryResult),
                _ => return self.deref(&v),
            }
        }
        no(Why::Deep)
    }

    fn deref(&self, v: &V) -> V {
        match &v.ty {
            Ty::Ptr(inner, fixed) => V {
                ty: (**inner).clone(),
                fixed: *fixed,
                left: true,
            },
            Ty::Fun(..) | Ty::Lambda(_) => v.clone(),
            Ty::Class(..) => self.method(v, "operator*", &[]),
            Ty::Lib(_, args) if args.len() == 1 => V {
                ty: args[0].clone(),
                fixed: false,
                left: true,
            },
            Ty::Lib(..) => no(Why::LibraryResult),
            Ty::Var(_) => no(Why::Parameter),
            Ty::No(why) => no(*why),
            Ty::Of(..) => no(Why::Parameter),
            Ty::Plain(_) | Ty::Number(_) => no(Why::Expression),
        }
    }

    /// What `v.name(args)` returns.
    fn method(&self, v: &V, name: &str, args: &[V]) -> V {
        match self.of_class(v, &name.into(), false) {
            Den::Functions(list, own) => self.invoke(&list, own.as_deref(), &[], args, false).1,
            Den::No(why) => no(why),
            _ => no(Why::Expression),
        }
    }

    fn index(&self, v: &V, by: V) -> V {
        match &v.ty {
            Ty::Class(..) => self.method(v, "operator[]", &[by]),
            Ty::Lib(_, args) if args.len() == 2 => V {
                ty: args[1].clone(),
                fixed: false,
                left: true,
            },
            _ => self.deref(v),
        }
    }

    fn elem(&self, v: &V) -> V {
        match &v.ty {
            Ty::Class(..) => {
                let it = self.method(v, "begin", &[]);
                match it.ty {
                    Ty::No(why) => no(why),
                    _ => self.deref(&it),
                }
            }
            _ => self.deref(v),
        }
    }

    /// Part `i` of `auto [a, b]`.
    fn part(&self, v: &V, i: usize) -> V {
        match &v.ty {
            Ty::Class(id, args) => {
                let decl = self.w.class(*id);
                let file = self.w.file(id.unit);
                let name = &self.w.units[id.unit as usize].classes[id.item as usize].name;
                if &**name == "tuple" {
                    return args.get(i).map_or(no(Why::Parameter), |t| V {
                        ty: t.clone(),
                        fixed: v.fixed,
                        left: true,
                    });
                }
                let mut fields = file
                    .names
                    .iter()
                    .filter(|n| n.scope == decl.scope && matches!(n.what, What::Var(_)));
                match fields.nth(i) {
                    Some(field) => match self.of_class(v, &field.name, false) {
                        Den::Value(v) => v,
                        _ => no(Why::Expression),
                    },
                    None => no(Why::Expression),
                }
            }
            Ty::Ptr(..) => self.deref(v),
            Ty::Lib(..) => no(Why::LibraryResult),
            Ty::Var(_) => no(Why::Parameter),
            Ty::No(why) => no(*why),
            _ => no(Why::Expression),
        }
    }

    // Types.

    fn ty(&self, at: At<'_>, ty: &Type) -> V {
        match ty {
            Type::No | Type::Auto => no(Why::Expression),
            Type::Number(n) => made(Ty::Number(n.clone())),
            Type::Named(path) => match self.path(at, path, true) {
                Den::Type(ty, _) => made(ty),
                Den::Lib(name, _) => {
                    let args = path.parts.last().map_or(&[][..], |p| &p.1);
                    if let (Some(plain), true) = (
                        number(name.rsplit('.').next().unwrap_or("")),
                        args.is_empty(),
                    ) {
                        return self::plain(plain);
                    }
                    made(Ty::Lib(
                        name,
                        args.iter().map(|a| self.ty(at, a).ty).collect(),
                    ))
                }
                Den::No(why) => no(why),
                Den::Value(_) | Den::Functions(..) | Den::Space(_) => no(Why::Name),
            },
            Type::Local(item) => made(Ty::Class(
                Id {
                    unit: at.file,
                    item: *item,
                },
                Arc::new([]),
            )),
            Type::Const(inner) => V {
                fixed: true,
                ..self.ty(at, inner)
            },
            Type::Ref(inner, right) => V {
                left: !right,
                ..self.ty(at, inner)
            },
            Type::Ptr(inner) => {
                let v = self.ty(at, inner);
                made(Ty::Ptr(v.ty.into(), v.fixed))
            }
            Type::Fun(ret, params) => {
                let params = params.iter().map(|p| self.ty(at, p).ty).collect();
                made(Ty::Fun(self.ty(at, ret).ty.into(), params))
            }
            Type::Of(ex) => match self.ex(at, ex) {
                Den::Value(v) => v,
                Den::No(why) => no(why),
                _ => no(Why::Expression),
            },
            Type::Pack(inner) => self.ty(at, inner),
        }
    }

    fn path(&self, at: At<'_>, path: &Path, kind: bool) -> Den {
        let mut at = at;
        let mut den: Option<Den> = None;
        let last = path.parts.len() - 1;
        if let ([(name, args)], true) = (path.parts.as_slice(), self.w.library(at.file)) {
            let rule = match &**name {
                "__pointee" => Some(Rule::Pointee),
                "__result" => Some(Rule::Result),
                "__part" => Some(Rule::Part),
                "__begin" => Some(Rule::Begin),
                _ => None,
            };
            if let Some(rule) = rule {
                let args = args.iter().map(|a| self.ty(at, a).ty).collect();
                return Den::Type(self.computed(rule, args), None);
            }
        }
        let first = &path.parts[0].0;
        if last > 0
            && loud(first)
            && !matches!(self.lookup(at, first, true), Den::Type(..) | Den::Space(_))
        {
            // `EXPORT ::a::B f();`
            let rest = Path {
                global: true,
                parts: path.parts[1..].to_vec(),
            };
            let den = self.path(at, &rest, kind);
            if matches!(den, Den::Type(..)) {
                return den;
            }
        }
        for (i, (name, args)) in path.parts.iter().enumerate() {
            let kind = kind || i < last;
            if let (0, true, Some(plain)) = (last, kind, number(name)) {
                // `uint8_t` keeps its name when nobody defines it.
                if matches!(name.as_bytes().last(), Some(b't'))
                    && plain.as_bytes() != name.as_bytes()
                {
                    let found = self.lookup(at, name, true);
                    if !matches!(found, Den::Lib(..) | Den::No(_)) {
                        return found;
                    }
                }
                return Den::Type(Ty::Plain(plain.into()), None);
            }
            let next = match den {
                None if path.global => match self.within(at.file, "", name, kind, 0) {
                    Some(den) => den,
                    None => self.absent(at.file, name),
                },
                None if last > 0 => self.outer(at, name),
                None => self.lookup(at, name, kind),
                Some(den) => self.member(&mut at, den, name, Via::Scope, kind),
            };
            den = Some(if args.is_empty() {
                next
            } else {
                self.given(at, next, args)
            });
        }
        den.unwrap_or(Den::No(Why::Name))
    }

    /// `next<args>`
    fn given(&self, at: At<'_>, next: Den, args: &[Type]) -> Den {
        let eval = || args.iter().map(|a| self.ty(at, a).ty).collect::<Vec<_>>();
        match next {
            Den::Type(Ty::Class(id, old), None) if old.is_empty() => {
                let mut args = eval();
                // `vector<int>` leaves its allocator out.
                for name in self.w.class(id).vars.iter().skip(args.len()) {
                    args.push(Ty::Var(name.clone()));
                }
                Den::Type(Ty::Class(id, args.into()), None)
            }
            Den::Type(ty, Some(alias)) => {
                let names = &self.w.file(alias.unit).names;
                let vars = names.iter().find_map(|n| match &n.what {
                    What::Alias(_, vars, item) if *item == alias.item => Some(vars),
                    _ => None,
                });
                let map: Vec<_> = vars
                    .map_or(&[][..], |v| v)
                    .iter()
                    .cloned()
                    .zip(eval())
                    .collect();
                Den::Type(self.subst(&ty, &map), Some(alias))
            }
            Den::Type(Ty::Lib(name, _), alias) => Den::Type(Ty::Lib(name, eval().into()), alias),
            other => other,
        }
    }

    fn var(&self, file: u32, index: u32) -> V {
        let key = (file, index);
        if let Some(known) = self.vars.borrow().get(&key) {
            return known.clone().unwrap_or_else(|| {
                self.cut.set(true);
                no(Why::Deep)
            });
        }
        self.vars.borrow_mut().insert(key, None);
        let before = self.cut.replace(false);
        let v = self.deeper(no(Why::Deep), || self.var_of(file, index));
        self.vars.borrow_mut().insert(key, Some(v.clone()));
        if self.cut.get() {
            self.brief.borrow_mut().push(Brief::Var(file, index));
        }
        self.cut.set(before | self.cut.get());
        v
    }

    fn var_of(&self, file: u32, index: u32) -> V {
        let var = &self.w.file(file).vars[index as usize];
        let at = At {
            file,
            scope: var.scope,
            vars: &[],
            bind: None,
        };
        let from_value = || match self.ex(at, &var.value) {
            Den::Value(v) => v,
            Den::Functions(list, _) => made(Ty::Fun(self.result(list[0]).ty.into(), Arc::new([]))),
            Den::Lib(name, args) => made(self.kept(&name, &args)),
            Den::No(why) => no(why),
            Den::Type(..) | Den::Space(_) => no(Why::Expression),
        };
        if holds_auto(&var.ty) {
            let v = match &var.value {
                Ex::No => self.received(file, var.scope, index),
                _ => from_value(),
            };
            let fixed = match &var.ty {
                Type::Const(_) => true,
                Type::Ref(inner, _) => v.fixed || matches!(**inner, Type::Const(_)),
                _ => false,
            };
            return V {
                ty: v.ty,
                fixed,
                left: true,
            };
        }
        if var.ty == Type::No {
            return V {
                left: true,
                ..from_value()
            };
        }
        let v = self.ty(at, &var.ty);
        if let (Ty::Class(id, args), Ex::Site(_)) = (&v.ty, &var.value) {
            // `std::lock_guard guard(mutex)`: the arguments are deduced.
            if args.is_empty() && !self.w.class(*id).vars.is_empty() {
                return V {
                    left: true,
                    fixed: v.fixed,
                    ..from_value()
                };
            }
        }
        // `A` of `enum E { A }` is a value, not a place.
        let constant = match &var.ty {
            Type::Local(class) => {
                let decl = &self.w.units[file as usize].classes[*class as usize];
                decl.op == Op::Enum && self.w.file(file).classes[*class as usize].scope == var.scope
            }
            _ => false,
        };
        V {
            left: !constant,
            ..v
        }
    }

    /// What a lambda gets for `auto x`, from the call it is given to.
    fn received(&self, file: u32, scope: u32, var: u32) -> V {
        let known = self.w.file(file);
        let Place::Function(f) = known.scopes[scope as usize].place else {
            return no(Why::Expression);
        };
        let func = &known.functions[f as usize];
        let at = func.params.iter().position(|p| *p == var);
        let (Some(at), Some((site, place))) = (at, func.passed) else {
            return no(Why::Parameter);
        };
        let site = &known.sites[site as usize];
        let here = At {
            file,
            scope: site.scope,
            vars: &[],
            bind: None,
        };
        let arg = |i: usize| {
            site.args
                .get(i)
                .map_or(no(Why::Expression), |a| self.value(self.ex(here, a)))
        };
        let Den::Functions(list, own) = self.callee(here, site) else {
            return no(Why::Parameter);
        };
        let Some(first) = list
            .iter()
            .copied()
            .find(|f| self.takes(*f, site.args.len(), site.open))
        else {
            return no(Why::Parameter);
        };
        if !self.w.library(first.unit) {
            let params = self.params(first);
            let Some(param) = params.get(place as usize) else {
                return no(Why::Parameter);
            };
            let fun = match &param.ty {
                Ty::Class(_, args) => args.first().cloned(),
                Ty::Ptr(inner, _) => Some((**inner).clone()),
                other => Some(other.clone()),
            };
            return match fun {
                Some(Ty::Fun(_, params)) => {
                    let map = own.as_ref().map_or(&[][..], |o| &o.args);
                    params
                        .get(at)
                        .map_or(no(Why::Parameter), |p| made(self.subst(p, map)))
                }
                _ => no(Why::Parameter),
            };
        }
        let element = |i: usize| {
            let v = arg(i);
            match self.of_class(&v, &"begin".into(), false) {
                Den::Functions(..) => self.elem(&v),
                _ => self.deref(&v),
            }
        };
        let name = &*self.w.units[first.unit as usize].functions[first.item as usize].name;
        match (own, name, at) {
            (Some(own), "and_then" | "transform", 0) => self.deref(&own.object),
            (Some(_), ..) => no(Why::Parameter),
            (None, "visit" | "apply" | "thread" | "async" | "bind" | "invoke" | "call_once", _) => {
                no(Why::Parameter)
            }
            (None, "accumulate" | "reduce", 0)
            | (None, "lower_bound", 1)
            | (None, "upper_bound", 0) => arg(2),
            (None, "transform", 1) => element(2),
            _ => element(0),
        }
    }

    // Functions.

    /// What `f` returns, in terms of its type parameters.
    fn result(&self, f: Id) -> V {
        if let Some(known) = self.results.borrow().get(&f) {
            return known.clone().unwrap_or_else(|| {
                self.cut.set(true);
                no(Why::Deep)
            });
        }
        self.results.borrow_mut().insert(f, None);
        let before = self.cut.replace(false);
        let func = self.w.func(f);
        let at = At {
            file: f.unit,
            scope: func.scope,
            vars: &[],
            bind: None,
        };
        let v = self.deeper(no(Why::Deep), || {
            let open = holds_auto(&func.ret) || func.ret == Type::No;
            if !open {
                return self.ty(at, &func.ret);
            }
            for value in &func.returns {
                if let Den::Value(v) = self.ex(at, value) {
                    if !matches!(v.ty, Ty::No(_)) {
                        return V {
                            left: matches!(func.ret, Type::Ref(..)),
                            ..v
                        };
                    }
                }
            }
            no(Why::Expression)
        });
        self.results.borrow_mut().insert(f, Some(v.clone()));
        if self.cut.get() {
            self.brief.borrow_mut().push(Brief::Result(f));
        }
        self.cut.set(before | self.cut.get());
        v
    }

    fn params(&self, f: Id) -> Rc<Vec<V>> {
        if let Some(known) = self.params.borrow().get(&f) {
            return known.clone();
        }
        let func = self.w.func(f);
        let file = self.w.file(f.unit);
        let at = At {
            file: f.unit,
            scope: func.scope,
            vars: &[],
            bind: None,
        };
        let list = func
            .params
            .iter()
            .map(|p| self.ty(at, &file.vars[*p as usize].ty))
            .collect();
        let list: Rc<Vec<V>> = Rc::new(list);
        self.params.borrow_mut().insert(f, list.clone());
        list
    }

    fn takes(&self, f: Id, count: usize, open: bool) -> bool {
        let func = self.w.func(f);
        let decl = &self.w.units[f.unit as usize].functions[f.item as usize];
        let most = func.params.len();
        let least = most - (func.presets as usize).min(most);
        let endless = decl.flags & flag::VARIADIC != 0 || decl.params.iter().any(|p| p.variadic);
        if decl.flags & flag::MACRO != 0 {
            return endless || count <= most.max(1);
        }
        (count >= least || open) && (count <= most || endless || open)
    }

    /// How far `arg` is from what `f` takes there; `None` when it cannot be given.
    fn distance(&self, f: Id, param: &V, written: &Type, arg: &V) -> Option<u32> {
        let vars = &self.w.func(f).vars;
        if let Type::Ref(inner, right) = written {
            let free = matches!(&param.ty, Ty::Var(n) if vars.contains(n)) || holds_auto(inner);
            if *right && !free && arg.left {
                return None;
            }
            let fixed = matches!(**inner, Type::Const(_));
            if !right && !fixed && !free && (arg.fixed || !arg.left) && !matches!(arg.ty, Ty::No(_))
            {
                return None;
            }
        }
        let taste = match written {
            _ if matches!(arg.ty, Ty::No(_)) => 0,
            Type::Ref(_, true) => u32::from(arg.left),
            Type::Ref(inner, false) => {
                let fixed = matches!(**inner, Type::Const(_));
                2 * u32::from(fixed && (!arg.fixed || !arg.left)) + u32::from(!arg.left)
            }
            _ => 0,
        };
        if is_list(written) && !matches!(arg.ty, Ty::No(_)) && arg.ty != param.ty {
            return None;
        }
        let step = match (&param.ty, &arg.ty) {
            (_, Ty::No(_) | Ty::Var(_) | Ty::Of(..)) => 40,
            (Ty::No(_) | Ty::Of(..), _) => 40,
            (a, b) if a == b => 0,
            (Ty::Var(n), _) if vars.contains(n) => 10,
            // A parameter of the class that nobody gave.
            (Ty::Var(_), _) => 45,
            (Ty::Plain(a), Ty::Plain(b)) => {
                let real = |n: &str| matches!(n, "float" | "double" | "longdouble");
                match (&**a, &**b) {
                    ("double", "float")
                    | ("int", "bool" | "char" | "uchar" | "short" | "ushort") => 12,
                    (a, b) if real(a) == real(b) => 20,
                    _ => 30,
                }
            }
            (Ty::Class(a, _), Ty::Class(b, _)) if a == b => 4,
            (Ty::Class(a, _), Ty::Class(b, _)) => match self.up(*b, *a, 0) {
                Some(steps) => 20 + steps,
                None if self.turns(*b, *a) => self.cast(*b, &param.ty).unwrap_or(60),
                None => return None,
            },
            (Ty::Ptr(..) | Ty::Fun(..), Ty::Class(b, _)) if !self.casts(*b) => return None,
            (Ty::Ptr(..) | Ty::Fun(..), Ty::Class(..)) => 63,
            (Ty::Ptr(a, fixed), Ty::Ptr(b, from)) => {
                if *from && !*fixed {
                    return None;
                }
                let turn = u32::from(fixed != from);
                match (&**a, &**b) {
                    (a, b) if a == b => turn,
                    (Ty::Var(_), _) => 10 + turn,
                    (Ty::Plain(a), _) if &**a == "void" => 35 + turn,
                    (Ty::Class(a, _), Ty::Class(b, _)) if a == b => 4 + turn,
                    (Ty::Class(a, _), Ty::Class(b, _)) => 20 + turn + self.up(*b, *a, 0)?,
                    // `const Json*` is no place for a text.
                    (Ty::No(_) | Ty::Lib(..), Ty::Plain(_)) => 70,
                    (Ty::No(_) | Ty::Lib(..), _) | (_, Ty::No(_) | Ty::Lib(..) | Ty::Var(_)) => 40,
                    _ => return None,
                }
            }
            (Ty::Ptr(..) | Ty::Fun(..), Ty::Plain(b)) => match &**b {
                "null" => 15,
                "int" => 58,
                _ => return None,
            },
            (Ty::Ptr(a, _), Ty::Fun(..) | Ty::Lambda(_)) => match &**a {
                Ty::Fun(..) if matches!(arg.ty, Ty::Lambda(_)) => 45,
                Ty::Fun(..) => 5,
                _ => return None,
            },
            (Ty::Fun(..), Ty::Lambda(_)) => 45,
            (Ty::Plain(a), Ty::Ptr(..)) => match &**a {
                "bool" => 50,
                _ => return None,
            },
            (Ty::Plain(_), Ty::Class(id, _)) => {
                let kind = self.w.units[id.unit as usize].classes[id.item as usize].op;
                if kind == Op::Enum {
                    25
                } else {
                    self.cast(*id, &param.ty).unwrap_or(62)
                }
            }
            (Ty::Plain(_), Ty::Lambda(_)) => return None,
            (Ty::Class(..), Ty::Plain(_) | Ty::Ptr(..)) => 60,
            (Ty::Lib(name, _), Ty::Ptr(of, _))
                if **of == Ty::Plain("char".into()) && texts(name) =>
            {
                60
            }
            // Whether it takes a number or a text, nobody says.
            (Ty::Lib(..), Ty::Plain(_) | Ty::Ptr(..)) => 65,
            _ => 50,
        };
        // Between two conversions of classes, the reference decides nothing.
        Some(step * 4 + if step < 60 { taste } else { 0 })
    }

    /// Has the class an `operator T()`?
    fn casts(&self, class: Id) -> bool {
        if self.w.library(class.unit) {
            return false;
        }
        let path = &self.w.units[class.unit as usize].classes[class.item as usize].path;
        self.w.casts.contains_key(path) || self.beyond(class).is_some()
    }

    /// How far a class is from `to` through one of its own conversions.
    fn cast(&self, class: Id, to: &Ty) -> Option<u32> {
        let path = &self.w.units[class.unit as usize].classes[class.item as usize].path;
        let steps = self.w.casts.get(path)?.iter().map(|(file, scope, ty)| {
            let made = self
                .ty(
                    At {
                        file: *file,
                        scope: *scope,
                        vars: &[],
                        bind: None,
                    },
                    ty,
                )
                .ty;
            match (&made, to) {
                (a, b) if a == b => 55,
                (Ty::Plain(_), Ty::Plain(_)) => 58,
                _ => 63,
            }
        });
        steps.min()
    }

    /// May a `from` become a `to` on its way to a function?
    fn turns(&self, from: Id, to: Id) -> bool {
        let decl = &self.w.units[to.unit as usize].classes[to.item as usize];
        if self.casts(from) {
            return true;
        }
        if self.w.library(to.unit) {
            let text = matches!(&*decl.name, "basic_string" | "basic_string_view");
            return self.w.library(from.unit) || !text;
        }
        let makers = self.whats(to.unit, self.w.class(to).scope, &decl.name);
        makers.iter().any(|w| match w {
            What::Function(item) => self.takes(
                Id {
                    unit: to.unit,
                    item: *item,
                },
                1,
                false,
            ),
            _ => false,
        })
    }

    /// Steps from a class to one of its bases.
    fn up(&self, from: Id, to: Id, depth: u32) -> Option<u32> {
        if from == to {
            return Some(depth);
        }
        if depth > 12 {
            return None;
        }
        self.bases(from).iter().find_map(|b| match b {
            Ty::Class(id, _) => self.up(*id, to, depth + 1),
            _ => None,
        })
    }

    /// Learns the parameters of a template from what it is given.
    fn learn(&self, param: &Ty, arg: &Ty, vars: &[Name], map: &mut Vec<(Name, Ty)>) {
        match (param, arg) {
            (_, Ty::No(_)) => {}
            (Ty::Var(name), arg) if vars.contains(name) => {
                if !map.iter().any(|m| m.0 == *name) {
                    map.push((name.clone(), arg.clone()));
                }
            }
            (Ty::Ptr(a, _), Ty::Ptr(b, _)) => self.learn(a, b, vars, map),
            (Ty::Class(a, xs), Ty::Class(b, ys)) if a == b => {
                for (x, y) in xs.iter().zip(ys.iter()) {
                    self.learn(x, y, vars, map);
                }
            }
            (Ty::Lib(a, xs), Ty::Lib(b, ys)) if a == b => {
                for (x, y) in xs.iter().zip(ys.iter()) {
                    self.learn(x, y, vars, map);
                }
            }
            (Ty::Class(..), Ty::Class(b, ys)) => {
                let decl = self.w.class(*b);
                let own: Vec<_> = decl.vars.iter().cloned().zip(ys.iter().cloned()).collect();
                for base in self.bases(*b).iter() {
                    let base = self.subst(base, &own);
                    if matches!(base, Ty::Class(..)) && self.depth.get() < DEEPEST {
                        self.depth.set(self.depth.get() + 1);
                        self.learn(param, &base, vars, map);
                        self.depth.set(self.depth.get() - 1);
                    }
                }
            }
            _ => {}
        }
    }

    /// The functions `args` may reach, best first, and what the first returns.
    fn invoke(
        &self,
        list: &[Id],
        own: Option<&Own>,
        types: &[Ty],
        args: &[V],
        open: bool,
    ) -> (Vec<Id>, V) {
        let mut fits: Vec<Id> = list
            .iter()
            .copied()
            .filter(|f| !self.w.func(*f).deleted && self.takes(*f, args.len(), open))
            .collect();
        if fits.is_empty() {
            return (Vec::new(), no(Why::Member));
        }
        let whole = fits.iter().any(|f| !self.w.func(*f).special);
        if whole {
            fits.retain(|f| !self.w.func(*f).special);
        }
        // An argument of a type that cannot be read: a pack expansion, a type
        // parameter. Every overload that takes this many may be the one.
        let unreadable = open || args.iter().any(|a| has_var(&a.ty));
        if fits.len() > 1 && !unreadable {
            // None takes these arguments as written: every overload that
            // takes this many may still be the one.
            let chosen = self.best(fits.clone(), own, args);
            if !chosen.is_empty() {
                fits = chosen;
            }
        }
        let Some(first) = fits.first().copied() else {
            return (Vec::new(), no(Why::Member));
        };
        let mut v = self.result(first);
        let mut map: Vec<(Name, Ty)> = Vec::new();
        let vars = &self.w.func(first).vars;
        if !vars.is_empty() {
            map.extend(vars.iter().cloned().zip(types.iter().cloned()));
            let params = self.params(first);
            for (p, a) in params.iter().zip(args) {
                self.learn(&p.ty, &a.ty, vars, &mut map);
            }
        }
        if let Some(own) = own {
            map.extend(own.args.iter().cloned());
        }
        v.ty = self.subst(&v.ty, &map);
        (fits, v)
    }

    fn best(&self, fits: Vec<Id>, own: Option<&Own>, args: &[V]) -> Vec<Id> {
        let mut scored: Vec<(u32, Id)> = Vec::new();
        for f in fits {
            let func = self.w.func(f);
            let file = self.w.file(f.unit);
            let decl = &self.w.units[f.unit as usize].functions[f.item as usize];
            let params = self.params(f);
            let mut sum = u32::from(!func.vars.is_empty());
            let mut possible = true;
            let map: &[(Name, Ty)] = own.map_or(&[], |o| &o.args);
            for (i, arg) in args.iter().enumerate() {
                let pack = decl.params.last().is_some_and(|p| p.variadic);
                if i >= params.len() && !pack {
                    // `...` takes what nothing else does.
                    sum += 70 * 4;
                    continue;
                }
                let i = i.min(params.len().saturating_sub(1));
                let Some(param) = params.get(i) else { break };
                let param = V {
                    ty: self.subst(&param.ty, map),
                    ..param.clone()
                };
                match self.distance(f, &param, &file.vars[func.params[i] as usize].ty, arg) {
                    Some(d) => sum += d,
                    None => possible = false,
                }
            }
            if let (Some(own), true) = (own, self.w.flags(f) & flag::STATIC == 0) {
                if own.object.fixed && !func.constant && !matches!(own.object.ty, Ty::No(_)) {
                    possible = false;
                }
                if func.moved && own.object.left {
                    possible = false;
                }
                sum += u32::from(func.constant && !own.object.fixed)
                    + u32::from(!func.moved && !own.object.left);
            }
            if possible {
                scored.push((sum, f));
            }
        }
        let Some(least) = scored.iter().map(|s| s.0).min() else {
            return Vec::new();
        };
        let mut out: Vec<Id> = Vec::new();
        for (_, f) in scored.into_iter().filter(|s| s.0 == least) {
            // A prototype and its body are one function.
            match out.iter().position(|o| self.same(*o, f)) {
                Some(i)
                    if self.w.flags(out[i]) & flag::DECLARATION != 0
                        && self.w.flags(f) & flag::DECLARATION == 0 =>
                {
                    out[i] = f;
                }
                // A strong definition replaces a weak one of the same name.
                Some(i)
                    if self.w.flags(out[i]) & WEAK != 0
                        && self.w.flags(f) & WEAK == 0
                        && self.w.flags(out[i]) & flag::DECLARATION == 0
                        && self.w.flags(f) & flag::DECLARATION == 0 =>
                {
                    out[i] = f;
                }
                // Two bodies in one file are two templates, told apart by a condition.
                Some(i) if self.twins(out[i], f) => out.push(f),
                Some(_) => {}
                None => out.push(f),
            }
        }
        out
    }

    fn twins(&self, a: Id, b: Id) -> bool {
        let both = self.w.flags(a) | self.w.flags(b);
        a.unit == b.unit
            && both & (flag::DECLARATION | flag::MACRO) == 0
            && !self.w.func(a).vars.is_empty()
    }

    /// `&`, `const &` or `&&`.
    fn mark(&self, f: Id, i: usize) -> u8 {
        match &self.w.file(f.unit).vars[self.w.func(f).params[i] as usize].ty {
            Type::Ref(_, true) => 3,
            Type::Ref(inner, _) if matches!(**inner, Type::Const(_)) => 2,
            Type::Ref(..) => 1,
            _ => 0,
        }
    }

    /// Two declarations of one function?
    fn same(&self, a: Id, b: Id) -> bool {
        let c = |id: Id| self.w.units[id.unit as usize].lang == Lang::C;
        if self.w.flags(a) & flag::MACRO != 0 || c(a) || c(b) {
            return true;
        }
        let (x, y) = (self.params(a), self.params(b));
        x.len() == y.len()
            && self.w.func(a).constant == self.w.func(b).constant
            && x.iter()
                .zip(y.iter())
                .all(|(x, y)| self.alike(&x.ty, &y.ty))
            && (0..x.len()).all(|i| self.mark(a, i) == self.mark(b, i))
    }

    /// Equal but for the names of the type parameters.
    fn alike(&self, a: &Ty, b: &Ty) -> bool {
        match (a, b) {
            (Ty::Var(_), Ty::Var(_)) | (Ty::No(_), _) | (_, Ty::No(_)) => true,
            (Ty::Ptr(a, _), Ty::Ptr(b, _)) => self.alike(a, b),
            (Ty::Class(a, xs), Ty::Class(b, ys)) => {
                a == b && xs.iter().zip(ys.iter()).all(|(x, y)| self.alike(x, y))
            }
            // `vector<int>` is not `vector<double>`: two overloads may differ by that alone.
            (Ty::Lib(a, xs), Ty::Lib(b, ys)) => a == b && xs.iter().zip(ys.iter()).all(|(x, y)| self.alike(x, y)),
            (Ty::Fun(..), Ty::Fun(..) | Ty::Ptr(..)) | (Ty::Ptr(..), Ty::Fun(..)) => true,
            (a, b) => a == b,
        }
    }

    /// The body behind a prototype, or behind a weak definition: the strong
    /// one of the same name, when the project has one.
    fn body(&self, id: Id, from: u32) -> Id {
        let units = self.w.units;
        let decl = &units[id.unit as usize].functions[id.item as usize];
        let weak_def = decl.flags & flag::DECLARATION == 0 && decl.flags & WEAK != 0 && matches!(units[id.unit as usize].lang, Lang::C | Lang::Cpp);
        if (decl.flags & flag::DECLARATION == 0 && !weak_def) || self.w.library(id.unit) {
            return id;
        }
        let func = self.w.func(id);
        let file = self.w.file(id.unit);
        let path = join(
            &file.scopes[file.scopes[func.scope as usize].up as usize].path,
            &decl.name,
        );
        let Some(all) = self.w.bodies.get(&path) else {
            return id;
        };
        let member = matches!(
            file.scopes[file.scopes[func.scope as usize].up as usize].place,
            Place::Class(_)
        );
        let mut fits: Vec<Id> = all
            .iter()
            .copied()
            .filter(|b| {
                let local = !member && self.w.flags(*b) & flag::PRIVATE != 0;
                !local || b.unit == id.unit || bit(self.w.below(from), b.unit)
            })
            .collect();
        let c = units[id.unit as usize].lang == Lang::C;
        if !c || fits.len() > 1 {
            let count = func.params.len();
            fits.retain(|b| self.w.func(*b).params.len() == count);
        }
        if member && fits.len() > 1 {
            let Place::Class(item) =
                file.scopes[file.scopes[func.scope as usize].up as usize].place
            else {
                return id;
            };
            let class = Id {
                unit: id.unit,
                item,
            };
            if fits.iter().any(|b| self.w.owners.get(b) == Some(&class)) {
                fits.retain(|b| self.w.owners.get(b) == Some(&class));
            }
        }
        if fits.len() > 1 {
            let exact: Vec<Id> = fits.iter().copied().filter(|b| self.same(id, *b)).collect();
            if !exact.is_empty() {
                fits = exact;
            }
        } else if !c && fits.len() == 1 && all.len() > 1 && !self.same(id, fits[0]) {
            return id;
        }
        // A strong definition replaces a weak one of the same name.
        if fits.len() > 1 {
            let strong: Vec<Id> = fits.iter().copied().filter(|b| self.w.flags(*b) & WEAK == 0).collect();
            if !strong.is_empty() {
                fits = strong;
            }
        }
        if weak_def && fits.iter().all(|b| self.w.flags(*b) & WEAK != 0) {
            return id;
        }
        let path = &units[id.unit as usize].path;
        let caller = &units[from as usize].path;
        let score = |b: &Id| {
            let own = &units[b.unit as usize].path;
            (
                b.unit == from,
                near(own, path) + near(own, caller),
                std::cmp::Reverse(b.unit),
            )
        };
        fits.into_iter().max_by_key(score).unwrap_or(id)
    }

    // Expressions.

    fn value(&self, den: Den) -> V {
        match den {
            Den::Value(v) => v,
            Den::Functions(list, own) => {
                let v = self.result(list[0]);
                let map = own.as_ref().map_or(&[][..], |o| &o.args);
                made(Ty::Fun(self.subst(&v.ty, map).into(), Arc::new([])))
            }
            Den::Lib(name, args) => made(self.kept(&name, &args)),
            Den::No(why) => no(why),
            Den::Type(..) | Den::Space(_) => no(Why::Expression),
        }
    }

    fn ex(&self, at: At<'_>, ex: &Ex) -> Den {
        self.deeper(Den::No(Why::Deep), || self.ex_of(at, ex))
    }

    fn ex_of(&self, at: At<'_>, ex: &Ex) -> Den {
        let value = |e: &Ex| self.value(self.ex(at, e));
        Den::Value(match ex {
            Ex::No => return Den::No(Why::Expression),
            Ex::Lit(op) => match op {
                Op::Str => made(Ty::Ptr(Ty::Plain("char".into()).into(), true)),
                Op::Int => plain("int"),
                Op::Float => plain("double"),
                Op::Bool => plain("bool"),
                Op::Char => plain("char"),
                Op::Null => plain("null"),
                _ => no(Why::Expression),
            },
            Ex::Name(name) => return self.lookup(at, name, false),
            Ex::Global(name) => {
                return match self.within(at.file, "", name, false, 0) {
                    Some(den) => den,
                    None => self.absent(at.file, name),
                }
            }
            Ex::This => match self.this(at.file, at.scope) {
                Some((class, method)) => {
                    let args = self
                        .w
                        .class(class)
                        .vars
                        .iter()
                        .map(|v| Ty::Var(v.clone()))
                        .collect();
                    let fixed = method.is_some_and(|m| self.w.func(m).constant);
                    made(Ty::Ptr(Ty::Class(class, args).into(), fixed))
                }
                None => no(Why::Name),
            },
            Ex::Var(v) => {
                if let Some(bind) = at.bind.filter(|b| b.file == at.file) {
                    if let Some(i) = bind.params.iter().position(|p| p == v) {
                        return bind
                            .args
                            .get(i)
                            .cloned()
                            .unwrap_or(Den::No(Why::Expression));
                    }
                }
                self.var(at.file, *v)
            }
            Ex::Type(ty) => {
                if let Type::Named(path) = &**ty {
                    return self.path(at, path, true);
                }
                match self.ty(at, ty).ty {
                    Ty::No(why) => return Den::No(why),
                    ty => return Den::Type(ty, None),
                }
            }
            Ex::Made(ty) => self.ty(at, ty),
            Ex::Member(object, name, via) => {
                let of = match (&**object, via) {
                    // `A::b`: `A` is a class or a namespace, whatever else has its name.
                    (Ex::Name(n), Via::Scope) => self.outer(at, n),
                    (Ex::Member(inner, n, Via::Scope), Via::Scope) => {
                        let of = match &**inner {
                            Ex::Name(n) => self.outer(at, n),
                            other => self.ex(at, other),
                        };
                        self.member(&mut at.clone(), of, n, Via::Scope, true)
                    }
                    (other, _) => self.ex(at, other),
                };
                return self.member(&mut at.clone(), of, name, *via, false);
            }
            Ex::Given(of, types) => {
                let of = self.ex(at, of);
                return self.given(at, of, types);
            }
            Ex::Site(site) => match at.bind {
                Some(_) => self.call(at.file, *site, at.bind).value,
                None => self.site(at.file, *site).value,
            },
            Ex::Deref(of) => self.deref(&value(of)),
            Ex::Ref(of) => match self.ex(at, of) {
                Den::Functions(list, own) => self.value(Den::Functions(list, own)),
                den => {
                    let v = self.value(den);
                    match v.ty {
                        Ty::No(why) => no(why),
                        ty => made(Ty::Ptr(ty.into(), v.fixed)),
                    }
                }
            },
            Ex::Index(of, by) => {
                let of = value(of);
                let by = if matches!(of.ty, Ty::Class(..)) {
                    value(by)
                } else {
                    no(Why::Expression)
                };
                self.index(&of, by)
            }
            Ex::Elem(of) => self.elem(&value(of)),
            Ex::Part(of, i) => self.part(&value(of), *i as usize),
            Ex::Either(many) => {
                let mut out = no(Why::Expression);
                for one in many.iter() {
                    let v = value(one);
                    if !matches!(&v.ty, Ty::No(_)) && v.ty != Ty::Plain("null".into()) {
                        return Den::Value(v);
                    }
                    out = v;
                }
                out
            }
            Ex::Binary(op, left, right) => {
                return Den::Value(self.binary(*op, value(left), || value(right)))
            }
            Ex::Lambda(f) => made(Ty::Lambda(Id {
                unit: at.file,
                item: *f,
            })),
        })
    }

    fn binary(&self, op: Op, left: V, right: impl FnOnce() -> V) -> V {
        if matches!(op, Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge) {
            return plain("bool");
        }
        let right = right();
        match (&left.ty, &right.ty) {
            (Ty::Plain(a), Ty::Plain(b)) => {
                let rank = |n: &str| {
                    let order = [
                        "int",
                        "uint",
                        "long",
                        "ulong",
                        "longlong",
                        "ulonglong",
                        "float",
                        "double",
                        "longdouble",
                    ];
                    order.iter().position(|o| *o == n).unwrap_or(0)
                };
                let most = if rank(a) >= rank(b) { a } else { b };
                plain(if rank(most) == 0 { "int" } else { most })
            }
            (Ty::Ptr(..), Ty::Ptr(..)) => plain("long"),
            (Ty::Ptr(..), Ty::Plain(_)) => V {
                left: false,
                ..left
            },
            (_, Ty::Ptr(..)) if matches!(left.ty, Ty::Plain(_)) => V {
                left: false,
                ..right
            },
            (Ty::Class(id, _), _) | (_, Ty::Class(id, _)) => {
                let name: Name = format!("operator{}", op.word()).into();
                if matches!(left.ty, Ty::Class(..)) {
                    let v = self.method(&left, &name, std::slice::from_ref(&right));
                    if !matches!(v.ty, Ty::No(_)) {
                        return v;
                    }
                }
                let space = &self.w.units[id.unit as usize].classes[id.item as usize].path;
                let space = space.rsplit_once('.').map_or("", |p| p.0);
                if let Some(Den::Functions(list, _)) = self.within(id.unit, space, &name, false, 0)
                {
                    let v = self
                        .invoke(&list, None, &[], &[left.clone(), right.clone()], false)
                        .1;
                    if !matches!(v.ty, Ty::No(_)) {
                        return v;
                    }
                }
                if op == Op::Shl && matches!(left.ty, Ty::Class(..)) {
                    return left;
                }
                no(Why::Expression)
            }
            (Ty::No(why), _) | (_, Ty::No(why)) => no(*why),
            // Adding to a thing gives such a thing, most of the time.
            (Ty::Lib(a, _), Ty::Lib(b, _)) if op == Op::Add && a == b => left,
            (Ty::Lib(..), Ty::Plain(_) | Ty::Ptr(..)) if op == Op::Add => left,
            (Ty::Plain(_) | Ty::Ptr(..), Ty::Lib(..)) if op == Op::Add => right,
            (Ty::Lib(..), _) | (_, Ty::Lib(..)) => no(Why::LibraryResult),
            (Ty::Var(_), _) | (_, Ty::Var(_)) => no(Why::Parameter),
            _ => no(Why::Expression),
        }
    }

    // Calls.

    fn site(&self, file: u32, index: u32) -> Done {
        let key = (file, index);
        if let Some(known) = self.sites.borrow().get(&key) {
            return known.clone().unwrap_or_else(|| {
                self.cut.set(true);
                Done {
                    answer: unknown(Why::Deep),
                    value: no(Why::Deep),
                }
            });
        }
        self.sites.borrow_mut().insert(key, None);
        let before = self.cut.replace(false);
        let done = self.call(file, index, None);
        self.sites.borrow_mut().insert(key, Some(done.clone()));
        if self.cut.get() {
            self.brief.borrow_mut().push(Brief::Site(file, index));
        }
        self.cut.set(before | self.cut.get());
        done
    }

    fn callee(&self, at: At<'_>, site: &Site) -> Den {
        let callee = match (&site.callee, site.builds) {
            (Ex::Name(name), true) => match number(name) {
                Some(plain) => Den::Type(Ty::Plain(plain.into()), None),
                None => self.lookup(at, name, true),
            },
            (Ex::Member(of, name, via), true) => {
                let of = match &**of {
                    Ex::Name(n) => self.lookup(at, n, true),
                    other => self.ex(at, other),
                };
                self.member(&mut at.clone(), of, name, *via, true)
            }
            (Ex::Given(of, types), true) => {
                let of = match &**of {
                    Ex::Member(of, name, via) => {
                        let of = match &**of {
                            Ex::Name(n) => self.lookup(at, n, true),
                            other => self.ex(at, other),
                        };
                        self.member(&mut at.clone(), of, name, *via, true)
                    }
                    other => self.ex(at, other),
                };
                self.given(at, of, types)
            }
            (callee, _) => self.ex(at, callee),
        };
        match callee {
            Den::Type(..) if !site.types.is_empty() => self.given(at, callee, &site.types),
            other => other,
        }
    }

    /// Is the name of `list` a chance, and another library meant? `connect(a, b, c, d)`
    fn foreign(&self, at: At<'_>, site: &Site, list: &[Id]) -> bool {
        let plain =
            matches!(site.callee, Ex::Name(_)) && list.iter().all(|f| self.w.library(f.unit));
        if !plain || self.w.flags(list[0]) & flag::MACRO != 0 {
            return false;
        }
        let fits: Vec<Id> = list
            .iter()
            .copied()
            .filter(|f| self.takes(*f, site.args.len(), site.open))
            .collect();
        if fits.is_empty() {
            return true;
        }
        let held = || {
            self.this(at.file, site.scope)
                .is_some_and(|t| matches!(self.beyond(t.0), Some(Ty::Lib(..))))
        };
        if !held() {
            return false;
        }
        let args: Vec<V> = site
            .args
            .iter()
            .map(|a| self.value(self.ex(at, a)))
            .collect();
        self.best(fits, None, &args).is_empty()
    }

    fn wrapped(&self, at: At<'_>, outer: u32, index: u32, name: &Name) -> Option<Den> {
        let outer = &self.w.file(at.file).sites[outer as usize];
        // `SIGNAL(clicked())` only names it.
        let mut ours = self.w.methods.contains_key(name)
            || matches!(&outer.callee, Ex::Name(n) if matches!(&**n, "SIGNAL" | "SLOT"));
        for arg in outer.args.iter().filter(|a| **a != Ex::Site(index)) {
            let v = self.value(self.ex(at, arg));
            ours |= matches!(&v.ty, Ty::Class(id, _) if !self.w.library(id.unit));
            if matches!(v.ty, Ty::Class(..) | Ty::Ptr(..)) {
                let den = self.member(&mut at.clone(), Den::Value(v), name, Via::Unsure, false);
                if matches!(den, Den::Functions(..)) {
                    return Some(den);
                }
            }
        }
        ours.then_some(Den::No(Why::Name))
    }

    fn call(&self, file: u32, index: u32, bind: Option<&Bind<'_>>) -> Done {
        let site = &self.w.file(file).sites[index as usize];
        let at = At {
            file,
            scope: site.scope,
            vars: &[],
            bind,
        };
        let mut callee = self.callee(at, site);
        if let (Ex::Name(name), Den::Lib(..) | Den::No(_)) = (&site.callee, &callee) {
            if let Some(held) = self
                .w
                .wrapped
                .get(&(file, index))
                .and_then(|o| self.wrapped(at, *o, index, name))
            {
                callee = held;
            }
        }
        let args = || -> Vec<V> {
            site.args
                .iter()
                .map(|a| self.value(self.ex(at, a)))
                .collect()
        };
        match callee {
            Den::Functions(list, None) if self.foreign(at, site, &list) => {
                let name =
                    &self.w.units[list[0].unit as usize].functions[list[0].item as usize].name;
                let name = match self.this(file, site.scope).and_then(|t| self.beyond(t.0)) {
                    Some(Ty::Lib(base, _)) => self.lent(&base, name),
                    _ => name.clone(),
                };
                let value = made(self.kept(&name, &[]));
                Done {
                    answer: sure(Target::Library(name)),
                    value,
                }
            }
            Den::Functions(list, own) => {
                if self.w.flags(list[0]) & flag::MACRO != 0 {
                    return self.unfold(at, site, &list);
                }
                let several = list.len() > 1 || !self.w.func(list[0]).vars.is_empty();
                let args = if several {
                    args()
                } else {
                    vec![no(Why::Expression); site.args.len()]
                };
                let types: Vec<Ty> = site.types.iter().map(|t| self.ty(at, t).ty).collect();
                let (found, value) = self.invoke(&list, own.as_deref(), &types, &args, site.open);
                self.reached(file, found, value)
            }
            Den::Type(ty, alias) => self.build(at, site, ty, alias, args),
            Den::Value(v) => match &v.ty {
                Ty::Lambda(f) => {
                    let value = self.result(*f);
                    Done {
                        answer: sure(Target::Function(*f)),
                        value,
                    }
                }
                Ty::Class(id, _) => {
                    let name = &self.w.units[id.unit as usize].classes[id.item as usize].name;
                    if self.w.library(id.unit) && &**name == "function" {
                        let Ty::Class(_, args) = &v.ty else {
                            unreachable!()
                        };
                        let ret = match args.first() {
                            Some(Ty::Fun(ret, _)) => made((**ret).clone()),
                            _ => no(Why::Value),
                        };
                        return Done {
                            answer: unknown(Why::Value),
                            value: ret,
                        };
                    }
                    match self.of_class(&v, &"operator()".into(), false) {
                        Den::Functions(list, own) => {
                            let (found, value) =
                                self.invoke(&list, own.as_deref(), &[], &args(), site.open);
                            self.reached(file, found, value)
                        }
                        Den::No(why) => Done {
                            answer: unknown(why),
                            value: no(why),
                        },
                        _ => Done {
                            answer: unknown(Why::Value),
                            value: no(Why::Value),
                        },
                    }
                }
                Ty::Fun(ret, _) => Done {
                    answer: unknown(Why::Value),
                    value: made((**ret).clone()),
                },
                Ty::Ptr(inner, _) => {
                    let value = match &**inner {
                        Ty::Fun(ret, _) => made((**ret).clone()),
                        _ => no(Why::Value),
                    };
                    Done {
                        answer: unknown(Why::Value),
                        value,
                    }
                }
                Ty::Var(_) | Ty::Lib(..) => Done {
                    answer: unknown(Why::Value),
                    value: no(Why::Value),
                },
                Ty::No(why) => {
                    let held = matches!(site.callee, Ex::Var(_));
                    let why = if held { Why::Value } else { *why };
                    Done {
                        answer: unknown(why),
                        value: no(why),
                    }
                }
                Ty::Of(..) => Done {
                    answer: unknown(Why::Parameter),
                    value: no(Why::Parameter),
                },
                Ty::Plain(_) | Ty::Number(_) => Done {
                    answer: unknown(Why::Expression),
                    value: no(Why::Expression),
                },
            },
            Den::Lib(name, of) => {
                let args: Arc<[Ty]> = site.types.iter().map(|t| self.ty(at, t).ty).collect();
                let value = match site.builds || self.w.typed.contains(&name) {
                    true => self.placed(site, Ty::Lib(name.clone(), args)),
                    false => made(self.kept(&name, if args.is_empty() { &of } else { &args })),
                };
                Done {
                    answer: sure(Target::Library(name)),
                    value,
                }
            }
            Den::Space(_) => Done {
                answer: unknown(Why::Name),
                value: no(Why::Name),
            },
            Den::No(why) => {
                let mut answer = unknown(why);
                if let Ex::Member(_, name, _) = &site.callee {
                    answer.likely = self.likely(name, site.args.len());
                }
                Done {
                    answer,
                    value: no(why),
                }
            }
        }
    }

    /// The only method of the project with this name.
    fn likely(&self, name: &Name, count: usize) -> Option<Id> {
        let all = self.w.methods.get(name)?;
        let mut fits = all.iter().filter(|f| self.takes(**f, count, false));
        let first = fits.next()?;
        fits.next().is_none().then(|| self.body(*first, first.unit))
    }

    fn reached(&self, file: u32, found: Vec<Id>, value: V) -> Done {
        let answer = match found.as_slice() {
            [] => unknown(Why::Member),
            [one] => sure(Target::Function(self.body(*one, file))),
            many => {
                let mut list: Vec<Target> = Vec::new();
                for f in many {
                    let target = Target::Function(self.body(*f, file));
                    if !list.contains(&target) {
                        list.push(target);
                    }
                }
                let named = |t: &Target| match t {
                    Target::Function(id) if self.w.library(id.unit) => Some(
                        self.w.units[id.unit as usize].functions[id.item as usize]
                            .path
                            .clone(),
                    ),
                    _ => None,
                };
                let first = named(&list[0]);
                match list.len() {
                    1 => sure(list.remove(0)),
                    // The function of the library is known, its overload is not.
                    _ if first.is_some() && list.iter().all(|t| named(t) == first) => {
                        sure(Target::Library(first.unwrap_or_default()))
                    }
                    _ => sure(Target::OneOf(list)),
                }
            }
        };
        Done { answer, value }
    }

    /// `T(…)` gives a `T`, `new T(…)` a pointer to it.
    fn placed(&self, site: &Site, ty: Ty) -> V {
        made(if site.heap {
            Ty::Ptr(ty.into(), false)
        } else {
            ty
        })
    }

    fn build(
        &self,
        at: At<'_>,
        site: &Site,
        ty: Ty,
        alias: Option<Id>,
        args: impl Fn() -> Vec<V>,
    ) -> Done {
        let Ty::Class(id, mut own) = ty.clone() else {
            let answer = match (&ty, alias) {
                (Ty::Lib(name, _), _) => sure(Target::Library(name.clone())),
                (Ty::Var(_), _) => unknown(Why::Parameter),
                (Ty::No(why), _) => unknown(*why),
                (_, Some(alias)) => sure(Target::Class(alias)),
                (Ty::Plain(name), None) => sure(Target::Library(name.clone())),
                _ => unknown(Why::Expression),
            };
            return Done {
                answer,
                value: self.placed(site, ty),
            };
        };
        let decl = &self.w.units[id.unit as usize].classes[id.item as usize];
        let class = self.w.class(id);
        let mut makers: Vec<Id> = self
            .whats(id.unit, class.scope, &decl.name)
            .into_iter()
            .filter_map(|w| match w {
                What::Function(item) => Some(Id {
                    unit: id.unit,
                    item: *item,
                }),
                _ => None,
            })
            .collect();
        let file = self.w.file(id.unit);
        for using in file.usings.iter().filter(|u| u.scope == class.scope) {
            // `using Base::Base;`
            if using.path.rsplit('.').next() == Some(&*using.name) {
                let at = At {
                    file: id.unit,
                    scope: class.scope,
                    vars: &[],
                    bind: None,
                };
                if let Den::Type(Ty::Class(base, _), _) = self.lookup(at, &using.name, true) {
                    let scope = self.w.class(base).scope;
                    makers.extend(
                        self.whats(base.unit, scope, &using.name)
                            .into_iter()
                            .filter_map(|w| match w {
                                What::Function(item) => Some(Id {
                                    unit: base.unit,
                                    item: *item,
                                }),
                                _ => None,
                            }),
                    );
                }
            }
        }
        let args = if makers.len() > 1 || own.is_empty() && !class.vars.is_empty() {
            args()
        } else {
            vec![no(Why::Expression); site.args.len()]
        };
        let map: Vec<_> = class
            .vars
            .iter()
            .cloned()
            .zip(own.iter().cloned())
            .collect();
        let holder = Own {
            args: map,
            object: made(ty.clone()),
        };
        if let (
            [Ex::Name(_)
            | Ex::Var(_)
            | Ex::Member(..)
            | Ex::Site(_)
            | Ex::Index(..)
            | Ex::Elem(_)
            | Ex::Deref(_)],
            [arg],
        ) = (&site.args[..], &args[..])
        {
            // `Task copy(task)`: nobody writes that constructor.
            let same = |ty: &Ty| matches!(ty, Ty::Class(a, _) if *a == id);
            let written = |f: &Id| self.params(*f).first().is_some_and(|p| same(&p.ty));
            if same(&arg.ty) && !makers.iter().any(written) {
                return Done {
                    answer: sure(Target::Class(id)),
                    value: self.placed(site, arg.ty.clone()),
                };
            }
        }
        let (found, _) = self.invoke(&makers, Some(&holder), &[], &args, site.open);
        if own.is_empty() && !class.vars.is_empty() {
            let mut learnt = Vec::new();
            if let Some(f) = found.first() {
                for (p, a) in self.params(*f).iter().zip(&args) {
                    self.learn(&p.ty, &a.ty, &class.vars, &mut learnt);
                }
            }
            let one = |v: &Name| {
                learnt
                    .iter()
                    .find(|l| l.0 == *v)
                    .map_or(Ty::Var(v.clone()), |l| l.1.clone())
            };
            own = class.vars.iter().map(one).collect();
        }
        let value = self.placed(site, Ty::Class(id, own));
        match found.is_empty() {
            // Copied, moved, or filled without a constructor of its own.
            true => Done {
                answer: sure(Target::Class(id)),
                value,
            },
            false => self.reached(at.file, found, value),
        }
    }

    /// The value of `F(x)` for `#define F(a) …`.
    fn unfold(&self, at: At<'_>, site: &Site, list: &[Id]) -> Done {
        let mut fits: Vec<Id> = list
            .iter()
            .copied()
            .filter(|f| self.takes(*f, site.args.len(), site.open))
            .collect();
        if fits.is_empty() {
            fits = list.to_vec();
        }
        // One name, several `#if`: the one of this file, else the first.
        let id = fits
            .iter()
            .copied()
            .find(|f| f.unit == at.file)
            .unwrap_or(fits[0]);
        let answer = sure(Target::Function(id));
        let func = self.w.func(id);
        let Some(value) = func.returns.first() else {
            return Done {
                answer,
                value: no(Why::Expression),
            };
        };
        let args: Vec<Den> = site.args.iter().map(|a| self.ex(at, a)).collect();
        let decl = &self.w.units[id.unit as usize].functions[id.item as usize];
        let names = decl
            .params
            .iter()
            .take(args.len())
            .map(|p| p.name.clone())
            .collect();
        let bind = Bind {
            file: id.unit,
            params: &func.params,
            names,
            args,
        };
        let inside = At {
            file: id.unit,
            scope: func.scope,
            vars: &[],
            bind: Some(&bind),
        };
        let value = self.value(self.ex(inside, value));
        Done { answer, value }
    }
}

fn sure(target: Target) -> Answer {
    target.into()
}

fn unknown(why: Why) -> Answer {
    sure(Target::Unknown(why))
}

/// Fills the answers of the C and C++ units.
pub fn resolve(units: &[Unit], out: &mut [Vec<Answer>]) {
    let todo: Vec<u32> = (0..units.len() as u32)
        .filter(|u| !units[*u as usize].library && units[*u as usize].c.is_some())
        .collect();
    if todo.is_empty() {
        return;
    }
    let mut world = World::new(units);
    // A type learnt opens the calls behind it.
    for _ in 0..2 {
        let votes = each(&world, &todo, |eval, u| eval.votes(u));
        world.tell(votes);
    }
    let answers = each(&world, &todo, |eval, u| {
        let ask = |s| {
            let answer = eval.site(u, s).answer;
            eval.settle();
            answer
        };
        (0..world.file(u).sites.len() as u32)
            .map(ask)
            .collect::<Vec<Answer>>()
    });
    for (u, answers) in answers {
        out[u as usize] = answers;
    }
}

/// `work` on every file, in the order of the files.
fn each<T: Send>(
    world: &World<'_>,
    todo: &[u32],
    work: impl Fn(&Eval<'_, '_>, u32) -> T + Sync,
) -> Vec<(u32, T)> {
    parallel(
        todo,
        || Eval::new(world),
        |eval, u| {
            // What one file says about itself does not serve the next.
            eval.sites.borrow_mut().clear();
            work(eval, u)
        },
    )
}
