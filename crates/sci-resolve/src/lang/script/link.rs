//! Who is called, in TypeScript and JavaScript: structural types, unions,
//! overloads, inference from the arguments, callbacks typed by their callee.
use super::config::{EXTENDS, PACKAGE, PATHS};
use super::{bare, filled, join as path_join, package, package_of};
use crate::link::{parallel, Answer, Id, Project, Target, Why};
use crate::unit::*;
use sci_uast::{flag, Lang, Op};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

type Types = Arc<[T]>;

#[derive(Clone, Debug, PartialEq)]
enum T {
    Unknown(Why),
    Null,
    Text(Name),
    /// The class itself, a namespace, the object of an enum.
    Class(Id),
    Obj(Id, Types),
    /// The parent of class `.0`, from a static method or not.
    Super(Id, bool),
    /// Overloads of one function, and the receiver.
    Fn(Arc<[Id]>, Option<Arc<T>>),
    Module(u32),
    /// `globalThis`
    Global,
    /// Something named in a library we have no description of.
    Lib(Name),
    LibObj(Name),
    Tuple(Types),
    Or(Types),
    And(Types),
    Var(Name),
    Callable(Types, Arc<T>),
    Given(Arc<T>, Types),
    /// One name, a type and a value.
    Dual(Arc<T>, Arc<T>),
    /// Waits for its type parameters.
    Rel(Rel, Types),
}

const NONE: T = T::Unknown(Why::Expression);
const MAX_DEPTH: u32 = 150;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Fit {
    No,
    Maybe,
    Yes,
}

/// Where a name is declared.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Space {
    Global,
    Module(u32),
    /// Global names that come with a package.
    Package(u32),
}

#[derive(Default)]
struct Natives {
    string: Option<Id>,
    number: Option<Id>,
    boolean: Option<Id>,
    array: Option<Id>,
    function: Option<Id>,
    object: Option<Id>,
    promise: Option<Id>,
    generator: Option<Id>,
}

struct World<'p> {
    units: &'p [Unit],
    modules: HashMap<Name, u32>,
    members: Vec<Vec<u32>>,
    home: Vec<Space>,
    /// Where `declare global` leads.
    wide: Vec<Space>,
    names: HashMap<Space, HashMap<Name, Vec<Id>>>,
    packages: Vec<Name>,
    /// Interfaces and classes declared in several pieces: the first one stands for all.
    first: HashMap<Id, Id>,
    pieces: HashMap<Id, Vec<Id>>,
    methods: HashMap<Id, HashMap<Name, Vec<Id>>>,
    bounds: HashMap<Name, (u32, u32)>,
    natives: Natives,
    /// Name of a package of the project -> places.
    published: Vec<(String, Vec<String>)>,
    /// The same for the packages of libraries, with the directory that sees them.
    installed: HashMap<String, Vec<(String, String, Vec<String>)>>,
    /// Directory, pattern, places; deepest directory first.
    paths: Vec<(String, String, Vec<String>)>,
    /// Directory and packages it depends on; deepest first.
    needs: Vec<(String, HashSet<Name>)>,
    observed: HashMap<(Id, u16), (T, bool)>,
    /// Object literal -> the classes that take its methods.
    hosts: HashMap<Id, Vec<Id>>,
    /// Calls of a parameter: what a callback is given.
    invoked: HashMap<(Id, u16), Vec<(u32, u32)>>,
    /// Directory of a package of the project -> its entry.
    roots: HashMap<String, Vec<String>>,
}

fn is(unit: &Unit) -> bool {
    matches!(unit.lang, Lang::TypeScript | Lang::JavaScript)
}

/// One answer per call of each script of the project.
pub fn resolve(p: &Project, out: &mut [Vec<Answer>]) {
    let units = &p.units;
    if !units.iter().any(|u| is(u) && !u.library) {
        return;
    }
    let mut world = World::new(p);
    for round in 0..3 {
        let (answers, seen) = world.round(p);
        for (u, list) in answers {
            out[u as usize] = list;
        }
        if round == 2 || seen == world.observed {
            break;
        }
        world.observed = seen;
    }
}

impl<'p> World<'p> {
    fn new(p: &'p Project) -> Self {
        let units = &p.units;
        let mut w = Self {
            units,
            modules: HashMap::new(),
            members: Vec::new(),
            home: vec![Space::Global; units.len()],
            wide: vec![Space::Global; units.len()],
            names: HashMap::new(),
            packages: Vec::new(),
            first: HashMap::new(),
            pieces: HashMap::new(),
            methods: HashMap::new(),
            bounds: HashMap::new(),
            natives: Natives::default(),
            published: Vec::new(),
            installed: HashMap::new(),
            paths: Vec::new(),
            needs: Vec::new(),
            observed: HashMap::new(),
            hosts: HashMap::new(),
            invoked: HashMap::new(),
            roots: HashMap::new(),
        };
        w.configure();
        let mut packages: HashMap<String, u32> = HashMap::new();
        for (u, unit) in units.iter().enumerate().filter(|(_, u)| is(u)) {
            let Some(script) = &unit.script else { continue };
            // A `.d.ts` next to its source belongs to the same project, not to a library.
            let next = w.members.len() as u32;
            let module = *w.modules.entry(unit.module.clone()).or_insert(next);
            if module == next {
                w.members.push(Vec::new());
            }
            w.members[module as usize].push(u as u32);
            // Where global names go.
            let mut wide = Space::Global;
            // An installed package was reached for: its global names are there. Ours wait to be asked for.
            if let Some((_, name)) = package_of(&unit.path).filter(|_| unit.path.starts_with("npm/")) {
                let next = w.packages.len() as u32;
                let package = *packages.entry(name.clone()).or_insert(next);
                if package == next {
                    w.packages.push(name.into());
                }
                wide = Space::Package(package);
            }
            let space = if script.global { wide } else { Space::Module(module) };
            w.home[u] = space;
            w.wide[u] = wide;
            for (e, (name, _)) in unit.exports.iter().enumerate() {
                let id = Id {
                    unit: u as u32,
                    item: e as u32,
                };
                w.names.entry(space).or_default().entry(name.clone()).or_default().push(id);
                if let Some(inner) = name.strip_prefix("global.") {
                    w.names.entry(wide).or_default().entry(inner.into()).or_default().push(id);
                }
            }
            for (i, bound) in unit.bounds.iter().enumerate() {
                w.bounds.insert(bound.name.clone(), (u as u32, i as u32));
            }
            for (f, decl) in unit.functions.iter().enumerate() {
                if let Owner::Class(c) = decl.owner {
                    let class = Id { unit: u as u32, item: c };
                    let id = Id {
                        unit: u as u32,
                        item: f as u32,
                    };
                    let list = w.methods.entry(class).or_default().entry(decl.name.clone()).or_default();
                    list.push(id);
                }
            }
        }
        // `window.X = …` is a global name, unless the host has one already.
        for (u, unit) in units.iter().enumerate().filter(|(_, u)| is(u) && !u.library) {
            for (e, (name, _)) in unit.exports.iter().enumerate() {
                let Some(name) = name.strip_prefix("window.") else { continue };
                let ids = w.names.entry(Space::Global).or_default().entry(name.into()).or_default();
                if !ids.iter().any(|i| units[i.unit as usize].library) {
                    ids.push(Id { unit: u as u32, item: e as u32 });
                }
            }
        }
        w.merge();
        for (u, unit) in units.iter().enumerate().filter(|(_, u)| is(u) && !u.library) {
            let locals = unit.script.as_ref().map_or(&[][..], |s| &s.locals);
            for (c, call) in unit.calls.iter().enumerate() {
                let mut callee = &call.callee;
                for _ in 0..6 {
                    callee = match callee {
                        Ex::Local(l) => &locals[*l as usize],
                        Ex::Unwrap(of) | Ex::Given(of, _) => of,
                        _ => break,
                    };
                }
                if let Ex::Param(f, i) = callee {
                    let id = Id { unit: u as u32, item: *f };
                    w.invoked.entry((id, *i)).or_default().push((u as u32, c as u32));
                }
            }
        }
        let native = |name: &str| {
            let ids = w.names.get(&Space::Global)?.get(name)?;
            ids.iter().find_map(|id| match w.units[id.unit as usize].exports[id.item as usize].1 {
                Ex::Class(c) => Some(w.whole(Id { unit: id.unit, item: c })),
                _ => None,
            })
        };
        w.natives = Natives {
            string: native("String"),
            number: native("Number"),
            boolean: native("Boolean"),
            array: native("Array"),
            function: native("Function"),
            object: native("Object"),
            promise: native("Promise"),
            generator: native("Generator"),
        };
        let mut hosts: HashMap<Id, Vec<Id>> = HashMap::new();
        {
            let eval = Eval::new(&w, p);
            for (u, unit) in units.iter().enumerate() {
                for c in unit.script.iter().flat_map(|s| &s.mixed) {
                    let class = Id { unit: u as u32, item: *c };
                    for (part, _) in &eval.line(class).classes {
                        if w.class(*part).op == Op::Record {
                            hosts.entry(*part).or_default().push(class);
                        }
                    }
                }
            }
        }
        w.hosts = hosts;
        w
    }

    /// Pieces of one interface, wherever they are.
    fn merge(&mut self) {
        for names in self.names.values() {
            for ids in names.values().filter(|ids| ids.len() > 1) {
                let mut classes: Vec<Id> = ids
                    .iter()
                    .filter_map(|id| match self.units[id.unit as usize].exports[id.item as usize].1 {
                        Ex::Class(c) => Some(Id { unit: id.unit, item: c }),
                        _ => None,
                    })
                    .filter(|c| {
                        let op = self.class(*c).op;
                        matches!(op, Op::Interface | Op::Struct | Op::Enum)
                    })
                    .collect();
                classes.dedup();
                // A class of a module that is also seen from outside is itself twice.
                let mut once: Vec<Id> = Vec::new();
                classes.retain(|c| !once.contains(c) && { once.push(*c); true });
                if let Some(at) = classes.iter().position(|c| self.class(*c).op == Op::Struct) {
                    classes.swap(0, at);
                    // Two classes of one name are two classes.
                    let mut seen = false;
                    classes.retain(|c| self.class(*c).op != Op::Struct || !std::mem::replace(&mut seen, true));
                }
                if classes.len() > 1 {
                    for c in &classes {
                        self.first.insert(*c, classes[0]);
                    }
                    self.pieces.insert(classes[0], classes);
                }
            }
        }
    }

    fn configure(&mut self) {
        let mut extends: HashMap<String, Vec<String>> = HashMap::new();
        let mut paths: HashMap<String, Vec<(String, Vec<String>)>> = HashMap::new();
        let dir = |path: &str| path.rsplit_once('/').map_or("", |(d, _)| d).to_owned();
        for unit in self.units.iter().filter(|u| u.manifest) {
            for (fact, places) in &unit.exports {
                let Ex::Tuple(places) = places else { continue };
                let places: Vec<String> = places
                    .iter()
                    .filter_map(|p| match p {
                        Ex::Exact(Op::Str, t) => Some(t.to_string()),
                        _ => None,
                    })
                    .collect();
                if let Some(name) = fact.strip_prefix(PACKAGE) {
                    match package_of(&unit.path) {
                        Some((above, _)) => {
                            let list = self.installed.entry(package(name).to_owned()).or_default();
                            list.push((above.to_owned(), name.to_owned(), places));
                        }
                        None => {
                            // Its own name is what it says first.
                            if !name.contains('*') {
                                self.roots.entry(dir(&unit.path)).or_insert_with(|| places.clone());
                            }
                            self.published.push((name.to_owned(), places));
                        }
                    }
                } else if let Some(pattern) = fact.strip_prefix(PATHS) {
                    let list = paths.entry(unit.path.to_string()).or_default();
                    list.push((pattern.to_owned(), places));
                } else if let Some(above) = fact.strip_prefix(EXTENDS) {
                    extends.entry(unit.path.to_string()).or_default().push(above.to_owned());
                }
            }
            if unit.path.ends_with("package.json") && package_of(&unit.path).is_none() {
                self.needs.push((dir(&unit.path), unit.stars.iter().cloned().collect()));
            }
        }
        for unit in self.units.iter().filter(|u| u.manifest && !u.path.ends_with("package.json")) {
            let mut at = vec![unit.path.to_string()];
            let mut i = 0;
            while i < at.len() && i < 8 {
                for above in extends.get(&at[i]).into_iter().flatten() {
                    for one in [above.clone(), format!("{above}.json")] {
                        if !at.contains(&one) {
                            at.push(one);
                        }
                    }
                }
                i += 1;
            }
            for file in at {
                for (pattern, places) in paths.get(&file).into_iter().flatten() {
                    self.paths.push((dir(&unit.path), pattern.clone(), places.clone()));
                }
            }
        }
        self.paths.sort_by_key(|p| (std::cmp::Reverse(p.0.len()), p.1 == "*"));
        self.needs.sort_by_key(|n| std::cmp::Reverse(n.0.len()));
        self.published.sort_by_key(|p| p.0.ends_with('*'));
        for list in self.installed.values_mut() {
            list.sort_by_key(|(above, name, _)| (std::cmp::Reverse(above.len()), name.contains('*')));
        }
    }

    fn class(&self, id: Id) -> &'p ClassDecl {
        &self.units[id.unit as usize].classes[id.item as usize]
    }

    fn function(&self, id: Id) -> &'p FnDecl {
        &self.units[id.unit as usize].functions[id.item as usize]
    }

    fn alias(&self, id: Id) -> Option<&'p Ex> {
        let script = self.units[id.unit as usize].script.as_ref()?;
        script.classes.get(id.item as usize)?.alias.as_ref()
    }

    fn whole(&self, id: Id) -> Id {
        self.first.get(&id).copied().unwrap_or(id)
    }

    fn pieces(&self, id: Id) -> Vec<Id> {
        self.pieces.get(&id).cloned().unwrap_or_else(|| vec![id])
    }

    fn js(&self, u: u32) -> bool {
        self.units[u as usize].lang == Lang::JavaScript
    }

    #[allow(clippy::type_complexity)]
    fn round(&self, p: &Project) -> (Vec<(u32, Vec<Answer>)>, HashMap<(Id, u16), (T, bool)>) {
        let todo: Vec<u32> = (0..self.units.len() as u32)
            .filter(|u| is(&self.units[*u as usize]) && !self.units[*u as usize].library)
            .collect();
        let parts = parallel(&todo, || Eval::new(self, p), |eval, u| {
            let mut seen = Seen::default();
            let calls = &self.units[u as usize].calls;
            let answers: Vec<_> = calls.iter().map(|c| eval.answer(u, c, &mut seen)).collect();
            (answers, seen)
        });
        let mut answers = Vec::new();
        // Names of calls that may go anywhere.
        let mut lost: HashSet<&str> = HashSet::new();
        let mut seen: HashMap<(Id, u16), (Vec<T>, bool, bool)> = HashMap::new();
        for (u, (list, passed)) in parts {
            for (site, answer) in self.units[u as usize].calls.iter().zip(&list) {
                if let (Target::Unknown(_) | Target::OneOf(_), Ex::Member(_, name) | Ex::Name(name)) = (&answer.target, &site.callee) {
                    lost.insert(name);
                }
            }
            answers.push((u, list));
            for (id, i, ty, guess) in passed {
                let (types, sure, near) = seen.entry((id, i)).or_insert((Vec::new(), true, false));
                *sure &= !guess && !unknown(&ty) && types.len() < 16;
                // What tests alone call is called by others too.
                *near |= tests(&self.units[u as usize].path) == tests(&self.units[id.unit as usize].path);
                if types.len() < 16 && !types.contains(&ty) {
                    types.push(ty);
                }
            }
        }
        let seen = seen
            .into_iter()
            .map(|((id, i), (types, sure, near))| {
                let decl = self.function(id);
                // Every caller is seen, and what each one gives is known.
                let sure = sure
                    && near
                    && !self.units[id.unit as usize].script.as_ref().is_some_and(|s| s.functions[id.item as usize].escapes)
                    && match decl.owner {
                        Owner::Class(c) if &*decl.name == "constructor" => {
                            !lost.contains(&*self.class(Id { unit: id.unit, item: c }).name)
                        }
                        Owner::None => !lost.contains(&*decl.name),
                        _ => !lost.contains(&*decl.name) && p.by_name.get(&decl.name).is_some_and(|n| n.len() == 1),
                    };
                ((id, i), (join(types), sure))
            })
            .filter(|(_, (ty, _))| *ty != T::Null)
            .collect();
        (answers, seen)
    }
}

/// Function, parameter, type of the argument, and whether that is a guess.
type Seen = Vec<(Id, u16, T, bool)>;

fn tests(path: &str) -> bool {
    path.contains("test") || path.contains("spec")
}

/// Evaluation state; one per thread.
struct Eval<'p> {
    p: &'p Project,
    w: &'p World<'p>,
    cache: RefCell<HashMap<(u8, u32, u32, u32), Option<(T, bool)>>>,
    calls: RefCell<HashMap<(usize, usize), Option<(T, bool)>>>,
    lines: RefCell<HashMap<Id, Arc<Line>>>,
    lining: RefCell<HashSet<Id>>,
    found: RefCell<HashMap<(u32, Name), Option<u32>>>,
    guess: Cell<bool>,
    depth: Cell<u32>,
}

/// A class, its ancestors in lookup order, and whether some are out of reach.
#[derive(Debug, Default)]
struct Line {
    classes: Vec<(Id, Types)>,
    outside: Vec<Name>,
    unknown: bool,
    /// What an index gives when no member has the name.
    open: Vec<T>,
}

// Kinds of cached facts.
const EXPORT: u8 = 0;
const LOCAL: u8 = 1;
const RETURN: u8 = 2;
const FIELD: u8 = 3;
const PARAM: u8 = 4;
const DECLARED: u8 = 5;
const ALIAS: u8 = 6;
const WANT: u8 = 7;
const BOUND: u8 = 8;
const DEFAULT: u8 = 9;

fn join(parts: Vec<T>) -> T {
    let mut out: Vec<T> = Vec::new();
    for part in parts {
        match part {
            T::Or(many) => {
                for m in many.iter() {
                    if !out.contains(m) {
                        out.push(m.clone());
                    }
                }
            }
            other if !out.contains(&other) => out.push(other),
            _ => {}
        }
    }
    match out.len() {
        0 => NONE,
        1 => out.remove(0),
        n if n > 24 && !out.iter().all(|t| matches!(t, T::Text(_))) => T::Unknown(Why::Mixed),
        _ => T::Or(out.into()),
    }
}

fn unknown(ty: &T) -> bool {
    matches!(ty, T::Unknown(_))
}

fn free(ty: &T, out: &mut Vec<Name>) {
    match ty {
        T::Obj(_, many) | T::Tuple(many) | T::Or(many) | T::And(many) | T::Rel(_, many) => {
            many.iter().for_each(|t| free(t, out));
        }
        T::Var(name) if !out.contains(name) => out.push(name.clone()),
        T::Callable(many, ret) | T::Given(ret, many) => {
            many.iter().for_each(|t| free(t, out));
            free(ret, out);
        }
        T::Fn(_, Some(receiver)) => free(receiver, out),
        T::Dual(a, b) => {
            free(a, out);
            free(b, out);
        }
        _ => {}
    }
}

fn waits(ty: &T) -> bool {
    match ty {
        T::Var(name) => &**name != "this",
        T::Obj(_, many) | T::Tuple(many) | T::Or(many) | T::And(many) | T::Rel(_, many) => many.iter().any(waits),
        T::Callable(many, ret) | T::Given(ret, many) => many.iter().any(waits) || waits(ret),
        _ => false,
    }
}

impl<'p> Eval<'p> {
    fn new(w: &'p World<'p>, p: &'p Project) -> Self {
        Self {
            p,
            w,
            cache: RefCell::default(),
            calls: RefCell::default(),
            lines: RefCell::default(),
            lining: RefCell::default(),
            found: RefCell::default(),
            guess: Cell::new(false),
            depth: Cell::new(0),
        }
    }

    /// Memoised, and `Deep` when it needs itself.
    fn cached(&self, kind: u8, u: u32, a: u32, b: u32, f: impl FnOnce() -> T) -> T {
        let key = (kind, u, a, b);
        if let Some(found) = self.cache.borrow().get(&key) {
            return match found {
                Some((ty, guess)) => {
                    self.guess.set(self.guess.get() | guess);
                    ty.clone()
                }
                None => T::Unknown(Why::Deep),
            };
        }
        self.cache.borrow_mut().insert(key, None);
        let before = self.guess.replace(false);
        let ty = f();
        self.cache.borrow_mut().insert(key, Some((ty.clone(), self.guess.get())));
        self.guess.set(before | self.guess.get());
        ty
    }

    fn native(&self, id: Option<Id>, name: &str) -> T {
        match id {
            Some(id) => T::Obj(id, Arc::new([])),
            None => T::LibObj(name.into()),
        }
    }

    fn string(&self) -> T {
        self.native(self.w.natives.string, "String")
    }

    fn number(&self) -> T {
        self.native(self.w.natives.number, "Number")
    }

    fn array(&self, of: T) -> T {
        match self.w.natives.array {
            Some(id) => T::Obj(id, vec![of].into()),
            None => T::LibObj("Array".into()),
        }
    }

    // Names.

    fn within(&self, space: Space, name: &str) -> Option<&[Id]> {
        self.w.names.get(&space)?.get(name).map(Vec::as_slice)
    }

    fn global(&self, name: &str) -> Option<T> {
        let ids = self.within(Space::Global, name)?;
        // What the project says about a name wins over a library.
        let mut own: Vec<Id> = ids.iter().copied().filter(|i| !self.w.units[i.unit as usize].library).collect();
        // Its declaration speaks for every build of it.
        let told = |i: &Id| self.w.units[i.unit as usize].path.contains(".d.");
        if own.len() > 1 && own.iter().any(told) {
            own.retain(told);
            return Some(self.combine(&own));
        }
        if !own.is_empty() && own.len() < ids.len() {
            let mine = self.combine(&own);
            if !matches!(&mine, T::Class(c) if self.only_type(*c)) {
                return Some(mine);
            }
        }
        Some(self.combine(ids))
    }

    fn named(&self, u: u32, name: &str) -> T {
        let home = self.w.home[u as usize];
        if home != Space::Global {
            if let Some(ids) = self.within(home, name) {
                return self.combine(ids);
            }
        } else {
            let own: Vec<Id> = self.within(home, name).into_iter().flatten().copied().filter(|i| i.unit == u).collect();
            if !own.is_empty() && !self.w.units[u as usize].library {
                return self.combine(&own);
            }
        }
        if let Some(ty) = self.global(name) {
            return ty;
        }
        if let Some(ty) = self.packaged(u, name) {
            return ty;
        }
        match name {
            "globalThis" => T::Global,
            "undefined" => T::Null,
            _ => T::Unknown(Why::Name),
        }
    }

    /// `describe`, `expect`: global names of a package the project depends on.
    fn packaged(&self, u: u32, name: &str) -> Option<T> {
        let unit = &self.w.units[u as usize];
        let with: Vec<(&Name, &[Id])> = (0..self.w.packages.len())
            .filter_map(|i| Some((&self.w.packages[i], self.within(Space::Package(i as u32), name)?)))
            .collect();
        if with.is_empty() {
            return None;
        }
        if unit.library {
            let own = package_of(&unit.path).map(|p| p.1);
            let same = with.iter().find(|(package, _)| own.as_deref() == Some(&***package));
            return same.or(with.first()).map(|(_, ids)| self.combine(ids));
        }
        for (dir, needs) in &self.w.needs {
            let inside = dir.is_empty() || unit.path.strip_prefix(dir.as_str()).is_some_and(|r| r.starts_with('/'));
            let needed = |p: &Name| needs.contains(p) || needs.contains(format!("@types/{p}").as_str());
            if let Some((_, ids)) = with.iter().find(|(package, _)| inside && needed(package)) {
                return Some(self.combine(ids));
            }
        }
        // A workspace keeps its test library in one place.
        let anyone = |p: &Name| self.w.needs.iter().any(|(_, n)| n.contains(p) || n.contains(format!("@types/{p}").as_str()));
        let mut used = with.iter().filter(|(p, _)| anyone(p));
        match (used.next(), used.next()) {
            (Some((_, ids)), None) => Some(self.combine(ids)),
            _ => None,
        }
    }

    fn only_type(&self, id: Id) -> bool {
        matches!(self.w.class(id).op, Op::Interface | Op::Alias)
    }

    /// Everything one name was given: overloads, a type and a value.
    fn combine(&self, ids: &[Id]) -> T {
        let (mut functions, mut types, mut values, mut spaces) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for id in ids {
            let ty = self.cached(EXPORT, id.unit, id.item, 0, || {
                self.eval(id.unit, &self.w.units[id.unit as usize].exports[id.item as usize].1)
            });
            let mut value = |ty: T| match ty {
                T::Fn(more, None) => functions.extend(more.iter().copied()),
                T::Class(c) if self.w.class(c).op == Op::Namespace => spaces.push(c),
                other if !values.contains(&other) => values.push(other),
                _ => {}
            };
            match ty {
                T::Class(c) if self.only_type(c) => {
                    if !types.contains(&T::Class(c)) {
                        types.push(T::Class(c));
                    }
                }
                T::Dual(a, b) => {
                    types.push((*a).clone());
                    value((*b).clone());
                }
                other => value(other),
            }
        }
        functions.dedup();
        let value = if !functions.is_empty() {
            Some(T::Fn(functions.into(), None))
        } else if !values.is_empty() {
            // `Class` next to an import of itself.
            Some(if values.len() > 1 && values.iter().any(|v| !unknown(v)) {
                join(values.into_iter().filter(|v| !unknown(v)).collect())
            } else {
                join(values)
            })
        } else {
            spaces.first().map(|s| T::Class(*s))
        };
        match (types.into_iter().next(), value) {
            (Some(ty), Some(value)) => T::Dual(ty.into(), value.into()),
            (Some(one), None) | (None, Some(one)) => one,
            _ => T::Unknown(Why::Name),
        }
    }

    /// `ex` where a type is written: the values of the same name are not asked,
    /// one of them may be declared with this very type.
    fn meant(&self, u: u32, ex: &Ex) -> T {
        let among = |ids: Option<&[Id]>| -> Option<T> {
            let types: Vec<Id> = ids?
                .iter()
                .copied()
                .filter(|id| {
                    let ex = &self.w.units[id.unit as usize].exports[id.item as usize].1;
                    matches!(ex, Ex::Class(_) | Ex::Import(..) | Ex::Name(_))
                })
                .collect();
            (!types.is_empty()).then(|| self.combine(&types))
        };
        match ex {
            Ex::Name(name) => {
                let home = self.w.home[u as usize];
                among(self.within(home, name))
                    .or_else(|| among(self.within(Space::Global, name)))
                    .unwrap_or_else(|| self.eval(u, ex))
            }
            Ex::Member(of, name) => {
                let space = match self.meant(u, of) {
                    T::Dual(ty, value) => {
                        let space = |t: &T| matches!(t, T::Class(c) if self.w.class(*c).op == Op::Namespace);
                        if space(&ty) { (*ty).clone() } else { (*value).clone() }
                    }
                    other => other,
                };
                if let T::Class(c) = &space {
                    let path = &self.w.class(*c).path;
                    let (home, path) = match path.strip_prefix("global.") {
                        Some(path) => (self.w.wide[c.unit as usize], path),
                        None => (self.w.home[c.unit as usize], &**path),
                    };
                    if let Some(ty) = among(self.within(home, &format!("{path}.{name}"))) {
                        return ty;
                    }
                }
                self.member(u, &space, name)
            }
            _ => self.eval(u, ex),
        }
    }

    fn value_of(&self, ty: T) -> T {
        match ty {
            T::Dual(_, value) => (*value).clone(),
            other => other,
        }
    }

    // Modules.

    fn module_at(&self, path: &str, js: bool) -> Option<u32> {
        let bared = bare(path);
        let mut tries = Vec::new();
        for base in [path, bared] {
            for end in if js { ["", ".d", "/index", "/index.d"] } else { [".d", "", "/index.d", "/index"] } {
                tries.push(if base.is_empty() { end.trim_start_matches('/').to_owned() } else { format!("{base}{end}") });
            }
        }
        tries.iter().find_map(|t| self.w.modules.get(t.as_str()).copied())
    }

    fn module(&self, u: u32, written: &str) -> Option<u32> {
        let key = (u, Name::from(written));
        if let Some(found) = self.found.borrow().get(&key) {
            return *found;
        }
        let found = self.search(u, written);
        self.found.borrow_mut().insert(key, found);
        found
    }

    fn search(&self, u: u32, written: &str) -> Option<u32> {
        let unit = &self.w.units[u as usize];
        let js = self.w.js(u);
        let written = written.split('?').next().unwrap_or(written);
        let dir = unit.path.rsplit_once('/').map_or("", |(d, _)| d);
        if written.starts_with('.') {
            let path = path_join(dir, written);
            if let Some(found) = self.module_at(&path, js) {
                return Some(found);
            }
            if let Some(found) = self.w.roots.get(&path).and_then(|r| r.iter().find_map(|p| self.module_at(p, js))) {
                return Some(found);
            }
            if unit.library {
                return None;
            }
            // Built files are not there: what they are built from is.
            let parts: Vec<&str> = path.split('/').collect();
            let built = parts.iter().rposition(|p| matches!(*p, "dist" | "build" | "out" | "lib" | "es" | "cjs" | "esm"))?;
            return ["src", "lib", "source", ""].iter().find_map(|from| {
                let path = [&parts[..built], &[from], &parts[built + 1..]].concat();
                self.module_at(&path_join("", &path.join("/")), js)
            });
        }
        let written = written.strip_prefix("node:").unwrap_or(written);
        let below = |place: &str| place.is_empty() || dir == place || dir.strip_prefix(place).is_some_and(|r| r.starts_with('/'));
        let library = |name: &str| {
            let described = |found: &u32| self.w.units[self.w.members[*found as usize][0] as usize].library;
            let found = self.w.modules.get(format!("node/{name}").as_str()).copied().filter(described);
            found.or_else(|| {
                let all = self.w.installed.get(package(name))?.iter().filter(|i| below(&i.0));
                all.flat_map(|(_, pattern, places)| filled(pattern, places, name)).find_map(|p| self.module_at(&p, false)).filter(described)
            })
        };
        if unit.library {
            return library(written);
        }
        let fill = |pattern: &str, places: &[String]| filled(pattern, places, written).iter().find_map(|p| self.module_at(p, js));
        for (place, pattern, places) in &self.w.paths {
            if below(place) {
                if let Some(found) = fill(pattern, places) {
                    return Some(found);
                }
            }
        }
        for (pattern, places) in &self.w.published {
            if let Some(found) = fill(pattern, places) {
                return Some(found);
            }
        }
        if let Some(found) = library(written) {
            return Some(found);
        }
        // The usual aliases, when no file declares them.
        let rest = written.strip_prefix("@/").or_else(|| written.strip_prefix("~/"))?;
        let mut above = dir;
        loop {
            for root in ["src/", ""] {
                let place = path_join(above, &format!("{root}{rest}"));
                if let Some(found) = self.module_at(&place, js) {
                    return Some(found);
                }
            }
            if above.is_empty() {
                return None;
            }
            above = above.rsplit_once('/').map_or("", |(d, _)| d);
        }
    }

    fn exported(&self, module: u32, name: &str, depth: u32) -> Option<T> {
        let space = Space::Module(module);
        if let Some(ids) = self.within(space, name) {
            return Some(self.combine(ids));
        }
        if depth > 8 {
            return None;
        }
        let mut outside = None;
        if name != "default" {
            for u in &self.w.members[module as usize] {
                for star in &self.w.units[*u as usize].stars {
                    if star.contains('\0') {
                        continue;
                    }
                    match self.module(*u, star) {
                        Some(from) if from != module => {
                            if let Some(ty) = self.exported(from, name, depth + 1) {
                                if !matches!(ty, T::Lib(_)) {
                                    return Some(ty);
                                }
                                outside = Some(ty);
                            }
                        }
                        Some(_) => {}
                        None => outside = Some(T::Lib(format!("{star}.{name}").into())),
                    }
                }
            }
        }
        if let Some(ids) = self.within(space, "=") {
            let whole = self.combine(ids);
            if name == "default" {
                return Some(whole);
            }
            let ty = self.member(module, &whole, name);
            return (!unknown(&ty)).then_some(ty);
        }
        if name == "default" {
            let first = self.w.members[module as usize][0];
            let unit = &self.w.units[first as usize];
            if unit.library || unit.lang == Lang::JavaScript {
                return Some(T::Module(module));
            }
        }
        // A global script imported as a module.
        let first = self.w.members[module as usize][0];
        if self.w.home[first as usize] != space {
            return self.within(self.w.home[first as usize], name).map(|ids| self.combine(ids));
        }
        outside
    }

    fn whole_module(&self, module: u32) -> T {
        match self.within(Space::Module(module), "=") {
            Some(ids) => self.combine(ids),
            None => T::Module(module),
        }
    }

    // Classes.

    fn vars(&self, id: Id) -> &'p [Name] {
        &self.w.class(id).vars
    }

    /// One value per name: given, or by default.
    fn filled(&self, names: &[Name], args: &[T]) -> Vec<T> {
        let mut out: Vec<T> = args.iter().take(names.len()).cloned().collect();
        while out.len() < names.len() {
            let name = &names[out.len()];
            let default = self.default(name);
            out.push(if waits(&default) { self.subst(&default, &names[..out.len()], &out) } else { default });
        }
        out
    }

    fn default(&self, name: &Name) -> T {
        let Some((u, i)) = self.w.bounds.get(name).copied() else { return T::Unknown(Why::Parameter) };
        let Bound { ex: bound, default, .. } = &self.w.units[u as usize].bounds[i as usize];
        if *default != Ex::Unknown {
            return self.cached(DEFAULT, u, i, 0, || self.eval(u, default));
        }
        if *bound != Ex::Unknown {
            return self.bound(name);
        }
        T::Unknown(Why::Parameter)
    }

    fn bound(&self, name: &Name) -> T {
        let Some((u, i)) = self.w.bounds.get(name).copied() else { return T::Unknown(Why::Parameter) };
        let bound = &self.w.units[u as usize].bounds[i as usize].ex;
        if *bound == Ex::Unknown {
            return T::Unknown(Why::Parameter);
        }
        self.cached(BOUND, u, i, 0, || self.eval(u, bound))
    }

    fn line(&self, id: Id) -> Arc<Line> {
        if let Some(line) = self.lines.borrow().get(&id) {
            return line.clone();
        }
        if !self.lining.borrow_mut().insert(id) {
            return Arc::default();
        }
        let own: Types = self.vars(id).iter().cloned().map(T::Var).collect();
        let mut line = Line::default();
        let pieces = self.w.pieces(id);
        for piece in &pieces {
            line.classes.push((*piece, own.clone()));
        }
        for piece in pieces {
            for base in &self.w.class(piece).bases {
                let base = self.eval(piece.unit, base);
                let base = if piece == id { base } else { self.subst(&base, self.vars(piece), &own) };
                self.inherit(id, &mut line, &base, 0);
            }
        }
        self.lining.borrow_mut().remove(&id);
        let line = Arc::new(line);
        self.lines.borrow_mut().insert(id, line.clone());
        line
    }

    fn inherit(&self, id: Id, line: &mut Line, base: &T, depth: u32) {
        if depth > 8 {
            line.unknown = true;
            return;
        }
        match base {
            T::Null => {}
            T::Class(b) => self.inherit(id, line, &T::Obj(*b, Arc::new([])), depth + 1),
            T::Given(of, args) => match &**of {
                T::Dual(ty, _) => self.inherit(id, line, &T::Given(ty.clone(), args.clone()), depth + 1),
                T::Class(b) => self.inherit(id, line, &T::Obj(*b, args.clone()), depth + 1),
                other => self.inherit(id, line, other, depth + 1),
            },
            T::Dual(ty, value) => {
                let pick = if matches!(**ty, T::Class(_)) { ty } else { value };
                self.inherit(id, line, pick, depth + 1);
            }
            T::And(parts) | T::Or(parts) => parts.iter().for_each(|p| self.inherit(id, line, p, depth + 1)),
            T::Obj(b, args) => {
                if self.w.alias(*b).is_some() {
                    let opened = self.instance(*b, args.clone());
                    return self.inherit(id, line, &opened, depth + 1);
                }
                let b = self.w.whole(*b);
                if b == id {
                    return;
                }
                let above = self.line(b);
                let names = self.vars(b);
                let args = self.filled(names, args);
                for (class, their) in &above.classes {
                    if !line.classes.iter().any(|(c, _)| c == class) {
                        line.classes.push((*class, their.iter().map(|t| self.subst(t, names, &args)).collect()));
                    }
                }
                line.outside.extend(above.outside.iter().cloned());
                line.unknown |= above.unknown;
                line.open.extend(above.open.iter().map(|t| self.subst(t, names, &args)));
            }
            // `Pick<T, …>`, `Partial<T>` as a parent.
            T::Rel(Rel::Mapped, parts) => match &parts[2] {
                T::Rel(Rel::At, inner) if inner[1] == parts[0] => self.inherit(id, line, &inner[0], depth + 1),
                _ => line.open.push(base.clone()),
            },
            // What a constructor held in a variable builds.
            T::Rel(Rel::Builds, parts) => match &parts[0] {
                T::Callable(_, ret) => self.inherit(id, line, ret, depth + 1),
                _ => line.unknown = true,
            },
            T::Lib(name) | T::LibObj(name) => line.outside.push(name.clone()),
            _ => line.unknown = true,
        }
    }

    /// Class `id` with these arguments, an alias being what it stands for.
    fn instance(&self, id: Id, args: Types) -> T {
        let class = self.w.class(id);
        if class.op != Op::Alias || self.w.alias(id).is_none() {
            return T::Obj(self.w.whole(id), args);
        }
        if &*class.name == "Awaited" && args.len() == 1 && self.w.units[id.unit as usize].library {
            return self.awaited(&args[0]);
        }
        if let Some(None) = self.cache.borrow().get(&(ALIAS, id.unit, id.item, 0)) {
            // Written with itself: opened when it is asked for something.
            return T::Obj(id, args);
        }
        let alias = self.w.alias(id).expect("just seen");
        let ty = self.cached(ALIAS, id.unit, id.item, 0, || self.eval(id.unit, alias));
        let names = self.vars(id);
        if names.is_empty() {
            return ty;
        }
        self.subst(&ty, names, &self.filled(names, &args))
    }

    fn field(&self, class: Id, f: usize) -> T {
        self.cached(FIELD, class.unit, class.item, f as u32, || self.eval(class.unit, &self.w.class(class).fields[f].1))
    }

    /// Member `name` of class `id`; `Member` when it is known to have none.
    fn find(&self, id: Id, args: &[T], name: &str, fixed: bool, skip: bool, receiver: &T) -> T {
        if self.w.class(id).op == Op::Alias && !fixed && self.w.alias(id).is_some() {
            return match self.instance(id, args.to_vec().into()) {
                T::Obj(same, _) if same == id => T::Unknown(Why::Deep),
                opened => self.member(id.unit, &opened, name),
            };
        }
        let id = self.w.whole(id);
        let line = self.line(id);
        let vars = self.vars(id);
        let own = self.w.pieces(id).len();
        let args = if vars.is_empty() { Vec::new() } else { self.filled(vars, args) };
        let stored: Name = if fixed { format!("static.{name}").into() } else { name.into() };
        for (at, (class, their)) in line.classes.iter().enumerate().skip(if skip { own } else { 0 }) {
            let bind = |ty: T| {
                if !waits(&ty) {
                    return ty;
                }
                let ty = self.subst(&ty, self.vars(*class), their);
                self.subst(&ty, vars, &args)
            };
            let right = |f: &Id| (self.w.function(*f).flags & flag::STATIC != 0) == fixed;
            let of = |class: &Id| -> Vec<Id> {
                let list = self.w.methods.get(class).and_then(|m| m.get(name));
                list.into_iter().flatten().copied().filter(right).collect()
            };
            let mut ids = of(class);
            if !ids.is_empty() {
                if self.w.function(ids[0]).flags & flag::ACCESSOR != 0 {
                    let getter = ids.iter().find(|f| self.w.function(**f).params.is_empty());
                    let ty = match getter {
                        Some(f) => self.returned(*f),
                        None => self.parameter(ids[0], 0),
                    };
                    return self.with_this(bind(ty), receiver);
                }
                // The other pieces of the same interface hold more overloads.
                let first = self.w.whole(*class);
                for (other, _) in line.classes[at + 1..].iter() {
                    if self.w.whole(*other) == first {
                        ids.extend(of(other));
                    }
                }
                return T::Fn(ids.into(), Some(Arc::new(receiver.clone())));
            }
            let decl = self.w.class(*class);
            if let Some(f) = decl.fields.iter().position(|(n, _)| **n == *stored) {
                if decl.op == Op::Enum {
                    return match self.field(*class, f) {
                        T::Text(_) => self.string(),
                        _ => self.number(),
                    };
                }
                return self.with_this(bind(self.field(*class, f)), receiver);
            }
            if decl.op == Op::Enum && fixed {
                if let Some(f) = decl.fields.iter().position(|(n, _)| **n == *name) {
                    return match self.field(*class, f) {
                        T::Text(_) => self.string(),
                        _ => self.number(),
                    };
                }
            }
            if fixed {
                // `namespace A` next to `class A`, `A.b = …`.
                if let Some(ty) = self.inner(class.unit, &decl.path, name) {
                    return ty;
                }
            }
        }
        if !fixed {
            for (class, their) in &line.classes {
                let decl = self.w.class(*class);
                let digits = name.bytes().all(|b| b.is_ascii_digit());
                for key in ["[number]", "[string]"] {
                    if key == "[number]" && !digits {
                        continue;
                    }
                    if let Some(f) = decl.fields.iter().position(|(n, _)| &**n == key) {
                        let ty = self.subst(&self.field(*class, f), self.vars(*class), their);
                        return self.subst(&ty, vars, &args);
                    }
                }
            }
            for open in &line.open {
                let ty = self.member(id.unit, &self.subst(open, vars, &args), name);
                if !unknown(&ty) {
                    return ty;
                }
            }
        }
        if !line.unknown {
            if let [one, ..] = line.outside.as_slice() {
                return T::Lib(format!("{one}.{name}").into());
            }
            if fixed && name == "prototype" {
                return T::Obj(id, Arc::new([]));
            }
            // `this` of a literal whose methods go to a class.
            if let Some(hosts) = self.w.hosts.get(&id).filter(|_| !fixed) {
                return join(hosts.iter().map(|h| self.find(*h, &[], name, false, false, receiver)).collect());
            }
            // Every function, every object has a few more.
            let last = if fixed { self.w.natives.function } else { self.w.natives.object };
            if let Some(last) = last.filter(|l| *l != id) {
                return self.find(last, &[], name, false, false, receiver);
            }
            return T::Unknown(Why::Member);
        }
        T::Unknown(Why::Mixed)
    }

    /// `path.name`, where `path` is a namespace, a class or a function of unit `u`.
    fn inner(&self, u: u32, path: &str, name: &str) -> Option<T> {
        if path.is_empty() {
            return None;
        }
        let home = self.w.home[u as usize];
        if let Some(path) = path.strip_prefix("global.") {
            return self.within(self.w.wide[u as usize], &format!("{path}.{name}")).map(|ids| self.combine(ids));
        }
        let full = format!("{path}.{name}");
        let ids = self.within(home, &full)?;
        // Scripts share one space: the same path in another file is another thing.
        let own: Vec<Id> = ids.iter().copied().filter(|i| i.unit == u).collect();
        let own = if self.w.units[u as usize].library || own.is_empty() { ids } else { &own };
        Some(self.combine(own))
    }

    fn with_this(&self, ty: T, receiver: &T) -> T {
        let this = match receiver {
            T::Class(c) => T::Obj(*c, Arc::new([])),
            T::Super(c, _) => T::Obj(*c, Arc::new([])),
            other => other.clone(),
        };
        self.subst(&ty, &["this".into()], &[this])
    }

    fn member(&self, u: u32, of: &T, name: &str) -> T {
        if self.depth.get() >= MAX_DEPTH {
            return T::Unknown(Why::Deep);
        }
        self.depth.set(self.depth.get() + 1);
        let ty = self.member_of(u, of, name);
        self.depth.set(self.depth.get() - 1);
        ty
    }

    fn member_of(&self, u: u32, of: &T, name: &str) -> T {
        match of {
            T::Obj(id, args) => self.find(*id, args, name, false, false, of),
            T::Class(id) => {
                let class = self.w.class(*id);
                if class.op == Op::Namespace {
                    return self.inner(id.unit, &class.path, name).unwrap_or(T::Unknown(Why::Name));
                }
                self.find(*id, &[], name, true, false, of)
            }
            T::Super(id, fixed) => self.find(*id, &[], name, *fixed, true, of),
            T::Module(m) => self.exported(*m, name, 0).unwrap_or(T::Unknown(Why::Name)),
            T::Global => self.global(name).unwrap_or(T::Unknown(Why::Name)),
            T::Lib(n) | T::LibObj(n) => T::Lib(format!("{n}.{name}").into()),
            T::Text(_) => self.member(u, &self.string(), name),
            T::Tuple(parts) => {
                if let Some(part) = name.parse::<usize>().ok().and_then(|i| parts.get(i)) {
                    return part.clone();
                }
                self.member(u, &self.array(self.element(of)), name)
            }
            T::Or(parts) => {
                let found: Vec<T> = parts.iter().filter(|t| **t != T::Null).map(|t| self.member(u, t, name)).collect();
                // Where the member does not exist, the call would fail.
                let known: Vec<T> = found.iter().filter(|t| !matches!(t, T::Unknown(Why::Member))).cloned().collect();
                join(if known.is_empty() { found } else { known })
            }
            T::And(parts) => {
                let mut last = T::Unknown(Why::Member);
                for part in parts.iter() {
                    match self.member(u, part, name) {
                        T::Unknown(why) => {
                            if last == T::Unknown(Why::Member) {
                                last = T::Unknown(why);
                            }
                        }
                        // What every object has is asked last.
                        found if self.common(&found) => last = found,
                        found => return found,
                    }
                }
                last
            }
            T::Fn(ids, _) => {
                let decl = self.w.function(ids[0]);
                if let Some(ty) = self.inner(ids[0].unit, &decl.path, name) {
                    return ty;
                }
                self.function_member(u, of, name)
            }
            T::Callable(..) | T::Rel(Rel::Builds, _) => self.function_member(u, of, name),
            T::Given(of, _) => self.member(u, of, name),
            T::Dual(_, value) => self.member(u, value, name),
            T::Var(var) => {
                let bound = self.bound(var);
                if matches!(&bound, T::Var(v) if v == var) {
                    return T::Unknown(Why::Parameter);
                }
                self.member(u, &bound, name)
            }
            T::Rel(Rel::Mapped, parts) => {
                let T::Var(key) = &parts[0] else { return NONE };
                let text = T::Text(name.into());
                match &parts[1] {
                    T::Text(_) if parts[1] != text => return T::Unknown(Why::Member),
                    T::Or(keys) if keys.iter().all(|k| matches!(k, T::Text(_))) && !keys.contains(&text) => {
                        return T::Unknown(Why::Member);
                    }
                    T::Rel(Rel::Keyof, of) => match self.member(u, &of[0], name) {
                        found if found == T::Unknown(Why::Member) || self.common(&found) => return T::Unknown(Why::Member),
                        _ => {}
                    },
                    _ => {}
                }
                self.subst(&parts[2], &[key.clone()], &[text])
            }
            T::Rel(Rel::Keyof, _) => self.member(u, &self.string(), name),
            T::Rel(Rel::Guard, _) => {
                let boolean = self.native(self.w.natives.boolean, "Boolean");
                self.member(u, &boolean, name)
            }
            T::Rel(..) => {
                let opened = self.opened(of);
                if matches!(opened, T::Rel(..)) { T::Unknown(Why::Parameter) } else { self.member(u, &opened, name) }
            }
            T::Null => NONE,
            T::Unknown(why) => T::Unknown(*why),
        }
    }

    fn function_member(&self, u: u32, of: &T, name: &str) -> T {
        match self.w.natives.function {
            Some(id) => self.find(id, &[], name, false, false, of),
            None => self.member(u, &T::LibObj("Function".into()), name),
        }
    }

    /// A member of `Object`.
    fn common(&self, ty: &T) -> bool {
        match ty {
            T::Fn(ids, _) => {
                let decl = self.w.function(ids[0]);
                matches!(decl.owner, Owner::Class(c) if Some(self.w.whole(Id { unit: ids[0].unit, item: c })) == self.w.natives.object)
            }
            _ => false,
        }
    }

    /// Type parameters replaced by their bounds.
    fn opened(&self, ty: &T) -> T {
        let mut names = Vec::new();
        free(ty, &mut names);
        if names.is_empty() {
            return ty.clone();
        }
        let values: Vec<T> = names
            .iter()
            .map(|n| match self.bound(n) {
                bound if waits(&bound) => T::Unknown(Why::Parameter),
                bound => bound,
            })
            .collect();
        self.subst(ty, &names, &values)
    }

    // Functions.

    fn returned(&self, id: Id) -> T {
        self.cached(RETURN, id.unit, id.item, 0, || {
            let decl = self.w.function(id);
            let ty = self.eval(id.unit, &decl.ret);
            if decl.annotated {
                return ty;
            }
            let ty = match ty {
                // A recursive function returns what its other branches return.
                T::Or(parts) => join(parts.iter().filter(|t| !matches!(t, T::Unknown(Why::Deep))).cloned().collect()),
                other => other,
            };
            if decl.flags & flag::ASYNC != 0 && decl.flags & flag::GENERATOR == 0 && decl.flags & flag::DECLARATION == 0 {
                return self.promise(self.awaited(&ty));
            }
            ty
        })
    }

    fn promise(&self, of: T) -> T {
        match self.w.natives.promise {
            Some(id) => T::Obj(id, vec![of].into()),
            None => T::LibObj("Promise".into()),
        }
    }

    /// The written type of parameter `i`, whatever callers pass.
    fn declared(&self, id: Id, i: usize) -> T {
        let decl = self.w.function(id);
        self.cached(DECLARED, id.unit, id.item, i as u32, || {
            decl.params[i].ty.as_ref().map_or(T::Unknown(Why::Parameter), |t| self.eval(id.unit, t))
        })
    }

    /// The type argument number `i` is held against.
    fn param_at(&self, id: Id, i: usize) -> T {
        let decl = self.w.function(id);
        let Some(last) = decl.params.len().checked_sub(1) else { return NONE };
        if i >= last && decl.params[last].variadic {
            return self.rest_at(&self.declared(id, last), i - last);
        }
        if i > last {
            return NONE;
        }
        self.declared(id, i)
    }

    fn rest_at(&self, ty: &T, i: usize) -> T {
        match ty {
            T::Tuple(parts) => match parts.get(i) {
                Some(T::Rel(Rel::Rest, of)) => self.element(&of[0]),
                Some(part) => part.clone(),
                None => match parts.last() {
                    Some(T::Rel(Rel::Rest, of)) => self.element(&of[0]),
                    _ => NONE,
                },
            },
            T::Var(_) => T::Rel(Rel::At, vec![ty.clone(), T::Text(i.to_string().into())].into()),
            other => self.element(other),
        }
    }

    /// Parameter `i` of what a place asks for.
    fn takes(&self, want: &T, i: usize, depth: u32) -> Option<T> {
        if depth > 6 {
            return None;
        }
        let good = |t: T| (!unknown(&t)).then_some(t);
        match want {
            T::Callable(params, _) => match params.get(i) {
                Some(T::Rel(Rel::Rest, of)) => good(self.rest_at(&of[0], 0)),
                Some(ty) => good(ty.clone()),
                None => match params.last() {
                    Some(T::Rel(Rel::Rest, of)) => good(self.rest_at(&of[0], i + 1 - params.len())),
                    _ => None,
                },
            },
            T::Fn(ids, receiver) => {
                let ty = self.param_at(ids[0], i);
                good(match receiver {
                    Some(receiver) => self.seen_from(ids[0], ty, receiver),
                    None => ty,
                })
            }
            T::Obj(id, args) => match self.find(*id, args, "()", false, false, want) {
                f @ T::Fn(..) => self.takes(&f, i, depth + 1),
                _ => None,
            },
            T::Or(parts) => {
                let found: Vec<T> = parts.iter().filter_map(|p| self.takes(p, i, depth + 1)).collect();
                (!found.is_empty()).then(|| join(found))
            }
            T::And(parts) => parts.iter().find_map(|p| self.takes(p, i, depth + 1)),
            T::Dual(_, value) => self.takes(value, i, depth + 1),
            T::Given(of, _) => self.takes(of, i, depth + 1),
            T::Var(name) => self.takes(&self.bound(name), i, depth + 1),
            T::Rel(Rel::Mapped | Rel::Keyof | Rel::Guard, _) => None,
            T::Rel(..) => match self.opened(want) {
                T::Rel(..) => None,
                other => self.takes(&other, i, depth + 1),
            },
            _ => None,
        }
    }

    /// `ty`, written in the class of method `id`, for this receiver.
    fn seen_from(&self, id: Id, ty: T, receiver: &T) -> T {
        if !matches!(ty, T::Var(_)) && !waits(&ty) && !mentions_this(&ty) {
            return ty;
        }
        let mut ty = ty;
        if let (T::Obj(class, args), Owner::Class(owner)) = (receiver, &self.w.function(id).owner) {
            let class = self.w.whole(*class);
            let owner = Id { unit: id.unit, item: *owner };
            let line = self.line(class);
            if let Some((_, their)) = line.classes.iter().find(|(c, _)| *c == owner) {
                ty = self.subst(&ty, self.vars(owner), their);
                let names = self.vars(class);
                ty = self.subst(&ty, names, &self.filled(names, args));
            }
        }
        self.with_this(ty, receiver)
    }

    /// Can these many arguments be given to `id`?
    fn arity(&self, id: Id, args: &[Arg]) -> bool {
        let decl = self.w.function(id);
        if args.iter().any(|a| a.name.is_some()) {
            return true;
        }
        let variadic = decl.params.iter().any(|p| p.variadic);
        let least = decl.params.iter().filter(|p| p.default.is_none() && !p.variadic).count();
        args.len() >= least && (variadic || args.len() <= decl.params.len())
    }

    /// The overload these arguments choose, among declarations when there are some.
    fn pick(&self, u: u32, ids: &[Id], args: &[Arg], receiver: Option<&T>, new: bool) -> Id {
        if ids.len() == 1 {
            return ids[0];
        }
        let bare = |id: &&Id| self.w.function(**id).flags & flag::DECLARATION != 0;
        let mut list: Vec<Id> = ids.iter().filter(bare).copied().collect();
        if list.is_empty() {
            list = ids.to_vec();
        }
        let _ = new;
        let fitting: Vec<Id> = list.iter().copied().filter(|id| self.arity(*id, args)).collect();
        if fitting.len() < 2 {
            return fitting.first().copied().unwrap_or(list[0]);
        }
        let given: Vec<T> = args.iter().map(|a| self.value_of(self.eval(u, &a.value))).collect();
        for id in &fitting {
            let fits = given.iter().enumerate().all(|(i, have)| {
                let mut want = self.param_at(*id, i);
                if let Some(receiver) = receiver {
                    want = self.seen_from(*id, want, receiver);
                }
                self.fits(have, &want, 0) != Fit::No
            });
            if fits {
                return *id;
            }
        }
        fitting[0]
    }

    /// Where the body is, when `id` is only one of its signatures.
    fn body(&self, id: Id, all: &[Id]) -> Id {
        let decl = self.w.function(id);
        if decl.flags & flag::DECLARATION == 0 {
            return id;
        }
        let same = |other: &&Id| {
            let o = self.w.function(**other);
            other.unit == id.unit && o.flags & flag::DECLARATION == 0 && o.path == decl.path
        };
        all.iter().find(same).copied().unwrap_or(id)
    }

    /// Names and values of the type parameters of a call to `id`.
    fn infer(&self, u: u32, id: Id, receiver: Option<&T>, given: &[T], args: &[Arg], callbacks: bool) -> (Vec<Name>, Vec<T>) {
        let names = self.w.function(id).vars.clone();
        let mut found: Vec<Option<T>> = given.iter().take(names.len()).cloned().map(Some).collect();
        found.resize(names.len(), None);
        if !names.is_empty() && given.is_empty() {
            for late in [false, true] {
                if late && !callbacks {
                    break;
                }
                for (i, arg) in args.iter().enumerate() {
                    if arg.name.is_some() || self.late(u, &arg.value) != late {
                        continue;
                    }
                    let mut want = self.param_at(id, i);
                    if !waits(&want) {
                        continue;
                    }
                    if let Some(receiver) = receiver {
                        want = self.seen_from(id, want, receiver);
                    }
                    let have = self.value_of(self.eval(u, &arg.value));
                    self.unify(&want, &have, &names, &mut found, 0);
                }
            }
        }
        let mut values: Vec<T> = Vec::new();
        for (i, value) in found.into_iter().enumerate() {
            values.push(match value {
                Some(value) => value,
                None => {
                    let default = self.default(&names[i]);
                    if waits(&default) { self.subst(&default, &names[..i], &values) } else { default }
                }
            });
        }
        (names, values)
    }

    /// A function whose parameters wait for the callee to be typed.
    fn late(&self, u: u32, value: &Ex) -> bool {
        match value {
            Ex::Function(f) => {
                let decl = &self.w.units[u as usize].functions[*f as usize];
                decl.flags & flag::LAMBDA != 0 && (decl.ret == Ex::Unknown || !decl.params.iter().all(|p| p.ty.is_some()) || !decl.annotated)
            }
            _ => false,
        }
    }

    fn unify(&self, want: &T, have: &T, names: &[Name], out: &mut [Option<T>], depth: u32) {
        if depth > 12 || !waits(want) {
            return;
        }
        match (want, have) {
            (T::Var(name), have) => {
                if let Some(i) = names.iter().position(|v| v == name) {
                    if unknown(have) || *have == T::Null {
                        return;
                    }
                    match &out[i] {
                        None => out[i] = Some(have.clone()),
                        Some(old) if old != have && !matches!((old, have), (T::Text(_), T::Text(_))) => {
                            if let T::Text(_) = old {
                                return;
                            }
                            // Two candidates: their union, unless one says less.
                            let both = join(vec![old.clone(), have.clone()]);
                            if !unknown(&both) {
                                out[i] = Some(both);
                            }
                        }
                        _ => {}
                    }
                }
            }
            (_, T::Dual(_, value)) => self.unify(want, value, names, out, depth + 1),
            (T::Or(parts), have) => {
                // `T | T[]`, `T | PromiseLike<T>`: the part with a structure goes first.
                let mut haves = vec![have.clone()];
                if let T::Or(many) = have {
                    haves = many.to_vec();
                }
                for have in haves {
                    let mut done = false;
                    for part in parts.iter().filter(|p| waits(p) && !matches!(p, T::Var(_))) {
                        if self.fits(&have, &self.opened(part), 0) == Fit::Yes {
                            self.unify(part, &have, names, out, depth + 1);
                            done = true;
                        }
                    }
                    let plain = parts.iter().filter(|p| !waits(p)).any(|p| self.fits(&have, p, 0) == Fit::Yes);
                    if !done && !plain {
                        for part in parts.iter().filter(|p| matches!(p, T::Var(_))) {
                            self.unify(part, &have, names, out, depth + 1);
                        }
                    }
                }
            }
            (T::And(parts), have) => parts.iter().for_each(|p| self.unify(p, have, names, out, depth + 1)),
            (_, T::Or(many)) if !matches!(want, T::Rel(..)) => {
                many.iter().filter(|t| **t != T::Null).for_each(|h| self.unify(want, h, names, out, depth + 1));
            }
            (T::Tuple(parts), T::Tuple(have)) => {
                for (i, part) in parts.iter().enumerate() {
                    if let T::Rel(Rel::Rest, of) = part {
                        let rest: Types = have.iter().skip(i).cloned().collect();
                        self.unify(&of[0], &T::Tuple(rest), names, out, depth + 1);
                    } else if let Some(h) = have.get(i) {
                        self.unify(part, h, names, out, depth + 1);
                    }
                }
            }
            (T::Obj(..), T::Tuple(_)) => {
                let array = self.array(self.element(have));
                self.unify(want, &array, names, out, depth + 1);
            }
            (T::Obj(w, wants), T::Obj(h, _)) => {
                if wants.is_empty() && !self.anonymous(*w) {
                    return;
                }
                if let Some(their) = self.as_class(have, *w) {
                    for (w, h) in wants.iter().zip(their.iter()) {
                        self.unify(w, h, names, out, depth + 1);
                    }
                    return;
                }
                let _ = h;
                self.unify_members(want, have, names, out, depth);
            }
            (T::Obj(..), T::Text(_)) => self.unify(want, &self.string(), names, out, depth + 1),
            (T::Callable(params, ret), _) => {
                let mut result = NONE;
                match have {
                    T::Fn(ids, receiver) => {
                        let id = *ids.last().expect("one");
                        let decl = self.w.function(id);
                        for (i, param) in params.iter().enumerate() {
                            if let T::Rel(Rel::Rest, of) = param {
                                // `(...args: A)`: the parameters as a tuple.
                                let rest: Types = (i..decl.params.len()).map(|j| self.param_at(id, j)).collect();
                                self.unify(&of[0], &T::Tuple(rest), names, out, depth + 1);
                            } else if decl.params.get(i).is_some_and(|p| p.ty.is_some()) {
                                self.unify(param, &self.param_at(id, i), names, out, depth + 1);
                            }
                        }
                        if waits(ret) {
                            result = self.returned(id);
                            if let Some(receiver) = receiver {
                                result = self.seen_from(id, result, receiver);
                            }
                        }
                    }
                    T::Callable(theirs, their) => {
                        for (w, h) in params.iter().zip(theirs.iter()) {
                            if let T::Rel(Rel::Rest, of) = w {
                                self.unify(&of[0], &T::Tuple(theirs.clone()), names, out, depth + 1);
                            } else {
                                self.unify(w, h, names, out, depth + 1);
                            }
                        }
                        result = (**their).clone();
                    }
                    T::Obj(id, args) => {
                        if let f @ T::Fn(..) = self.find(*id, args, "()", false, false, have) {
                            self.unify(want, &f, names, out, depth + 1);
                        }
                        return;
                    }
                    T::Class(id) => result = T::Obj(*id, Arc::new([])),
                    _ => {}
                }
                self.unify(ret, &result, names, out, depth + 1);
            }
            (T::Rel(Rel::Builds, parts), _) => {
                let built = match have {
                    T::Class(id) => T::Obj(*id, Arc::new([])),
                    T::Obj(id, args) => match self.find(*id, args, "new()", false, false, have) {
                        T::Fn(ids, _) => self.returned(ids[0]),
                        _ => return,
                    },
                    T::Rel(Rel::Builds, theirs) => match &theirs[0] {
                        T::Callable(_, ret) => (**ret).clone(),
                        _ => return,
                    },
                    _ => return,
                };
                if let T::Callable(_, ret) = &parts[0] {
                    self.unify(ret, &built, names, out, depth + 1);
                }
            }
            (T::Rel(Rel::Guard, parts), T::Rel(Rel::Guard, theirs)) => {
                self.unify(&parts[0], &theirs[0], names, out, depth + 1);
            }
            (T::Rel(Rel::Mapped, parts), _) => {
                // `{ [K in keyof T]: … }` against an object: `T` is that object.
                if let T::Rel(Rel::Keyof, of) = &parts[1] {
                    let same = matches!(&parts[2], T::Rel(Rel::At, inner) if inner[1] == parts[0]);
                    if same {
                        self.unify(&of[0], have, names, out, depth + 1);
                    }
                    return;
                }
                // `Record<K, V>`
                if let T::Obj(id, _) = have {
                    let fields = &self.w.class(*id).fields;
                    let values: Vec<T> = (0..fields.len().min(6)).map(|f| self.field(*id, f)).collect();
                    if !values.is_empty() {
                        self.unify(&parts[2], &join(values), names, out, depth + 1);
                    }
                }
            }
            _ => {}
        }
    }

    fn anonymous(&self, id: Id) -> bool {
        self.w.class(id).name.is_empty()
    }

    /// Members written with type parameters, held against those of `have`.
    fn unify_members(&self, want: &T, have: &T, names: &[Name], out: &mut [Option<T>], depth: u32) {
        let T::Obj(w, args) = want else { return };
        let class = self.w.class(*w);
        if depth > 5 {
            return;
        }
        let vars = self.vars(*w);
        let filled = self.filled(vars, args);
        for (f, (name, _)) in class.fields.iter().enumerate().take(24) {
            let ty = self.field(*w, f);
            if !waits(&ty) {
                continue;
            }
            let ty = self.subst(&ty, vars, &filled);
            let theirs = self.member(w.unit, have, name);
            if !unknown(&theirs) {
                self.unify(&ty, &theirs, names, out, depth + 1);
            }
        }
        for (name, ids) in self.w.methods.get(w).into_iter().flatten().take(12) {
            let ret = self.subst(&self.returned(ids[0]), vars, &filled);
            if waits(&ret) {
                if let T::Fn(theirs, receiver) = self.member(w.unit, have, name) {
                    let mut result = self.returned(theirs[0]);
                    if let Some(receiver) = &receiver {
                        result = self.seen_from(theirs[0], result, receiver);
                    }
                    self.unify(&ret, &result, names, out, depth + 1);
                }
            }
        }
    }

    /// The arguments of `have` seen as an instance of `class`.
    fn as_class(&self, have: &T, class: Id) -> Option<Vec<T>> {
        let T::Obj(id, args) = have else { return None };
        let (id, class) = (self.w.whole(*id), self.w.whole(class));
        let names = self.vars(id);
        if id == class {
            return Some(self.filled(names, args));
        }
        let line = self.line(id);
        let (_, their) = line.classes.iter().find(|(c, _)| *c == class)?;
        let args = self.filled(names, args);
        Some(their.iter().map(|t| self.subst(t, names, &args)).collect())
    }

    /// May a value of type `have` be given where `want` is asked?
    fn fits(&self, have: &T, want: &T, depth: u32) -> Fit {
        if depth > 6 {
            return Fit::Maybe;
        }
        let plain = |id: &Id| {
            let n = &self.w.natives;
            [n.string, n.number, n.boolean].contains(&Some(self.w.whole(*id)))
        };
        match (have, want) {
            (_, T::Unknown(_)) | (T::Null, T::Null) => Fit::Yes,
            (T::Unknown(_) | T::LibObj(_) | T::Lib(_) | T::Null | T::Module(_) | T::Global, _) => Fit::Maybe,
            (_, T::Lib(_) | T::LibObj(_)) => Fit::Maybe,
            (T::Dual(_, value), _) => self.fits(value, want, depth + 1),
            (T::Given(of, _), _) => self.fits(of, want, depth + 1),
            (_, T::Or(parts)) if !matches!(have, T::Or(_)) => {
                parts.iter().map(|w| self.fits(have, w, depth + 1)).max().unwrap_or(Fit::Maybe)
            }
            (T::Or(parts), _) => {
                let all = parts.iter().filter(|t| **t != T::Null).map(|h| self.fits(h, want, depth + 1));
                all.min().unwrap_or(Fit::Maybe)
            }
            (_, T::And(parts)) => parts.iter().map(|w| self.fits(have, w, depth + 1)).min().unwrap_or(Fit::Maybe),
            (T::And(parts), _) => parts.iter().map(|h| self.fits(h, want, depth + 1)).max().unwrap_or(Fit::Maybe),
            (_, T::Null) => Fit::No,
            (_, T::Var(name)) => {
                let bound = self.bound(name);
                if waits(&bound) { Fit::Maybe } else { self.fits(have, &bound, depth + 1) }
            }
            (T::Var(name), _) => match self.bound(name) {
                bound if waits(&bound) => Fit::Maybe,
                bound => self.fits(&bound, want, depth + 1),
            },
            (_, T::Rel(Rel::Keyof, parts)) => match have {
                T::Text(name) => {
                    if parts.len() > 1 {
                        return if parts.contains(have) { Fit::Yes } else { Fit::No };
                    }
                    let of = self.opened(&parts[0]);
                    match self.member(0, &of, name) {
                        T::Unknown(Why::Member) => Fit::No,
                        T::Unknown(_) => Fit::Maybe,
                        found if self.common(&found) => Fit::No,
                        _ => Fit::Yes,
                    }
                }
                T::Obj(id, _) if Some(*id) == self.w.natives.string => Fit::No,
                T::Rel(Rel::Keyof, _) => Fit::Maybe,
                T::Obj(id, _) if Some(*id) == self.w.natives.number => Fit::Maybe,
                _ => Fit::No,
            },
            (_, T::Rel(Rel::Guard, _)) => self.fits(have, &self.native(self.w.natives.boolean, "Boolean"), depth + 1),
            (T::Rel(Rel::Keyof, _), _) => self.fits(&self.string(), want, depth + 1),
            (T::Text(a), T::Text(b)) => if a == b { Fit::Yes } else { Fit::No },
            (T::Text(_), _) => self.fits(&self.string(), want, depth + 1),
            (_, T::Text(_)) => match have {
                T::Obj(id, _) if Some(*id) == self.w.natives.string => Fit::No,
                _ => Fit::No,
            },
            (T::Tuple(parts), T::Tuple(wants)) => {
                if wants.iter().any(|w| matches!(w, T::Rel(Rel::Rest, _))) || parts.iter().any(|w| matches!(w, T::Rel(Rel::Rest, _))) {
                    return Fit::Maybe;
                }
                if parts.len() > wants.len() {
                    return Fit::No;
                }
                parts.iter().zip(wants.iter()).map(|(h, w)| self.fits(h, w, depth + 1)).min().unwrap_or(Fit::Yes)
            }
            (T::Tuple(_), _) => {
                let of = self.element(have);
                self.fits(&self.array(of), want, depth + 1)
            }
            (T::Obj(..), T::Tuple(_)) => match have {
                T::Obj(id, _) if Some(*id) == self.w.natives.array => Fit::Maybe,
                _ => Fit::No,
            },
            (T::Fn(ids, _), T::Callable(params, _)) => {
                let decl = self.w.function(*ids.last().expect("one"));
                let least = decl.params.iter().filter(|p| p.default.is_none() && !p.variadic).count();
                let rest = params.iter().any(|p| matches!(p, T::Rel(Rel::Rest, _)));
                if self.w.units[ids[0].unit as usize].lang == Lang::TypeScript && !rest && least > params.len() { Fit::No } else { Fit::Yes }
            }
            (T::Callable(..), T::Callable(..)) => Fit::Yes,
            (T::Class(_) | T::Rel(Rel::Builds, _), T::Callable(..)) => Fit::No,
            (T::Class(_) | T::Rel(Rel::Builds, _), T::Rel(Rel::Builds, _)) => Fit::Yes,
            (T::Fn(..) | T::Callable(..), T::Rel(Rel::Builds, _)) => Fit::No,
            (T::Obj(id, args), T::Callable(..) | T::Rel(Rel::Builds, _)) => {
                let key = if matches!(want, T::Callable(..)) { "()" } else { "new()" };
                if Some(*id) == self.w.natives.function {
                    return Fit::Yes;
                }
                match self.find(*id, args, key, false, false, have) {
                    T::Fn(..) => Fit::Yes,
                    T::Unknown(Why::Mixed) => Fit::Maybe,
                    _ => Fit::No,
                }
            }
            (T::Fn(..) | T::Callable(..) | T::Class(_) | T::Rel(Rel::Builds, _), T::Obj(id, args)) => {
                let id = self.w.whole(*id);
                if [self.w.natives.function, self.w.natives.object].contains(&Some(id)) {
                    return Fit::Yes;
                }
                for key in ["()", "new()"] {
                    if let T::Fn(..) = self.find(id, args, key, false, false, want) {
                        return Fit::Yes;
                    }
                }
                if matches!(have, T::Class(_)) && self.line(id).classes.len() == 1 && self.required(id).is_empty() {
                    return Fit::Maybe;
                }
                Fit::No
            }
            (T::Obj(a, _), T::Obj(b, wants)) => {
                let (a, b) = (self.w.whole(*a), self.w.whole(*b));
                if a == b || self.line(a).classes.iter().any(|(c, _)| *c == b) {
                    let theirs = self.as_class(have, b).unwrap_or_default();
                    let inner = theirs.iter().zip(wants.iter()).map(|(h, w)| {
                        // Written loosely in JavaScript: only a clear refusal counts.
                        self.fits(h, w, depth + 2)
                    });
                    return inner.min().unwrap_or(Fit::Yes);
                }
                if Some(b) == self.w.natives.object {
                    return if plain(&a) { Fit::No } else { Fit::Yes };
                }
                if plain(&b) {
                    return Fit::No;
                }
                let line = self.line(a);
                if line.unknown || !line.outside.is_empty() || !line.open.is_empty() {
                    return Fit::Maybe;
                }
                let needs = self.required(b);
                if needs.is_empty() {
                    // All optional: something must be shared.
                    return if plain(&a) || Some(a) == self.w.natives.array { Fit::No } else { Fit::Maybe };
                }
                for name in needs {
                    match self.find(a, &[], &name, false, false, have) {
                        T::Unknown(Why::Member) => return Fit::No,
                        found if self.common(&found) => return Fit::No,
                        _ => {}
                    }
                }
                Fit::Yes
            }
            _ => Fit::Maybe,
        }
    }

    /// Names every instance of `id` must have.
    fn required(&self, id: Id) -> Vec<Name> {
        let mut out: Vec<Name> = Vec::new();
        for (class, _) in &self.line(id).classes {
            let decl = self.w.class(*class);
            for (name, ex) in &decl.fields {
                let optional = matches!(ex, Ex::Or(parts) if parts.contains(&Ex::Lit(Op::Undefined)));
                if !optional && !name.starts_with("static.") && !name.starts_with('[') {
                    out.push(name.clone());
                }
            }
            for (name, ids) in self.w.methods.get(class).into_iter().flatten() {
                let decl = self.w.function(ids[0]);
                if decl.flags & (flag::OPTIONAL | flag::STATIC | flag::PRIVATE) == 0 && &**name != "constructor" {
                    out.push(name.clone());
                }
            }
            if out.len() > 40 {
                break;
            }
        }
        out
    }

    fn called(&self, u: u32, callee: &T, args: &[Arg], new: bool, given: &[T]) -> T {
        if self.depth.get() >= MAX_DEPTH {
            return T::Unknown(Why::Deep);
        }
        self.depth.set(self.depth.get() + 1);
        let ty = self.result(u, callee, args, new, given);
        self.depth.set(self.depth.get() - 1);
        ty
    }

    fn result(&self, u: u32, callee: &T, args: &[Arg], new: bool, given: &[T]) -> T {
        match callee {
            T::Class(id) => {
                let id = self.w.whole(*id);
                let names = self.vars(id);
                if names.is_empty() {
                    return T::Obj(id, Arc::new([]));
                }
                if !given.is_empty() {
                    return T::Obj(id, given.to_vec().into());
                }
                let mut found = vec![None; names.len()];
                if let T::Fn(ids, _) = self.find(id, &[], "constructor", false, false, callee) {
                    let ctor = self.pick(u, &ids, args, None, true);
                    for (i, arg) in args.iter().enumerate().filter(|(_, a)| a.name.is_none()) {
                        let want = self.param_at(ctor, i);
                        if waits(&want) {
                            let have = self.value_of(self.eval(u, &arg.value));
                            self.unify(&want, &have, names, &mut found, 0);
                        }
                    }
                }
                let mut values: Vec<T> = Vec::new();
                for (i, one) in found.into_iter().enumerate() {
                    values.push(one.unwrap_or_else(|| self.subst(&self.default(&names[i]), &names[..i], &values)));
                }
                T::Obj(id, values.into())
            }
            T::Fn(ids, receiver) => {
                let receiver = receiver.as_deref();
                let before = self.guess.get();
                let id = self.pick(u, ids, args, receiver, new);
                let mut ty = self.returned(id);
                if new && &*self.w.function(id).name != "new()" {
                    // `new f()` on a plain function.
                    return NONE;
                }
                if !waits(&ty) && ids.len() < 9 && ids.iter().all(|i| self.returned(*i) == ty) {
                    // Whatever the arguments, the result is the same.
                    self.guess.set(before);
                }
                if waits(&ty) || mentions_this(&ty) {
                    let (names, values) = self.infer(u, id, receiver, given, args, true);
                    if let Some(receiver) = receiver {
                        ty = self.seen_from(id, ty, receiver);
                    }
                    ty = self.subst(&ty, &names, &values);
                }
                ty
            }
            T::Obj(id, targs) => {
                let key = if new { "new()" } else { "()" };
                match self.find(*id, targs, key, false, false, callee) {
                    f @ T::Fn(..) => self.called(u, &f, args, new, given),
                    _ => T::Unknown(Why::Value),
                }
            }
            T::Callable(_, ret) if !new => {
                let mut names = Vec::new();
                free(ret, &mut names);
                (**ret).clone()
            }
            T::Rel(Rel::Builds, parts) => match &parts[0] {
                T::Callable(_, ret) => (**ret).clone(),
                _ => NONE,
            },
            T::Given(of, types) => self.called(u, of, args, new, types),
            T::Dual(_, value) => self.called(u, value, args, new, given),
            T::Super(..) => T::Null,
            T::Lib(name) => {
                if new { T::LibObj(name.clone()) } else { T::Unknown(Why::LibraryResult) }
            }
            T::LibObj(_) => T::Unknown(Why::LibraryResult),
            T::Or(parts) => {
                join(parts.iter().filter(|t| **t != T::Null).map(|t| self.called(u, t, args, new, given)).collect())
            }
            T::And(parts) => parts
                .iter()
                .map(|t| self.called(u, t, args, new, given))
                .find(|t| !unknown(t))
                .unwrap_or(T::Unknown(Why::Value)),
            T::Var(name) => match self.bound(name) {
                T::Var(_) => T::Unknown(Why::Parameter),
                bound => self.called(u, &bound, args, new, given),
            },
            T::Rel(Rel::Mapped | Rel::Keyof | Rel::Guard, _) => T::Unknown(Why::Value),
            T::Rel(..) => match self.opened(callee) {
                T::Rel(..) => T::Unknown(Why::Parameter),
                opened => self.called(u, &opened, args, new, given),
            },
            T::Unknown(why) => T::Unknown(*why),
            _ => T::Unknown(Why::Value),
        }
    }

    /// What call `call` of unit `u` asks of its argument `at`.
    fn want(&self, u: u32, call: u32, at: u16) -> T {
        self.cached(WANT, u, call, u32::from(at), || {
            let site = &self.w.units[u as usize].calls[call as usize];
            let callee = self.eval(u, &site.callee);
            self.asked(u, &callee, site, at as usize, &[])
        })
    }

    fn asked(&self, u: u32, callee: &T, site: &CallSite, at: usize, given: &[T]) -> T {
        let jsx = site.args.iter().any(|a| a.name.as_deref().is_some_and(|n| n != "*"));
        match callee {
            T::Fn(ids, receiver) => {
                let receiver = receiver.as_deref();
                let id = self.pick(u, ids, &site.args, receiver, site.new);
                let mut ty = self.param_at(id, at);
                if unknown(&ty) {
                    return self.given(id, at);
                }
                if let Some(receiver) = receiver {
                    ty = self.seen_from(id, ty, receiver);
                }
                if waits(&ty) {
                    let (names, values) = self.infer(u, id, receiver, given, &site.args, false);
                    ty = self.subst(&ty, &names, &values);
                }
                ty
            }
            T::Class(id) if jsx => self.member(u, &T::Obj(*id, given.to_vec().into()), "props"),
            T::Class(id) => match self.find(*id, &[], "constructor", false, false, callee) {
                T::Fn(ids, _) => {
                    let ctor = self.pick(u, &ids, &site.args, None, true);
                    let ty = self.param_at(ctor, at);
                    if unknown(&ty) {
                        return self.given(ctor, at);
                    }
                    if !waits(&ty) {
                        return ty;
                    }
                    let names = self.vars(self.w.whole(*id));
                    self.subst(&ty, names, &self.filled(names, given))
                }
                _ => NONE,
            },
            T::Obj(id, args) => {
                let key = if site.new { "new()" } else { "()" };
                match self.find(*id, args, key, false, false, callee) {
                    f @ T::Fn(..) => self.asked(u, &f, site, at, given),
                    _ => NONE,
                }
            }
            T::Callable(params, _) => match params.get(at) {
                Some(T::Rel(Rel::Rest, of)) => self.rest_at(&of[0], 0),
                Some(ty) => ty.clone(),
                None => NONE,
            },
            T::Rel(Rel::Builds, parts) => self.asked(u, &parts[0], site, at, given),
            T::Given(of, types) => self.asked(u, of, site, at, types),
            T::Dual(_, value) => self.asked(u, value, site, at, given),
            T::Or(parts) => {
                let all = parts.iter().filter(|t| **t != T::Null).map(|t| self.asked(u, t, site, at, given));
                join(all.filter(|t| !unknown(t)).collect())
            }
            T::And(parts) => {
                parts.iter().map(|t| self.asked(u, t, site, at, given)).find(|t| !unknown(t)).unwrap_or(NONE)
            }
            T::Var(name) => match self.bound(name) {
                T::Var(_) => NONE,
                bound => self.asked(u, &bound, site, at, given),
            },
            T::Lib(_) | T::LibObj(_) => T::Unknown(Why::LibraryResult),
            T::Unknown(why) => T::Unknown(*why),
            _ => NONE,
        }
    }

    /// A callback nobody describes: it takes what its receiver calls it with.
    fn given(&self, id: Id, at: usize) -> T {
        let Some(calls) = self.w.invoked.get(&(id, at as u16)) else { return T::Unknown(Why::Parameter) };
        let mut params: Vec<Vec<T>> = Vec::new();
        for (u, call) in calls.iter().take(8) {
            let args = &self.w.units[*u as usize].calls[*call as usize].args;
            for (i, arg) in args.iter().enumerate().take_while(|(_, a)| a.name.is_none()) {
                params.resize(params.len().max(i + 1), Vec::new());
                params[i].push(match self.value_of(self.eval(*u, &arg.value)) {
                    T::Text(_) => self.string(),
                    other => other,
                });
            }
        }
        let params = params.into_iter().map(|p| {
            // `done()`, `done(null)`, `done(error)`
            let some: Vec<T> = p.iter().filter(|t| **t != T::Null).cloned().collect();
            join(if some.is_empty() { p } else { some })
        });
        T::Callable(params.collect(), NONE.into())
    }

    fn parameter(&self, id: Id, i: usize) -> T {
        self.cached(PARAM, id.unit, id.item, i as u32, || self.parameter_of(id, i))
    }

    fn parameter_of(&self, id: Id, i: usize) -> T {
        let decl = self.w.function(id);
        let Some(param) = decl.params.get(i) else { return T::Unknown(Why::Parameter) };
        if param.ty.is_some() {
            return match self.declared(id, i) {
                // JSDoc: `{...T}`
                T::Rel(Rel::Rest, of) => self.array(of[0].clone()),
                other => other,
            };
        }
        let mut why = Why::Parameter;
        if let Some(context) = &self.w.function(id).wanted {
            let want = self.eval(id.unit, context);
            if let T::Unknown(Why::LibraryResult) = want {
                why = Why::LibraryResult;
            }
            if param.variadic {
                let rest: Vec<T> = (i..i + 4).map_while(|j| self.takes(&want, j, 0)).collect();
                if !rest.is_empty() {
                    return T::Tuple(rest.into());
                }
            } else if let Some(found) = self.takes(&want, i, 0) {
                return if waits(&found) { self.opened(&found) } else { found };
            }
        }
        if param.variadic {
            return self.array(T::Unknown(why));
        }
        if let Some(default) = &param.default {
            let ty = self.eval(id.unit, default);
            let empty = match &ty {
                T::Tuple(parts) => parts.is_empty(),
                T::Obj(c, _) => {
                    let class = self.w.class(*c);
                    class.op == Op::Record && class.fields.is_empty()
                }
                T::Null => true,
                other => unknown(other),
            };
            if !empty {
                return if let T::Text(_) = ty { self.string() } else { ty };
            }
        }
        if let Some((seen, sure)) = self.w.observed.get(&(id, i as u16)) {
            if !unknown(seen) {
                self.guess.set(self.guess.get() | !sure);
                return seen.clone();
            }
        }
        T::Unknown(why)
    }

    // Containers.

    fn element(&self, of: &T) -> T {
        match of {
            T::Tuple(parts) => join(
                parts
                    .iter()
                    .map(|p| match p {
                        T::Rel(Rel::Rest, of) => self.element(&of[0]),
                        T::Text(_) => self.string(),
                        other => other.clone(),
                    })
                    .collect(),
            ),
            T::Text(_) => self.string(),
            T::Obj(id, args) => {
                if Some(self.w.whole(*id)) == self.w.natives.array {
                    return args.first().cloned().unwrap_or(NONE);
                }
                for key in ["[Symbol.iterator]", "[Symbol.asyncIterator]"] {
                    if let f @ T::Fn(..) = self.find(*id, args, key, false, false, of) {
                        if let T::Obj(_, args) = self.called(id.unit, &f, &[], false, &[]) {
                            return args.first().cloned().unwrap_or(NONE);
                        }
                    }
                }
                // `ArrayLike<T>`
                match self.find(*id, args, "0", false, false, of) {
                    T::Unknown(_) => NONE,
                    found => found,
                }
            }
            T::Or(parts) => join(parts.iter().filter(|t| **t != T::Null).map(|t| self.element(t)).collect()),
            T::And(parts) => parts.iter().map(|t| self.element(t)).find(|t| !unknown(t)).unwrap_or(NONE),
            T::Dual(_, value) => self.element(value),
            T::Var(name) => match self.bound(name) {
                T::Var(_) => T::Unknown(Why::Parameter),
                bound => {
                    // `T extends any[]`: one of `T`.
                    if unknown(&bound) { T::Rel(Rel::At, vec![of.clone(), self.number()].into()) } else { self.element(&bound) }
                }
            },
            T::Rel(Rel::Mapped, parts) => match &parts[2] {
                T::Rel(Rel::At, inner) if inner[1] == parts[0] => self.element(&inner[0]),
                _ => NONE,
            },
            T::Rel(..) => match self.opened(of) {
                T::Rel(..) => NONE,
                opened => self.element(&opened),
            },
            T::Lib(_) | T::LibObj(_) => T::Unknown(Why::LibraryResult),
            T::Unknown(why) => T::Unknown(*why),
            _ => NONE,
        }
    }

    /// `of[at]`
    fn indexed(&self, of: &T, at: Option<u16>) -> T {
        match of {
            T::Tuple(parts) => {
                let spread = parts.iter().any(|p| matches!(p, T::Rel(Rel::Rest, _)));
                match at.and_then(|i| parts.get(i as usize)).filter(|_| !spread) {
                    Some(part) => part.clone(),
                    None => self.element(of),
                }
            }
            T::Or(parts) => join(parts.iter().filter(|t| **t != T::Null).map(|t| self.indexed(t, at)).collect()),
            T::Dual(_, value) => self.indexed(value, at),
            T::Obj(id, args) => match self.find(*id, args, &at.unwrap_or(0).to_string(), false, false, of) {
                T::Unknown(Why::Member) => self.element(of),
                found => found,
            },
            other => self.element(other),
        }
    }

    fn awaited(&self, ty: &T) -> T {
        match ty {
            T::Obj(id, _) => {
                let line = self.line(self.w.whole(*id));
                let like = line.classes.iter().find(|(c, _)| {
                    matches!(&*self.w.class(*c).name, "Promise" | "PromiseLike") && self.w.units[c.unit as usize].library
                });
                match like {
                    Some((class, _)) => {
                        let inner = self.as_class(ty, *class).and_then(|a| a.first().cloned()).unwrap_or(NONE);
                        if inner == *ty { inner } else { self.awaited(&inner) }
                    }
                    None => ty.clone(),
                }
            }
            T::Or(parts) => join(parts.iter().map(|t| self.awaited(t)).collect()),
            T::Var(_) => ty.clone(),
            T::LibObj(_) => T::Unknown(Why::LibraryResult),
            other => other.clone(),
        }
    }

    // Relations.

    fn subst(&self, ty: &T, names: &[Name], values: &[T]) -> T {
        if names.is_empty() || self.depth.get() >= MAX_DEPTH {
            return ty.clone();
        }
        self.depth.set(self.depth.get() + 1);
        let out = self.replaced(ty, names, values);
        self.depth.set(self.depth.get() - 1);
        out
    }

    fn replaced(&self, ty: &T, names: &[Name], values: &[T]) -> T {
        let all = |many: &Types| many.iter().map(|t| self.subst(t, names, values)).collect::<Types>();
        match ty {
            T::Var(name) => match names.iter().position(|n| n == name) {
                Some(i) => values.get(i).cloned().unwrap_or(NONE),
                None => ty.clone(),
            },
            T::Obj(_, args) if args.is_empty() => ty.clone(),
            T::Obj(id, args) => T::Obj(*id, all(args)),
            T::Tuple(parts) => {
                let mut out = Vec::new();
                for part in parts.iter() {
                    match self.subst(part, names, values) {
                        T::Rel(Rel::Rest, of) if matches!(of[0], T::Tuple(_)) => {
                            if let T::Tuple(inner) = &of[0] {
                                out.extend(inner.iter().cloned());
                            }
                        }
                        other => out.push(other),
                    }
                }
                T::Tuple(out.into())
            }
            T::Or(parts) => join(parts.iter().map(|t| self.subst(t, names, values)).collect()),
            T::And(parts) => self.both(all(parts).to_vec()),
            T::Callable(params, ret) => {
                let mut out = Vec::new();
                for param in params.iter() {
                    match self.subst(param, names, values) {
                        T::Rel(Rel::Rest, of) if matches!(of[0], T::Tuple(_)) => {
                            if let T::Tuple(inner) = &of[0] {
                                out.extend(inner.iter().cloned());
                            }
                        }
                        other => out.push(other),
                    }
                }
                T::Callable(out.into(), self.subst(ret, names, values).into())
            }
            T::Given(of, args) => T::Given(self.subst(of, names, values).into(), all(args)),
            T::Fn(ids, Some(receiver)) if waits(receiver) => {
                T::Fn(ids.clone(), Some(self.subst(receiver, names, values).into()))
            }
            T::Rel(rel, parts) => self.relate(rel, all(parts)),
            _ => ty.clone(),
        }
    }

    fn both(&self, parts: Vec<T>) -> T {
        let mut out: Vec<T> = Vec::new();
        for part in parts {
            match part {
                T::And(many) => out.extend(many.iter().cloned()),
                T::Null => {}
                // `T & {}`
                T::Obj(id, _) if self.anonymous(id) && self.required(id).is_empty() && self.w.class(id).fields.is_empty() => {}
                other if !out.contains(&other) => out.push(other),
                _ => {}
            }
        }
        match out.len() {
            0 => NONE,
            1 => out.remove(0),
            _ => T::And(out.into()),
        }
    }

    fn plus(&self, left: &T, right: &T) -> T {
        let text = |t: &T| match t {
            T::Text(_) => true,
            T::Obj(id, _) => Some(*id) == self.w.natives.string,
            _ => false,
        };
        let number = |t: &T| matches!(t, T::Obj(id, _) if Some(*id) == self.w.natives.number);
        if text(left) || text(right) {
            self.string()
        } else if number(left) && number(right) {
            self.number()
        } else {
            NONE
        }
    }

    /// Works a relation out, or keeps it for when its type parameters are known.
    fn relate(&self, rel: &Rel, parts: Types) -> T {
        let keep = |parts: Types| T::Rel(rel.clone(), parts);
        match rel {
            Rel::TypeOf => self.value_of(parts[0].clone()),
            Rel::Held => parts[0].clone(),
            Rel::At => {
                if let Some(T::Text(written)) = parts.get(2) {
                    let found = self.member(0, &parts[0], written);
                    if !unknown(&found) {
                        return found;
                    }
                    return self.relate(rel, parts[..2].into());
                }
                let (of, key) = (&parts[0], &parts[1]);
                if waits(of) || waits(key) {
                    return keep(parts);
                }
                match key {
                    T::Text(name) => match self.member(0, of, name) {
                        T::Unknown(Why::Member) if matches!(of, T::Tuple(_)) => self.element(of),
                        found => found,
                    },
                    T::Or(many) if many.iter().all(|k| matches!(k, T::Text(_))) => {
                        join(many.iter().map(|k| self.relate(&Rel::At, vec![of.clone(), k.clone()].into())).collect())
                    }
                    _ => self.by_key(of, key),
                }
            }
            Rel::Mapped => {
                let T::Var(key) = &parts[0] else { return NONE };
                if let T::Rel(Rel::Keyof, of) = &parts[1] {
                    if let T::Tuple(items) = &of[0] {
                        let one = |i: usize| self.subst(&parts[2], &[key.clone()], &[T::Text(i.to_string().into())]);
                        return T::Tuple((0..items.len()).map(one).collect());
                    }
                    if let T::Obj(id, _) = &of[0] {
                        if Some(*id) == self.w.natives.array {
                            return self.array(self.subst(&parts[2], &[key.clone()], &[self.number()]));
                        }
                    }
                    if matches!(&parts[2], T::Rel(Rel::At, inner) if inner[1] == parts[0] && inner[0] == of[0]) && !waits(&of[0]) {
                        return of[0].clone();
                    }
                }
                keep(parts)
            }
            Rel::Cond => {
                let (check, want, yes, no) = (&parts[0], &parts[1], &parts[2], &parts[3]);
                if waits(check) {
                    return keep(parts);
                }
                if let T::Or(many) = check {
                    return join(
                        many.iter()
                            .map(|c| self.relate(rel, vec![c.clone(), want.clone(), yes.clone(), no.clone()].into()))
                            .filter(|t| *t != T::Null)
                            .collect(),
                    );
                }
                let mut names = Vec::new();
                free(want, &mut names);
                names.retain(|n| !self.w.bounds.contains_key(n) && &**n != "this");
                let mut found = vec![None; names.len()];
                self.unify(want, check, &names, &mut found, 0);
                let got = found.iter().any(Option::is_some);
                let values: Vec<T> = found.into_iter().map(|t| t.unwrap_or(NONE)).collect();
                let want = self.subst(want, &names, &values);
                if waits(&want) {
                    return NONE;
                }
                match self.fits(check, &want, 0) {
                    Fit::No => no.clone(),
                    Fit::Yes => self.subst(yes, &names, &values),
                    Fit::Maybe if got => self.subst(yes, &names, &values),
                    Fit::Maybe => NONE,
                }
            }
            Rel::Only(test, yes) => self.tested(test, *yes, &parts[0], &parts[1]),
            Rel::Keyof | Rel::Guard | Rel::Rest | Rel::Builds | Rel::Within => keep(parts),
        }
    }

    /// `of[key]` where the key is only known by its type.
    fn by_key(&self, of: &T, key: &T) -> T {
        let number = matches!(key, T::Obj(id, _) if Some(*id) == self.w.natives.number);
        match of {
            T::Or(parts) => join(parts.iter().filter(|t| **t != T::Null).map(|t| self.by_key(t, key)).collect()),
            T::Dual(_, value) => self.by_key(value, key),
            T::Tuple(_) | T::Text(_) => self.element(of),
            T::Obj(id, args) => {
                // Only an index signature answers for any key.
                let name = if number { "0" } else { "\0" };
                match self.find(*id, args, name, false, false, of) {
                    T::Unknown(why) => {
                        let whole = self.w.whole(*id);
                        if Some(whole) == self.w.natives.array {
                            return self.element(of);
                        }
                        // A table of things of one kind.
                        let class = self.w.class(whole);
                        if class.op == Op::Record && !class.fields.is_empty() && class.fields.len() <= 12 {
                            let mut all: Vec<T> = (0..class.fields.len()).map(|f| self.field(whole, f)).collect();
                            for ids in self.w.methods.get(&whole).into_iter().flat_map(|m| m.values()) {
                                all.push(T::Fn(ids.clone().into(), Some(Arc::new(of.clone()))));
                            }
                            return join(all);
                        }
                        T::Unknown(why)
                    }
                    found => found,
                }
            }
            T::Rel(Rel::Mapped, parts) => {
                let T::Var(name) = &parts[0] else { return NONE };
                self.subst(&parts[2], &[name.clone()], &[key.clone()])
            }
            other => self.element(other),
        }
    }

    /// What is left of `of` once a test has passed, or failed.
    fn tested(&self, test: &Test, yes: bool, of: &T, with: &T) -> T {
        let parts: Vec<T> = match of {
            T::Or(parts) => parts.to_vec(),
            T::Dual(_, value) => vec![(**value).clone()],
            other => vec![other.clone()],
        };
        let want = match test {
            Test::Instance => match self.value_of(with.clone()) {
                T::Class(id) => T::Obj(self.w.whole(id), Arc::new([])),
                T::Obj(id, args) => {
                    // `declare var Date: DateConstructor`
                    match self.find(id, &args, "new()", false, false, &with.clone()) {
                        T::Fn(ids, _) => match self.returned(ids[0]) {
                            T::Obj(id, _) => T::Obj(id, Arc::new([])),
                            _ => return of.clone(),
                        },
                        _ => match self.member(0, &T::Obj(id, args), "prototype") {
                            ty @ T::Obj(..) => ty,
                            _ => return of.clone(),
                        },
                    }
                }
                T::Lib(name) => T::LibObj(name),
                _ => return if yes { NONE } else { of.clone() },
            },
            Test::Kind => {
                let T::Text(kind) = with else { return of.clone() };
                match &**kind {
                    "string" => self.string(),
                    "number" => self.number(),
                    "boolean" => self.native(self.w.natives.boolean, "Boolean"),
                    "function" => self.native(self.w.natives.function, "Function"),
                    "undefined" => return if yes { T::Null } else { of.clone() },
                    "object" => {
                        let plain = |t: &T| {
                            let n = &self.w.natives;
                            matches!(t, T::Text(_) | T::Fn(..) | T::Callable(..) | T::Class(_) | T::Null)
                                || matches!(t, T::Obj(id, _) if [n.string, n.number, n.boolean].contains(&Some(*id)))
                        };
                        let kept: Vec<T> = parts.iter().filter(|t| plain(t) != yes).cloned().collect();
                        return if kept.is_empty() { of.clone() } else { join(kept) };
                    }
                    _ => return of.clone(),
                }
            }
            Test::Field(name) => {
                let T::Text(_) = with else { return of.clone() };
                let kept: Vec<T> = parts
                    .iter()
                    .filter(|p| match self.member(0, p, name) {
                        T::Text(t) => (T::Text(t) == *with) == yes,
                        T::Or(many) if many.iter().all(|m| matches!(m, T::Text(_))) => !yes || many.contains(with),
                        _ => true,
                    })
                    .cloned()
                    .collect();
                return if kept.is_empty() { of.clone() } else { join(kept) };
            }
            Test::Has => {
                let T::Text(name) = with else { return of.clone() };
                let kept: Vec<T> = parts
                    .iter()
                    .filter(|p| {
                        let missing = matches!(self.member(0, p, name), T::Unknown(Why::Member));
                        if yes { !missing } else { missing || parts.len() == 1 }
                    })
                    .cloned()
                    .collect();
                return if kept.is_empty() { of.clone() } else { join(kept) };
            }
            Test::Call(at) => {
                let _ = at;
                match self.value_of(with.clone()) {
                    T::Fn(ids, _) => match self.returned(ids[0]) {
                        T::Rel(Rel::Guard, ty) => ty[0].clone(),
                        _ => return of.clone(),
                    },
                    _ => return of.clone(),
                }
            }
        };
        if waits(&want) {
            let want = self.opened(&want);
            if waits(&want) {
                return of.clone();
            }
        }
        if yes {
            let mut kept: Vec<T> = Vec::new();
            for part in &parts {
                if unknown(part) || *part == T::Null {
                    continue;
                }
                if *test == Test::Kind && matches!(want, T::Obj(id, _) if Some(id) == self.w.natives.function) {
                    if matches!(part, T::Fn(..) | T::Callable(..) | T::Class(_)) || self.fits(part, &want, 0) == Fit::Yes {
                        kept.push(part.clone());
                    }
                    continue;
                }
                match self.fits(part, &want, 0) {
                    Fit::Yes => kept.push(part.clone()),
                    Fit::Maybe => {}
                    // The class asked for may be a child of the one declared.
                    Fit::No if self.fits(&want, part, 0) != Fit::No && *test != Test::Kind => kept.push(want.clone()),
                    Fit::No => {}
                }
            }
            if kept.is_empty() { want } else { join(kept) }
        } else {
            let kept: Vec<T> = parts
                .iter()
                .filter(|p| unknown(p) || self.fits(p, &want, 0) != Fit::Yes)
                .cloned()
                .collect();
            if kept.is_empty() || parts.len() == 1 { of.clone() } else { join(kept) }
        }
    }

    // Expressions.

    fn eval(&self, u: u32, ex: &Ex) -> T {
        if self.depth.get() >= MAX_DEPTH {
            return T::Unknown(Why::Deep);
        }
        self.depth.set(self.depth.get() + 1);
        let ty = self.value(u, ex);
        self.depth.set(self.depth.get() - 1);
        ty
    }

    fn all(&self, u: u32, parts: &[Ex]) -> Types {
        parts.iter().map(|p| self.eval(u, p)).collect()
    }

    fn value(&self, u: u32, ex: &Ex) -> T {
        let id = |item: u32| Id { unit: u, item };
        match ex {
            Ex::Name(name) => self.named(u, name),
            Ex::Rel(Rel::Within, parts) => {
                let (Ex::Exact(Op::Str, space), Ex::Name(name)) = (&parts[0], &parts[1]) else { return NONE };
                let mut at: &str = space;
                loop {
                    if let Some(ty) = self.inner(u, at, name) {
                        return ty;
                    }
                    match at.rsplit_once('.') {
                        Some((up, _)) => at = up,
                        None => return self.named(u, name),
                    }
                }
            }
            Ex::Lit(op) => match op {
                Op::Null | Op::Undefined => T::Null,
                Op::Str | Op::Char | Op::Regex => self.string(),
                Op::Int | Op::Float => self.number(),
                Op::Bool => self.native(self.w.natives.boolean, "Boolean"),
                _ => NONE,
            },
            Ex::Exact(Op::Str, text) => T::Text(text.clone()),
            Ex::Super(c) => T::Super(self.w.whole(id(c / 2)), c % 2 == 1),
            Ex::Param(f, i) => self.parameter(id(*f), *i as usize),
            Ex::Function(f) => T::Fn(Arc::new([id(*f)]), None),
            Ex::Class(c) => {
                let whole = self.w.whole(id(*c));
                T::Class(whole)
            }
            Ex::Local(l) => self.cached(LOCAL, u, *l, 0, || {
                self.eval(u, &self.w.units[u as usize].script.as_ref().expect("a script").locals[*l as usize])
            }),
            Ex::Import(module, item) if module.is_empty() => match item {
                Some(name) => self.global(name).unwrap_or_else(|| T::Lib(name.clone())),
                None => T::Global,
            },
            Ex::Import(module, item) => match self.module(u, module) {
                Some(found) => match item {
                    None => self.whole_module(found),
                    Some(name) => self.exported(found, name, 0).unwrap_or(T::Unknown(Why::Name)),
                },
                None if module.starts_with('.') => {
                    // Generated, or not code: `./icon.svg`, `./proto/x_pb`.
                    T::Unknown(Why::Name)
                }
                None => {
                    let module = module.strip_prefix("node:").unwrap_or(module);
                    match item {
                        Some(name) => T::Lib(format!("{module}.{name}").into()),
                        None => T::Lib(module.into()),
                    }
                }
            },
            Ex::Member(of, name) => {
                let of = self.eval(u, of);
                self.member(u, &of, name)
            }
            Ex::Call(callee, args, new) => {
                let key = (Arc::as_ptr(callee) as usize, args.as_ptr() as usize);
                if let Some(found) = self.calls.borrow().get(&key) {
                    return match found {
                        Some((ty, guess)) => {
                            self.guess.set(self.guess.get() | guess);
                            ty.clone()
                        }
                        None => T::Unknown(Why::Deep),
                    };
                }
                self.calls.borrow_mut().insert(key, None);
                let before = self.guess.replace(false);
                let callee = self.eval(u, callee);
                let ty = self.called(u, &callee, args, *new, &[]);
                self.calls.borrow_mut().insert(key, Some((ty.clone(), self.guess.get())));
                self.guess.set(before | self.guess.get());
                ty
            }
            Ex::Index(of, at) => {
                let of = self.eval(u, of);
                self.indexed(&of, *at)
            }
            Ex::Elem(of) => {
                let of = self.eval(u, of);
                self.element(&of)
            }
            Ex::Await(of) => {
                let of = self.eval(u, of);
                self.awaited(&of)
            }
            Ex::Unwrap(of) => match self.eval(u, of) {
                T::Or(parts) => join(parts.iter().filter(|t| **t != T::Null).cloned().collect()),
                other => other,
            },
            Ex::Seq(op, parts) => {
                let of = parts.first().map_or(NONE, |p| self.eval(u, p));
                let of = if let T::Text(_) = of { self.string() } else { of };
                if *op == Op::Generator {
                    let id = self.w.natives.generator;
                    return id.map_or_else(|| T::LibObj("Generator".into()), |id| T::Obj(id, vec![of].into()));
                }
                self.array(of)
            }
            Ex::Tuple(parts) => T::Tuple(self.all(u, parts)),
            Ex::Or(parts) => {
                // `Object.assign || function …`: the fallback is for other hosts.
                if let [Ex::Unwrap(first), _] = &parts[..] {
                    let mut root = first;
                    while let Ex::Member(of, _) = &**root {
                        root = of;
                    }
                    if matches!(**first, Ex::Member(..)) && matches!(**root, Ex::Name(_) | Ex::Import(..)) {
                        let ty = self.value_of(self.eval(u, first));
                        let native = match &ty {
                            T::Fn(ids, _) => self.w.units[ids[0].unit as usize].library,
                            T::Obj(id, _) | T::Class(id) => self.w.units[id.unit as usize].library,
                            _ => false,
                        };
                        if native {
                            return ty;
                        }
                    }
                }
                let types = self.all(u, parts);
                if types.iter().all(|t| matches!(t, T::Fn(_, None))) {
                    // Overloads of a local function.
                    let ids: Vec<Id> = types
                        .iter()
                        .flat_map(|t| match t {
                            T::Fn(ids, _) => ids.to_vec(),
                            _ => vec![],
                        })
                        .collect();
                    if ids.iter().any(|i| self.w.function(*i).flags & flag::DECLARATION != 0) {
                        return T::Fn(ids.into(), None);
                    }
                }
                join(types.to_vec())
            }
            Ex::And(parts) => self.both(self.all(u, parts).to_vec()),
            Ex::Inst(class, args) => {
                let of = match self.meant(u, class) {
                    T::Dual(ty, value) => match &*ty {
                        T::Class(_) => (*ty).clone(),
                        _ => (*value).clone(),
                    },
                    other => other,
                };
                match of {
                    T::Class(c) if self.w.class(c).op == Op::Enum => {
                        let text = self.w.class(c).fields.first().is_some_and(|(_, e)| matches!(e, Ex::Exact(Op::Str, _)));
                        if text { self.string() } else { self.number() }
                    }
                    T::Class(c) => self.instance(c, self.all(u, args)),
                    T::Lib(name) => T::LibObj(name),
                    T::Unknown(why) => T::Unknown(why),
                    // The type of an enum member, a value used as a type.
                    other => other,
                }
            }
            Ex::Given(of, args) => {
                let of = self.eval(u, of);
                if let T::Unknown(_) | T::Lib(_) = of {
                    return of;
                }
                T::Given(of.into(), self.all(u, args))
            }
            Ex::Var(name) => T::Var(name.clone()),
            Ex::Callable(params, ret) => T::Callable(self.all(u, params), self.eval(u, ret).into()),
            Ex::Want(call, at) => self.want(u, *call, *at),
            Ex::Op(Op::Add, left, right) => self.plus(&self.eval(u, left), &self.eval(u, right)),
            Ex::Rel(rel, parts) => self.relate(rel, self.all(u, parts)),
            _ => NONE,
        }
    }

    // Answers.

    fn target(&self, u: u32, ty: &T, args: &[Arg], new: bool) -> Target {
        let built = |id: Id, skip: bool| {
            let id = self.w.whole(id);
            if let T::Fn(ids, _) = self.find(id, &[], "constructor", false, skip, ty) {
                let library = self.w.units[ids[0].unit as usize].library;
                if !library || self.w.units[id.unit as usize].library {
                    return Some(Target::Function(self.body(self.pick(u, &ids, args, None, true), &ids)));
                }
            }
            None
        };
        match ty {
            T::Fn(ids, receiver) => {
                let id = self.pick(u, ids, args, receiver.as_deref(), new);
                Target::Function(self.body(id, ids))
            }
            T::Class(id) => {
                if self.w.class(*id).op == Op::Namespace || self.only_type(*id) {
                    return Target::Unknown(Why::Value);
                }
                built(*id, false).unwrap_or(Target::Class(*id))
            }
            T::Super(id, _) => {
                if let Some(found) = built(*id, true) {
                    return found;
                }
                let line = self.line(*id);
                let own = self.w.pieces(*id).len();
                match (line.classes.get(own), line.outside.first()) {
                    (Some((above, _)), _) => Target::Class(*above),
                    (None, Some(name)) => Target::Library(name.clone()),
                    _ => Target::Unknown(if line.unknown { Why::Mixed } else { Why::Expression }),
                }
            }
            T::Obj(id, targs) => match self.find(*id, targs, if new { "new()" } else { "()" }, false, false, ty) {
                T::Fn(ids, receiver) => Target::Function(self.pick(u, &ids, args, receiver.as_deref(), new)),
                _ => Target::Unknown(Why::Value),
            },
            T::Lib(name) => Target::Library(name.clone()),
            T::LibObj(name) => Target::Library(name.clone()),
            T::Given(of, _) => self.target(u, of, args, new),
            T::Dual(_, value) => self.target(u, value, args, new),
            T::Or(parts) => {
                let mut out = Vec::new();
                for part in parts.iter().filter(|t| **t != T::Null) {
                    match self.target(u, part, args, new) {
                        Target::OneOf(more) => out.extend(more),
                        Target::Unknown(Why::Value) => return Target::Unknown(Why::Value),
                        Target::Unknown(_) => return Target::Unknown(Why::Mixed),
                        one if !out.contains(&one) => out.push(one),
                        _ => {}
                    }
                }
                match out.len() {
                    0 => Target::Unknown(Why::Expression),
                    1 => out.remove(0),
                    _ => Target::OneOf(out),
                }
            }
            T::And(parts) => {
                let found = parts.iter().map(|p| self.target(u, p, args, new));
                found.into_iter().find(|t| !matches!(t, Target::Unknown(_))).unwrap_or(Target::Unknown(Why::Value))
            }
            T::Var(name) => match self.bound(name) {
                T::Var(_) => Target::Unknown(Why::Parameter),
                bound => self.target(u, &bound, args, new),
            },
            T::Rel(Rel::Builds | Rel::Mapped | Rel::Keyof | Rel::Guard, _) => Target::Unknown(Why::Value),
            T::Rel(..) => match self.opened(ty) {
                T::Rel(..) => Target::Unknown(Why::Parameter),
                opened => self.target(u, &opened, args, new),
            },
            T::Unknown(why) => Target::Unknown(*why),
            _ => Target::Unknown(Why::Value),
        }
    }

    /// What `ex` was declared with, through imports, and the name it has there.
    fn origin<'e>(&'e self, u: u32, ex: &'e Ex, name: Option<&'e Name>, depth: u32) -> (u32, &'e Ex, Option<&'e Name>) {
        let here = (u, ex, name);
        if depth > 12 {
            return here;
        }
        let export = |ids: &[Id]| match ids {
            [id] => {
                let (name, ex) = &self.w.units[id.unit as usize].exports[id.item as usize];
                Some((id.unit, ex, name))
            }
            _ => None,
        };
        let next = match ex {
            Ex::Name(name) => {
                let packaged = || (0..self.w.packages.len()).find_map(|i| self.within(Space::Package(i as u32), name));
                let home = self.within(self.w.home[u as usize], name);
                home.or_else(|| self.within(Space::Global, name)).or_else(packaged).and_then(export)
            }
            Ex::Import(module, Some(name)) => {
                self.module(u, module).and_then(|m| self.declared_in(m, name, 0)).and_then(export)
            }
            Ex::Local(l) => {
                let script = self.w.units[u as usize].script.as_ref().expect("a script");
                return self.origin(u, &script.locals[*l as usize], name, depth + 1);
            }
            Ex::Given(of, _) | Ex::Unwrap(of) => return self.origin(u, of, name, depth + 1),
            Ex::Member(of, name) => match self.origin(u, of, None, depth + 1) {
                (v, Ex::Import(module, None), _) => {
                    self.module(v, module).and_then(|m| self.declared_in(m, name, 0)).and_then(export)
                }
                _ => None,
            },
            _ => None,
        };
        next.map_or(here, |(v, ex, name)| self.origin(v, ex, Some(name), depth + 1))
    }

    /// Where `name` is exported from, stars followed.
    fn declared_in(&self, module: u32, name: &str, depth: u32) -> Option<&[Id]> {
        self.within(Space::Module(module), name).or_else(|| {
            let units = self.w.members[module as usize].iter().filter(|_| depth < 8);
            units.flat_map(|u| self.w.units[*u as usize].stars.iter().map(|s| (*u, s))).find_map(|(u, star)| {
                self.module(u, star).filter(|m| *m != module).and_then(|m| self.declared_in(m, name, depth + 1))
            })
        })
    }

    /// Who is called when the type only says that it can be: the function a
    /// constant holds, or the library that holds it.
    fn provided(&self, u: u32, ex: &Ex, depth: u32) -> Option<Target> {
        let (v, ex, name) = self.origin(u, ex, None, 0);
        if let Ex::Rel(Rel::Held, parts) = ex {
            if let Ex::Function(f) = &parts[1] {
                return Some(Target::Function(Id { unit: v, item: *f }));
            }
        }
        let unit = &self.w.units[v as usize];
        if let Some(name) = name.filter(|_| unit.library) {
            return Some(Target::Library(format!("{}.{name}", unit.module).into()));
        }
        let Ex::Member(of, name) = ex else { return None };
        if let Some(found) = self.held(&self.eval(v, of), name, 0) {
            return Some(Target::Library(found));
        }
        match self.provided(v, of, depth + 1).filter(|_| depth < 6)? {
            Target::Library(of) => Some(Target::Library(format!("{of}.{name}").into())),
            _ => None,
        }
    }

    /// The field `name` of `of`, when a library declares it.
    fn held(&self, of: &T, name: &str, depth: u32) -> Option<Name> {
        if depth > 8 {
            return None;
        }
        match of {
            T::Obj(id, _) => {
                for (class, _) in &self.line(self.w.whole(*id)).classes {
                    let decl = self.w.class(*class);
                    if let Some((_, ex)) = decl.fields.iter().find(|(n, _)| **n == *name) {
                        let left_out = matches!(ex, Ex::Or(parts) if parts.contains(&Ex::Lit(Op::Undefined)));
                        let hook = name.strip_prefix("on").is_some_and(|n| n.starts_with(|c: char| c.is_ascii_uppercase()));
                        let ours = !self.w.units[class.unit as usize].library;
                        return (!ours && !left_out && !hook).then(|| format!("{}.{name}", decl.path).into());
                    }
                }
                None
            }
            T::And(parts) => parts.iter().find_map(|p| self.held(p, name, depth + 1)),
            T::Or(parts) => {
                let mut parts = parts.iter().filter(|p| **p != T::Null);
                let first = self.held(parts.next()?, name, depth + 1)?;
                parts.all(|p| self.held(p, name, depth + 1).is_some()).then_some(first)
            }
            T::Dual(_, value) => self.held(value, name, depth + 1),
            T::Var(var) => match self.bound(var) {
                T::Var(_) => None,
                bound => self.held(&bound, name, depth + 1),
            },
            T::Module(m) => {
                let from = self.w.members[*m as usize][0];
                self.w.units[from as usize].library.then(|| format!("{}.{name}", self.w.units[from as usize].module).into())
            }
            _ => None,
        }
    }

    fn answer(&self, u: u32, site: &CallSite, seen: &mut Seen) -> Answer {
        self.guess.set(false);
        let ty = self.eval(u, &site.callee);
        // The arguments only choose among the signatures of one function.
        let observed = self.guess.get();
        let mut target = self.target(u, &ty, &site.args, site.new);
        let signature = match &target {
            Target::Unknown(Why::Value) => true,
            Target::Function(id) => &*self.w.function(*id).name == "()",
            _ => false,
        };
        if signature {
            let found = self.provided(u, &site.callee, 0);
            let better = |t: &Target| matches!(t, Target::Function(_)) || matches!(target, Target::Unknown(_));
            target = found.filter(better).unwrap_or(target);
        }
        if let Target::Function(id) = target {
            if !self.w.units[id.unit as usize].library {
                let decl = self.w.function(id);
                let spread = site.args.iter().any(|a| a.name.is_some());
                for (i, arg) in site.args.iter().enumerate().take(decl.params.len()) {
                    if arg.name.is_none() && decl.params[i].ty.is_none() && !decl.params[i].variadic {
                        self.guess.set(false);
                        let ty = match self.value_of(self.eval(u, &arg.value)) {
                            T::Text(_) => self.string(),
                            other => other,
                        };
                        seen.push((id, i as u16, ty, spread || self.guess.get()));
                    }
                }
            }
        }
        let likely = match (&target, &site.callee) {
            (Target::Unknown(_), Ex::Member(_, name)) => self.p.only_named(name),
            _ => None,
        };
        Answer {
            observed,
            likely,
            ..Answer::from(target)
        }
    }
}

fn mentions_this(ty: &T) -> bool {
    match ty {
        T::Var(name) => &**name == "this",
        T::Obj(_, many) | T::Tuple(many) | T::Or(many) | T::And(many) | T::Rel(_, many) => many.iter().any(mentions_this),
        T::Callable(many, ret) => many.iter().any(mentions_this) || mentions_this(ret),
        _ => false,
    }
}
