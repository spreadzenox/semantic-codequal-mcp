//! Puts the units together and answers: who is called?
use crate::rules::{self, Each, Rules};
use crate::unit::*;
use crate::written::When;
use sci_uast::{flag, Lang, Op};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[path = "lang/ruby/link.rs"]
mod ruby;

/// Function or class `item` of unit `unit`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Id {
    pub unit: u32,
    pub item: u32,
}

/// Why a target is not known. Reported to the user: an honest hole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Why {
    /// The value comes from a parameter nobody typed.
    Parameter,
    /// The value comes out of a library that is not described.
    LibraryResult,
    /// No such name in reach.
    Name,
    /// The class is known, the member is not.
    Member,
    /// A function held in a variable, a field or a container.
    Value,
    /// Several classes, not all known.
    Mixed,
    /// The definition depends on itself, or is too deep.
    Deep,
    /// The tree does not say.
    Expression,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Unknown(Why),
    Null,
    Class(Id),
    Obj(Id, Arc<[Ty]>),
    /// An object of class `.0`, seen from above class `.1`.
    Super(Id, Id),
    /// A function as it is written, its decorators left out.
    Raw(Id),
    /// Overloads of one function, and the receiver.
    Fn(Arc<[Id]>, Option<Arc<Ty>>),
    Module(Name),
    /// Something named in a library we have no description of.
    Lib(Name),
    LibObj(Name),
    /// Reached through an attribute of an object of such a library.
    Path(Name),
    Seq(Op, Arc<[Ty]>),
    Tuple(Arc<[Ty]>),
    Or(Arc<[Ty]>),
    Var(Name),
    /// The class of a type parameter: `type[T]`.
    VarClass(Name),
    Callable(Arc<[Ty]>, Arc<Ty>),
    /// A function with some of its arguments already given.
    Partial(Arc<Ty>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Target {
    Function(Id),
    /// An object is built; no constructor of its own.
    Class(Id),
    /// Known by its full name, in a library that is not described.
    Library(Name),
    OneOf(Vec<Target>),
    Unknown(Why),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub target: Target,
    /// Rests on what callers were seen passing, not on what is written.
    pub observed: bool,
    /// The only function of the project with this name, when nothing else is known.
    pub likely: Option<Id>,
    /// How the call is written, from the import down, when the function itself is not
    /// known: `django.db.models.Model.objects.filter`.
    pub path: Option<Name>,
    pub basis: Basis,
}

impl From<Target> for Answer {
    fn from(target: Target) -> Self {
        Self {
            target,
            observed: false,
            likely: None,
            path: None,
            basis: Basis::Written,
        }
    }
}

/// What an answer rests on, from the surest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Basis {
    #[default]
    Written,
    /// Only one class in reach answers to what is asked of the value.
    Named,
}

type Cached = RefCell<HashMap<Id, Option<(Ty, bool)>>>;

pub struct Project {
    pub units: Vec<Unit>,
    rules: Vec<Rules>,
    modules: HashMap<Name, Vec<u32>>,
    /// Last segment of a module name -> module names.
    tails: HashMap<Name, Vec<Name>>,
    globals: HashMap<Name, Vec<Id>>,
    /// In lower case, the names that are not, where the language does not care.
    folded: HashMap<String, Name>,
    /// Methods of a class, by name.
    methods: HashMap<Id, HashMap<Name, Vec<Id>>>,
    /// Class of each method.
    pub owners: HashMap<Id, Id>,
    /// Functions of the project by bare name.
    pub(crate) by_name: HashMap<Name, Vec<Id>>,
    fixtures: HashMap<Name, Vec<Id>>,
    observed: HashMap<(Id, u16), Ty>,
    /// Unit and position of the bound of each type parameter.
    bounds: HashMap<Name, (u32, u32)>,
    learned: Learned,
    /// Names that methods of the described libraries have.
    common: HashSet<Name>,
    /// Classes of the project below each class.
    children: HashMap<Id, Vec<Id>>,
    /// Modules somebody imports and nobody has, for whoever wants to know.
    missing: Option<std::sync::Mutex<HashSet<String>>>,
    ruby: ruby::World,
}

/// What the code that uses an undescribed library says of its functions
/// (their results, by position) and of its variables.
#[derive(Clone, Debug, Default, PartialEq)]
struct Learned {
    parts: HashMap<(Name, u16), Ty>,
    /// The types somebody writes, and those that are not interfaces.
    types: HashSet<Name>,
    solid: HashSet<Name>,
}

/// The only result of a function; the type of a variable or a field.
const RESULT: u16 = u16::MAX;
const VALUE: u16 = u16::MAX - 1;

/// What one thread saw: values of parameters, facts about libraries, their types.
#[derive(Default)]
struct Seen {
    passed: Vec<(Id, u16, Ty)>,
    facts: Vec<((Name, u16), Ty)>,
    solid: Vec<Name>,
}

/// Evaluation state; one per thread.
struct Eval<'p> {
    p: &'p Project,
    returns: Cached,
    exports: Cached,
    names: RefCell<HashMap<(u32, Name), Ty>>,
    params: RefCell<HashMap<(Id, u16), Option<(Ty, bool)>>>,
    fields: RefCell<HashMap<(Id, u32), Option<(Ty, bool)>>>,
    lines: RefCell<HashMap<Id, Arc<Line>>>,
    lining: RefCell<HashSet<Id>>,
    /// Types of undescribed libraries, as written somewhere.
    types: RefCell<HashSet<Name>>,
    missing: RefCell<HashSet<String>>,
    decorated: RefCell<HashMap<Id, Option<Decorated>>>,
    /// What methods return when called on a class other than theirs.
    on: RefCell<HashMap<(Id, Id), Option<(Ty, bool)>>>,
    /// What parameters hold during the call being evaluated; `THIS` is the receiver.
    given: RefCell<Vec<((Id, u16), Ty)>>,
    calls: Cell<u32>,
    /// Methods called on each expression of one unit.
    uses: RefCell<(Option<u32>, HashMap<Ex, Vec<Name>>)>,
    guess: Cell<bool>,
    depth: Cell<u32>,
    ruby: ruby::Memo,
}

/// What its decorators make of a function.
#[derive(Clone, Debug)]
enum Decorated {
    /// Calling it calls the function.
    Same,
    Value(Ty),
    /// Closure `.0` of decorator `.1`.
    Inner(Id, Id),
}

const THIS: u16 = u16::MAX;
/// Calls evaluated with their own arguments, one inside the other.
const MAX_CALLS: u32 = 3;

/// A class, its ancestors in lookup order, and whether some are out of reach.
#[derive(Debug, Default)]
struct Line {
    classes: Vec<(Id, Arc<[Ty]>)>,
    outside: Vec<Name>,
    /// Interfaces out of reach: they only promise methods.
    promised: Vec<Name>,
    unknown: bool,
}

const MAX_DEPTH: u32 = 60;

fn join(parts: Vec<Ty>) -> Ty {
    let mut out: Vec<Ty> = Vec::new();
    for part in parts {
        match part {
            Ty::Or(many) => {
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
        0 => Ty::Unknown(Why::Expression),
        1 => out.remove(0),
        n if n > 12 => Ty::Unknown(Why::Mixed),
        _ => Ty::Or(out.into()),
    }
}

/// The class of a name, in this file first, then in the files of its
/// language: what a base spelled for another evaluation resolves to here.
fn class_named(p: &Project, u: u32, name: &str) -> Option<Id> {
    let name = name.rsplit('.').next()?;
    let name = name.split('`').next()?;
    if name.is_empty() {
        return None;
    }
    let lang = p.units[u as usize].lang;
    let find = |u: usize| {
        p.units[u]
            .classes
            .iter()
            .position(|c| !c.name.is_empty() && (&*c.name == name || c.path.rsplit('.').next() == Some(name)))
            .map(|i| Id { unit: u as u32, item: i as u32 })
    };
    find(u as usize).or_else(|| (0..p.units.len()).find_map(|i| (p.units[i].lang.family() == lang.family() && !p.units[i].library).then(|| find(i)).flatten()))
}

/// The class a written base stands for, when the generic evaluation of it fails.
fn named_class(p: &Project, u: u32, ex: &Ex) -> Option<Id> {
    fn name_of(ex: &Ex) -> Option<&Name> {
        match ex {
            Ex::Name(name) | Ex::Var(name) | Ex::Within(_, name, _) => Some(name),
            Ex::Inst(of, _) | Ex::Given(of, _) => name_of(of),
            Ex::Import(_, Some(name)) | Ex::Member(_, name) => Some(name),
            _ => None,
        }
    }
    class_named(p, u, name_of(ex)?)
}

/// The last name of a written type of C: its base, when it has one.
fn type_name(ty: &crate::lang::c::form::Type) -> Option<&str> {
    use crate::lang::c::form::Type;
    match ty {
        Type::Named(path) => path.parts.last().map(|(name, _)| &**name),
        Type::Const(of) | Type::Ptr(of) | Type::Pack(of) => type_name(of),
        Type::Ref(of, _) => type_name(of),
        _ => None,
    }
}

impl Project {
    pub fn new(mut units: Vec<Unit>) -> Self {
        crate::lang::go::name_modules(&mut units);
        let mut p = Self {
            rules: units.iter().map(|u| rules::of(u.lang)).collect(),
            ruby: ruby::World::new(&units),
            units,
            modules: HashMap::new(),
            tails: HashMap::new(),
            globals: HashMap::new(),
            folded: HashMap::new(),
            methods: HashMap::new(),
            owners: HashMap::new(),
            by_name: HashMap::new(),
            fixtures: HashMap::new(),
            observed: HashMap::new(),
            bounds: HashMap::new(),
            learned: Learned::default(),
            children: HashMap::new(),
            common: HashSet::new(),
            missing: None,
        };
        for (u, unit) in p.units.iter().enumerate() {
            if unit.manifest {
                continue;
            }
            let list = p.modules.entry(unit.module.clone()).or_default();
            if list.is_empty() {
                let tail = unit.module.rsplit(['.', '/']).next().unwrap_or("");
                p.tails
                    .entry(tail.into())
                    .or_default()
                    .push(unit.module.clone());
            }
            list.push(u as u32);
            for (b, bound) in unit.bounds.iter().enumerate() {
                p.bounds.insert(bound.name.clone(), (u as u32, b as u32));
            }
            for space in unit.classes.iter().filter(|c| c.op == Op::Namespace) {
                let mut full = format!("{}.{}", unit.module, space.path);
                while !full.is_empty() {
                    let name: Name = full.trim_start_matches('.').into();
                    let list = p.modules.entry(name).or_default();
                    if list.last() == Some(&(u as u32)) {
                        break;
                    }
                    list.push(u as u32);
                    full.truncate(full.rfind('.').unwrap_or(0));
                }
            }
            if let Some(other) = crate::other_name(unit) {
                let other: Name = other.into();
                let list = p.modules.entry(other.clone()).or_default();
                if list.is_empty() {
                    p.tails.entry(other.rsplit('.').next().unwrap_or("").into()).or_default().push(other.clone());
                }
                list.push(u as u32);
                for (e, (name, _)) in unit.exports.iter().enumerate() {
                    p.globals.entry(format!("{other}.{name}").into()).or_default().push(Id { unit: u as u32, item: e as u32 });
                }
            }
            for (e, (name, _)) in unit.exports.iter().enumerate() {
                let full: Name = if unit.module.is_empty() {
                    name.clone()
                } else {
                    format!("{}.{name}", unit.module).into()
                };
                if p.rules[u].folds && full.contains(char::is_uppercase) && !name.starts_with('$') {
                    p.folded.insert(full.to_lowercase(), full.clone());
                }
                p.globals.entry(full).or_default().push(Id {
                    unit: u as u32,
                    item: e as u32,
                });
            }
            if unit.library {
                let methods = unit.functions.iter().filter(|f| f.owner != Owner::None);
                p.common.extend(methods.map(|f| f.name.clone()));
            } else {
                for (f, decl) in unit.functions.iter().enumerate() {
                    if decl.fixture {
                        p.fixtures.entry(decl.name.clone()).or_default().push(Id {
                            unit: u as u32,
                            item: f as u32,
                        });
                    }
                    if !decl.name.is_empty() && decl.flags & flag::DECLARATION == 0 {
                        p.by_name.entry(decl.name.clone()).or_default().push(Id {
                            unit: u as u32,
                            item: f as u32,
                        });
                    }
                }
            }
        }
        let (mut owned, mut aside) = (Vec::new(), Vec::new());
        {
            let eval = Eval::new(&p);
            for (u, unit) in p.units.iter().enumerate() {
                for (f, decl) in unit.functions.iter().enumerate() {
                    let class = match &decl.owner {
                        Owner::None | Owner::Inside(_) => None,
                        _ if unit.lang == Lang::Ruby => None,
                        Owner::Class(c) => {
                            let class = &unit.classes[*c as usize];
                            // `impl T { … }`: the methods belong to `T`.
                            if class.op == Op::Impl {
                                let name = class
                                    .name
                                    .rsplit('.')
                                    .next()
                                    .unwrap_or("")
                                    .split('<')
                                    .next()
                                    .unwrap_or("");
                                eval.class_of(&eval.free(u as u32, name))
                            } else {
                                Some(Id {
                                    unit: u as u32,
                                    item: *c,
                                })
                            }
                        }
                        Owner::Named(ex) => eval.class_of(&eval.eval(u as u32, ex)),
                    };
                    if let Some(class) = class {
                        let list = if decl.hidden { &mut aside } else { &mut owned };
                        list.push((
                            class,
                            decl.name.clone(),
                            Id {
                                unit: u as u32,
                                item: f as u32,
                            },
                        ));
                    }
                }
            }
        }
        let mut children: HashMap<Id, Vec<Id>> = HashMap::new();
        {
            let eval = Eval::new(&p);
            // The scripts have their own evaluator: `Ex::Super` names a class there, a function here.
            for (u, unit) in p.units.iter().enumerate().filter(|(i, u)| u.script.is_none() && (!u.library || p.rules[*i].narrows)) {
                for (c, class) in unit.classes.iter().enumerate() {
                    let id = Id { unit: u as u32, item: c as u32 };
                    // `extension T: P`, `impl Trait for T`: the conformance
                    // is the type's own, not the block's.
                    let subject = (class.op == Op::Impl)
                        .then(|| {
                            let name = class.name.rsplit('.').next().unwrap_or("").split('<').next().unwrap_or("");
                            eval.class_of(&eval.free(u as u32, name))
                        })
                        .flatten();
                    for base in class.mixed.iter().map(|m| &m.1).chain(&class.bases) {
                        // A base a language evaluated apart spells (`Within` in C#)
                        // is unknown here: the class of that name in reach is its base.
                        if let Some(base) = eval.class_of(&eval.eval(u as u32, base)).or_else(|| named_class(&p, u as u32, base)) {
                            children.entry(base).or_default().push(id);
                            if let Some(subject) = subject.filter(|s| *s != id) {
                                children.entry(base).or_default().push(subject);
                            }
                        }
                    }
                }
                // C keeps its bases in its own forms, beside these classes.
                if let Some(file) = &unit.c {
                    for (c, class) in file.classes.iter().enumerate() {
                        if c >= unit.classes.len() {
                            continue;
                        }
                        for base in &class.bases {
                            if let Some(base) = type_name(base).and_then(|name| class_named(&p, u as u32, name)) {
                                children.entry(base).or_default().push(Id { unit: u as u32, item: c as u32 });
                            }
                        }
                    }
                }
            }
        }
        p.children = children;
        for (class, name, id) in owned {
            p.methods
                .entry(class)
                .or_default()
                .entry(name)
                .or_default()
                .push(id);
            p.owners.insert(id, class);
        }
        for (class, name, id) in aside {
            p.owners.insert(id, class);
            p.methods.entry(class).or_default().entry(name).or_insert_with(|| vec![id]);
        }
        if p.units.iter().any(|u| u.spare) {
            let units = &p.units;
            for ids in p.methods.values_mut().flat_map(HashMap::values_mut) {
                ids.sort_by_key(|id| units[id.unit as usize].spare);
            }
        }
        ruby::furnish(&mut p);
        p
    }

    /// The only method of the project with this name, unless the libraries have
    /// one too: `append` is more likely a list's.
    pub(crate) fn only_named(&self, name: &Name) -> Option<Id> {
        match self.by_name.get(name)?.as_slice() {
            [one] if name.len() > 3 && self.owners.contains_key(one) && !self.common.contains(name) => {
                Some(*one)
            }
            _ => None,
        }
    }

    /// The classes that end up with the methods of trait `id`.
    fn using(&self, id: Id) -> Vec<Id> {
        let (mut out, mut stack, mut seen) = (Vec::new(), vec![id], HashSet::new());
        while let Some(id) = stack.pop() {
            for user in self.children.get(&id).into_iter().flatten() {
                if !seen.insert(*user) {
                } else if self.class(*user).op == Op::Trait {
                    stack.push(*user);
                } else {
                    out.push(*user);
                }
            }
        }
        out
    }

    /// The class a method is written for outside it: `Impl::compute` in C++,
    /// a Rust method in `impl Trait for Type`. Its path names the class, in
    /// its own file first, then in the one file that declares it.
    fn owner_by_path(&self, id: Id) -> Option<Id> {
        let decl = self.function(id);
        let lang = self.units[id.unit as usize].lang;
        if decl.name.is_empty() || (decl.receiver == Receiver::None && lang != Lang::Rust) {
            return None;
        }
        let (head, last) = decl.path.rsplit_once('.')?;
        if head.is_empty() || last != decl.name.rsplit('.').next().unwrap_or(&decl.name) {
            return None;
        }
        let (mut mine, mut all) = (Vec::new(), Vec::new());
        for (u, unit) in self.units.iter().enumerate() {
            if unit.library || unit.lang != lang {
                continue;
            }
            for (i, class) in unit.classes.iter().enumerate() {
                if !class.name.is_empty() && class.op != Op::Impl && class.op != Op::Namespace && &*class.path == head {
                    let at = Id { unit: u as u32, item: i as u32 };
                    if u as u32 == id.unit {
                        mine.push(at);
                    }
                    all.push(at);
                }
            }
        }
        match mine.as_slice() {
            [one] => Some(*one),
            [] if all.len() == 1 => all.first().copied(),
            _ => None,
        }
    }

    /// Methods of `id`'s ancestors that it implements or overrides: a call
    /// through one of them may land on `id`. By name and arity, as methods
    /// are held here.
    pub fn supers(&self, id: Id) -> Vec<Id> {
        fn is_protocol(base: &Ex) -> bool {
            match base {
                Ex::Name(name) | Ex::Member(_, name) => name.rsplit('.').next() == Some("Protocol"),
                Ex::Within(_, name, _) => name.rsplit('.').next() == Some("Protocol"),
                Ex::Inst(inner, _) | Ex::Given(inner, _) => is_protocol(inner),
                _ => false,
            }
        }
        let decl = self.function(id);
        // A Rust `impl` method has no owner here, or the `impl` block
        // itself: the shared evaluator does not find its type, as a Rust
        // file feeds it no exports. A C++ method written outside its class
        // has none either. The type stands in the function's path.
        let rust = self.units[id.unit as usize].lang == Lang::Rust;
        let owner = self
            .owners
            .get(&id)
            .copied()
            .filter(|o| !rust || self.class(*o).op != Op::Impl)
            .or_else(|| self.owner_by_path(id));
        let Some(owner) = owner else { return Vec::new() };
        let mut parents: HashMap<Id, Vec<Id>> = HashMap::new();
        for (base, children) in &self.children {
            for child in children {
                parents.entry(*child).or_default().push(*base);
            }
        }
        // An explicit implementation is named for its interface here:
        // `IGreeter.Greet` implements `IGreeter`'s `Greet`.
        let short = decl.name.rsplit('.').next().unwrap_or(&decl.name);
        let (mut out, mut stack, mut seen) = (Vec::new(), vec![owner], HashSet::from([owner]));
        while let Some(at) = stack.pop() {
            for parent in parents.get(&at).into_iter().flatten() {
                if !seen.insert(*parent) {
                    continue;
                }
                if let Some(ids) = self.methods.get(parent).and_then(|m| m.get(&decl.name).or_else(|| m.get(short))) {
                    for via in ids {
                        let other = self.function(*via);
                        let arity = other.params.len() == decl.params.len() || other.params.is_empty() || decl.params.is_empty();
                        if *via != id && arity && !out.contains(via) {
                            out.push(*via);
                        }
                    }
                }
                stack.push(*parent);
            }
        }
        // A definition that fills a declaration of its own class, a protocol
        // default in an extension: calls through that declaration may land here.
        if decl.flags & flag::DECLARATION == 0 {
            if let Some(ids) = self.methods.get(&owner).and_then(|m| m.get(&decl.name).or_else(|| m.get(short))) {
                for via in ids {
                    let other = self.function(*via);
                    let arity = other.params.len() == decl.params.len() || other.params.is_empty() || decl.params.is_empty();
                    if *via != id && other.flags & flag::DECLARATION != 0 && arity && !out.contains(via) {
                        out.push(*via);
                    }
                }
            }
        }
        // Structural interfaces declare no parent: Go, a Rust trait, a
        // TypeScript interface, a Python Protocol. A type with every method
        // of one may receive its calls all the same.
        let lang = self.units[owner.unit as usize].lang;
        if matches!(lang, Lang::Go | Lang::Rust | Lang::TypeScript | Lang::JavaScript | Lang::Python) {
            // Without a receiver: Go writes it, an interface method does not.
            let eff = |f: &FnDecl| f.params.len().saturating_sub(usize::from(f.receiver != Receiver::None));
            let arity = |a: &FnDecl, b: &FnDecl| eff(a) == eff(b) || eff(a) == 0 || eff(b) == 0;
            for (u, unit) in self.units.iter().enumerate() {
                if unit.library || unit.lang.family() != lang.family() {
                    continue;
                }
                for (c, class) in unit.classes.iter().enumerate() {
                    let iface = Id { unit: u as u32, item: c as u32 };
                    if iface == owner {
                        continue;
                    }
                    let structural = match lang {
                        Lang::Rust => class.op == Op::Trait,
                        Lang::Python => class.op == Op::Interface || class.bases.iter().any(is_protocol),
                        _ => class.op == Op::Interface,
                    };
                    if !structural {
                        continue;
                    }
                    let mut wanted: Vec<(&Name, usize, bool)> = Vec::new();
                    let (mut stack, mut seen) = (vec![iface], HashSet::from([iface]));
                    while let Some(at) = stack.pop() {
                        if let Some(methods) = self.methods.get(&at) {
                            for (mname, ids) in methods {
                                if !wanted.iter().any(|(n, _, _)| *n == mname) {
                                    if let Some(first) = ids.first() {
                                        let given = lang == Lang::Rust && self.function(*first).flags & flag::DECLARATION == 0;
                                        wanted.push((mname, eff(self.function(*first)), given));
                                    }
                                }
                            }
                        }
                        for parent in parents.get(&at).into_iter().flatten() {
                            if seen.insert(*parent) {
                                stack.push(*parent);
                            }
                        }
                    }
                    if !wanted.iter().any(|(n, count, _)| *n == &decl.name && (*count == eff(decl) || *count == 0 || eff(decl) == 0)) {
                        continue;
                    }
                    let has_all = wanted.iter().all(|(mname, count, given)| {
                        // A trait default is provided by the trait itself:
                        // whoever does not write it still has it.
                        if *given {
                            return true;
                        }
                        let fits = |got: usize| got == *count || got == 0 || *count == 0;
                        if self.methods.get(&owner).and_then(|own| own.get(*mname)).is_some_and(|ids| ids.iter().any(|oid| fits(eff(self.function(*oid))))) {
                            return true;
                        }
                        // Methods of this type were not registered under
                        // it, a Rust type in an `impl` block: a function
                        // of the same file, under the type's path, has it.
                        let owner_path: &str = &self.class(owner).path;
                        self.units[owner.unit as usize]
                            .functions
                            .iter()
                            .filter(|f| *f.name == ***mname && f.path.rsplit_once('.').is_some_and(|(h, _)| h == owner_path))
                            .any(|f| fits(eff(f)))
                    });
                    if has_all {
                        if let Some(ids) = self.methods.get(&iface).and_then(|m| m.get(&decl.name)) {
                            for via in ids {
                                if *via != id && arity(self.function(*via), decl) && !out.contains(via) {
                                    out.push(*via);
                                }
                            }
                        }
                    }
                }
            }
        }
        // A declaration whose definition stands beside it, a C++ method
        // written outside its class: callers are written on the definition.
        let mut more: Vec<Id> = Vec::new();
        for via in &out {
            let other = self.function(*via);
            if other.flags & flag::DECLARATION == 0 {
                continue;
            }
            for (j, f) in self.units[via.unit as usize].functions.iter().enumerate() {
                let at = Id { unit: via.unit, item: j as u32 };
                let arity = f.params.len() == decl.params.len() || f.params.is_empty() || decl.params.is_empty();
                if at != *via && at != id && f.flags & flag::DECLARATION == 0 && f.path == other.path && arity && !out.contains(&at) && !more.contains(&at) {
                    more.push(at);
                }
            }
        }
        out.extend(more);
        out
    }

    /// Bare name a call site calls, for readers that keep no callee in `Ex`.
    pub fn call_name(&self, unit: u32, call: usize) -> Option<String> {
        fn form(ex: &crate::lang::c::form::Ex) -> Option<String> {
            match ex {
                crate::lang::c::form::Ex::Name(name) | crate::lang::c::form::Ex::Global(name) => Some(name.to_string()),
                crate::lang::c::form::Ex::Member(_, name, _) => Some(name.to_string()),
                crate::lang::c::form::Ex::Given(inner, _) => form(inner),
                _ => None,
            }
        }
        let unit = &self.units[unit as usize];
        match unit.calls.get(call).map(|s| &s.callee) {
            Some(Ex::Name(name)) | Some(Ex::Member(_, name)) => Some(name.to_string()),
            _ => unit.c.as_ref().and_then(|file| file.sites.get(call)).and_then(|site| form(&site.callee)),
        }
    }

    pub fn function(&self, id: Id) -> &FnDecl {
        &self.units[id.unit as usize].functions[id.item as usize]
    }

    pub fn class(&self, id: Id) -> &ClassDecl {
        &self.units[id.unit as usize].classes[id.item as usize]
    }

    pub fn name(&self, target: &Target) -> String {
        let full = |u: u32, path: &str| {
            let module = &self.units[u as usize].module;
            if module.is_empty() {
                path.to_owned()
            } else {
                format!("{module}.{path}")
            }
        };
        match target {
            Target::Function(id) => full(id.unit, &self.function(*id).path),
            Target::Class(id) => full(id.unit, &self.class(*id).path),
            Target::Library(name) => name.to_string(),
            Target::OneOf(many) => many
                .iter()
                .map(|t| self.name(t))
                .collect::<Vec<_>>()
                .join(" | "),
            Target::Unknown(why) => format!("? {why:?}"),
        }
    }

    /// How a call was read and what its callee evaluates to, for whoever debugs a language.
    pub fn explain(&self, unit: u32, call: usize) -> String {
        if self.units[unit as usize].swift.is_some() {
            return crate::lang::swift::link::explain(&self.units, unit, call as u32);
        }
        if self.units[unit as usize].jvm.is_some() {
            return crate::lang::jvm::link::explain(&self.units, unit, call as u32);
        }
        let site = &self.units[unit as usize].calls[call];
        let eval = Eval::new(self);
        let mut out = format!("{:?}\n", site.callee);
        let mut ex = &site.callee;
        loop {
            out.push_str(&format!("  {:?}\n", eval.eval(unit, ex)));
            ex = match ex {
                Ex::Member(of, _) | Ex::Call(of, ..) | Ex::Elem(of) | Ex::Index(of, _) => of,
                Ex::Enter(of) | Ex::Unwrap(of) | Ex::Await(of) => of,
                _ => return out,
            };
        }
    }

    /// One answer per call site of the project files, in order; nothing for libraries.
    pub fn resolve(&mut self) -> Vec<Vec<Answer>> {
        let mut out = Vec::new();
        for round in 0..3 {
            let (answers, seen, learned) = self.round();
            out = answers;
            if round == 2 || seen == self.observed && learned == self.learned {
                break;
            }
            self.observed = seen;
            self.learned = learned;
        }
        crate::lang::script::link::resolve(self, &mut out);
        crate::lang::csharp::resolve(self, &mut out);
        crate::lang::rust::link::resolve(self, &mut out);
        crate::lang::c::link::resolve(&self.units, &mut out);
        crate::lang::swift::link::resolve(self, &mut out);
        crate::lang::jvm::link::resolve(self, &mut out);
        out
    }

    /// The modules that one round of answers asks for in vain, in order.
    pub(crate) fn missed(&mut self) -> Vec<String> {
        self.missing = Some(Default::default());
        self.round();
        let missing = self.missing.take().and_then(|m| m.into_inner().ok()).unwrap_or_default();
        let mut missing: Vec<_> = missing.into_iter().collect();
        missing.sort_unstable();
        missing
    }

    #[allow(clippy::type_complexity)]
    fn round(&self) -> (Vec<Vec<Answer>>, HashMap<(Id, u16), Ty>, Learned) {
        let units: Vec<u32> = (0..self.units.len() as u32)
            .filter(|u| !self.units[*u as usize].library && !apart(&self.units[*u as usize]))
            .collect();
        let types = std::sync::Mutex::new(HashSet::new());
        let parts = parallel(&units, || Eval::new(self), |eval, u| {
            let unit = &self.units[u as usize];
            let mut seen = Seen::default();
            let answers: Vec<_> = unit.calls.iter().map(|site| eval.answer(u, site, &mut seen)).collect();
            for (value, ty) in &unit.facts {
                eval.learn(u, value, || eval.eval(u, ty), &mut seen);
            }
            types.lock().expect("no panic").extend(eval.types.take());
            if let Some(missing) = &self.missing {
                missing.lock().expect("no panic").extend(eval.missing.take());
            }
            (answers, seen)
        });
        let mut answers = vec![Vec::new(); self.units.len()];
        let mut seen: HashMap<(Id, u16), Vec<Ty>> = HashMap::new();
        let mut facts: HashMap<(Name, u16), Vec<Ty>> = HashMap::new();
        let mut solid = HashSet::new();
        let test: Vec<bool> = self.units.iter().map(|unit| in_tests(&unit.path)).collect();
        for (u, (list, told)) in parts {
            answers[u as usize] = list;
            solid.extend(told.solid);
            for (key, ty) in told.facts {
                let slot = facts.entry(key).or_default();
                if slot.len() < 4 && !slot.contains(&ty) {
                    slot.push(ty);
                }
            }
            for (id, i, ty) in told.passed {
                // What tests pass to the code says what they fake, not what it receives.
                if test[u as usize] && !test[id.unit as usize] {
                    continue;
                }
                let slot = seen.entry((id, i)).or_default();
                if slot.len() < 16 && !slot.contains(&ty) {
                    slot.push(ty);
                }
            }
        }
        let seen = seen
            .into_iter()
            .map(|(key, types)| (key, join(types)))
            .filter(|(_, ty)| *ty != Ty::Null)
            .collect();
        // Users who disagree teach nothing.
        let parts = facts.into_iter().filter(|f| f.1.len() == 1);
        let learned = Learned {
            parts: parts.map(|(key, mut types)| (key, types.remove(0))).collect(),
            types: types.into_inner().expect("no panic"),
            solid,
        };
        (answers, seen, learned)
    }
}

/// Languages evaluated by the rules of their own compiler.
fn apart(unit: &Unit) -> bool {
    unit.script.is_some() || matches!(unit.lang, Lang::CSharp | Lang::Rust | Lang::C | Lang::Cpp | Lang::Java | Lang::Kotlin | Lang::Swift)
}

/// Does the same work on many units, each thread with a state of its own.
pub(crate) fn parallel<S, T: Send>(
    units: &[u32],
    state: impl Fn() -> S + Sync,
    work: impl Fn(&S, u32) -> T + Sync,
) -> Vec<(u32, T)> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let run = || {
        let (state, mut out) = (state(), Vec::new());
        while let Some(u) = units.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            out.push((*u, work(&state, *u)));
        }
        out
    };
    let mut parts: Vec<(u32, T)> = std::thread::scope(|s| {
        // Evaluation is recursive; memory is only taken when it is used.
        let spawn = || std::thread::Builder::new().stack_size(256 << 20).spawn_scoped(s, &run);
        // A machine short of threads or of addresses gives fewer, or none.
        let workers: Vec<_> = (0..threads).filter_map(|_| spawn().ok()).collect();
        if workers.is_empty() {
            return run();
        }
        workers.into_iter().flat_map(|w| w.join().expect("no panic")).collect()
    });
    parts.sort_unstable_by_key(|p| p.0);
    parts
}

impl<'p> Eval<'p> {
    fn new(p: &'p Project) -> Self {
        Self {
            p,
            returns: RefCell::default(),
            exports: RefCell::default(),
            names: RefCell::default(),
            params: RefCell::default(),
            fields: RefCell::default(),
            lines: RefCell::default(),
            lining: RefCell::default(),
            types: RefCell::default(),
            missing: RefCell::default(),
            decorated: RefCell::default(),
            on: RefCell::default(),
            given: RefCell::default(),
            calls: Cell::new(0),
            uses: RefCell::default(),
            guess: Cell::new(false),
            depth: Cell::new(0),
            ruby: ruby::Memo::default(),
        }
    }

    fn rules(&self, u: u32) -> &Rules {
        &self.p.rules[u as usize]
    }

    fn cut(&self) -> Ty {
        self.ruby.cut.set(self.ruby.cut.get() + 1);
        Ty::Unknown(Why::Deep)
    }

    /// Memoised, and `Deep` when it needs itself.
    fn cached(&self, cache: &Cached, id: Id, f: impl FnOnce() -> Ty) -> Ty {
        if let Some(found) = cache.borrow().get(&id) {
            return match found {
                Some((ty, guess)) => {
                    self.guess.set(self.guess.get() | guess);
                    ty.clone()
                }
                None => self.cut(),
            };
        }
        cache.borrow_mut().insert(id, None);
        let before = self.guess.replace(false);
        let given = self.given.take();
        let ty = f();
        self.given.replace(given);
        cache
            .borrow_mut()
            .insert(id, Some((ty.clone(), self.guess.get())));
        self.guess.set(before | self.guess.get());
        ty
    }

    fn native(&self, u: u32, which: usize) -> Ty {
        let name = self.rules(u).natives[which];
        if name.is_empty() {
            return Ty::Unknown(Why::Member);
        }
        let (module, class) = name.rsplit_once('.').unwrap_or(("", name));
        match self.export(module, class) {
            Some(Ty::Class(id)) => Ty::Obj(id, Arc::new([])),
            _ => Ty::LibObj(name.into()),
        }
    }

    /// A container as an object of its class.
    fn plain(&self, u: u32, ty: &Ty) -> Option<Ty> {
        let (which, args) = match ty {
            Ty::Seq(Op::MapOf, args) => (6, args.clone()),
            Ty::Seq(Op::SetOf, args) => (7, args.clone()),
            Ty::Seq(Op::Generator, args) => (8, args.clone()),
            Ty::Seq(_, args) => (5, args.clone()),
            Ty::Tuple(parts) if self.rules(u).lang == Lang::Python => {
                return match self.export("builtins", "tuple") {
                    Some(Ty::Class(id)) => Some(Ty::Obj(id, vec![join(parts.to_vec())].into())),
                    _ => None,
                };
            }
            _ => return None,
        };
        match self.native(u, which) {
            Ty::Obj(id, _) => Some(Ty::Obj(id, args)),
            _ => None,
        }
    }

    // Names.

    fn named(&self, u: u32, name: &Name) -> Ty {
        let key = (u, name.clone());
        if let Some(ty) = self.names.borrow().get(&key) {
            return ty.clone();
        }
        let before = self.guess.replace(false);
        let ty = self.free(u, name);
        // An answer cut short by a definition in progress is not kept.
        if !self.guess.get() && !matches!(ty, Ty::Unknown(Why::Deep)) {
            self.names.borrow_mut().insert(key, ty.clone());
        }
        self.guess.set(before | self.guess.get());
        ty
    }

    fn free(&self, u: u32, name: &str) -> Ty {
        let unit = &self.p.units[u as usize];
        let rules = self.rules(u);
        let spaces = || {
            unit.classes
                .iter()
                .filter(|c| c.op == Op::Namespace)
                .map(|c| &*c.path)
        };
        let mut prefixes: Vec<&str> = vec![""];
        for space in spaces() {
            let mut s = space;
            loop {
                if !prefixes.contains(&s) {
                    prefixes.push(s);
                }
                match s.rsplit_once('.') {
                    Some((up, _)) if rules.outer_spaces => s = up,
                    _ => break,
                }
            }
        }
        prefixes.sort_by_key(|p| std::cmp::Reverse(p.len()));
        for prefix in prefixes {
            let local = if prefix.is_empty() {
                name.to_owned()
            } else {
                format!("{prefix}.{name}")
            };
            let full = if unit.module.is_empty() { local.clone() } else { format!("{}.{local}", unit.module) };
            let own: Vec<Ty> = self.p.globals.get(full.as_str()).map_or(vec![], |all| {
                all.iter().filter(|id| id.unit == u).map(|id| self.export_at(*id)).collect()
            });
            if !own.is_empty() {
                return self.overloads(own);
            }
            if rules.sigil && name.starts_with('$') && prefix.is_empty() {
                // A global another file sets, or the variable of the file that includes this one.
                self.guess.set(true);
            }
            if rules.shared_module {
                if let Some(ty) = self.export(&unit.module, &local) {
                    return ty;
                }
            }
        }
        // The last one read hides the others.
        for star in unit.stars.iter().rev() {
            if let Some(module) = self.module(u, star) {
                if let Some(ty) = self.export(&module, name) {
                    return ty;
                }
            }
        }
        if let Some(ty) = self.export(self.rules(u).builtins, name) {
            return ty;
        }
        if let (Lang::Go, [star]) = (unit.lang, unit.stars.as_slice()) {
            // `import . "x"` brings the one name nobody else has.
            if name.starts_with(char::is_uppercase) && self.module(u, star).is_none() {
                return Ty::Lib(format!("{star}.{name}").into());
            }
        }
        if rules.open_modules && !name.starts_with('$') {
            // `X\\Foo` is the class of a library, `foo` its function.
            let space = spaces().next().filter(|_| name.starts_with(char::is_uppercase));
            return Ty::Lib(space.map_or(name.into(), |s| format!("{s}.{name}").into()));
        }
        Ty::Unknown(Why::Name)
    }

    fn export_at(&self, at: Id) -> Ty {
        self.cached(&self.exports, at, || {
            self.eval(
                at.unit,
                &self.p.units[at.unit as usize].exports[at.item as usize].1,
            )
        })
    }

    /// Several definitions of one name: overloads when they are functions.
    fn overloads(&self, parts: Vec<Ty>) -> Ty {
        let mut ids = Vec::new();
        for part in &parts {
            match part {
                Ty::Fn(more, None) => ids.extend(more.iter().copied()),
                _ => return join(parts),
            }
        }
        ids.sort_unstable();
        ids.dedup();
        let name = |id: &Id| (id.unit, &self.p.function(*id).path);
        if ids.iter().any(|id| {
            self.p.rules[id.unit as usize].lang == Lang::Python && name(id) != name(&ids[0])
        }) {
            return join(parts);
        }
        Ty::Fn(ids.into(), None)
    }

    fn export(&self, module: &str, name: &str) -> Option<Ty> {
        self.export_past(module, name, &mut Vec::new())
    }

    /// `seen`: the modules whose `*` were followed. Ten that take everything of
    /// each other have a million paths.
    fn export_past(&self, module: &str, name: &str, seen: &mut Vec<Name>) -> Option<Ty> {
        let full = if module.is_empty() {
            name.to_owned()
        } else {
            format!("{module}.{name}")
        };
        if let Some(found) = self.p.globals.get(full.as_str()) {
            let spare = |id: &&Id| self.p.units[id.unit as usize].spare;
            let usual = found.iter().filter(|id| !spare(id)).count();
            // `x` next to `import x`: a definition wins over a re-export.
            let seen = |id: &&Id| {
                let unit = &self.p.units[id.unit as usize];
                (usual == 0 || !unit.spare)
                    && !(self.rules(id.unit).private_imports
                        && matches!(unit.exports[id.item as usize].1, Ex::Import(..)))
            };
            let found: Vec<Ty> = found.iter().filter(seen).map(|id| self.export_at(*id)).collect();
            if !found.is_empty() {
                // `from package import x` in the package itself: the module `x`.
                return Some(match self.overloads(found) {
                    Ty::Unknown(Why::Deep | Why::Name) if self.p.modules.contains_key(full.as_str()) => {
                        Ty::Module(full.into())
                    }
                    Ty::Unknown(why @ (Why::Deep | Why::Name)) => {
                        self.missing.borrow_mut().insert(full);
                        Ty::Unknown(why)
                    }
                    ty => ty,
                });
            }
        }
        if self.p.modules.contains_key(full.as_str()) {
            return Some(Ty::Module(full.into()));
        }
        if !self.p.folded.is_empty() && !full.contains('$') {
            // `STRLEN()`, `new datetime`
            let lower = full.to_lowercase();
            let real = self.p.folded.get(&lower).map(|n| &**n).unwrap_or(&lower);
            if *real != *full && self.p.globals.contains_key(real) {
                return self.export_past("", real, seen);
            }
        }
        if !seen.iter().any(|m| **m == *module) {
            seen.push(module.into());
            for u in self.p.modules.get(module)? {
                // `using` and `#include` import for one file, they hand nothing on.
                if self.rules(*u).shared_module {
                    return None;
                }
                for star in self.p.units[*u as usize].stars.iter().rev() {
                    match self.module(*u, star) {
                        Some(from) if *from != *module => {
                            if let Some(ty) = self.export_past(&from, name, seen) {
                                return Some(ty);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        if self.p.missing.is_some() {
            // Perhaps a module of its own.
            self.missing.borrow_mut().insert(full);
        }
        None
    }

    /// The module `written` stands for in unit `u`, if the project has it.
    fn module(&self, u: u32, written: &str) -> Option<Name> {
        let unit = &self.p.units[u as usize];
        let tries = (self.rules(u).candidates)(&unit.module, &unit.path, written);
        if unit.lang == Lang::Python {
            // `logging.py` next to a file does not hide the standard one.
            let known = self.p.modules.get_key_value(written);
            if let Some((name, _)) = known.filter(|(_, units)| units.iter().any(|u| self.p.units[*u as usize].library)) {
                return Some(name.clone());
            }
        }
        for name in &tries {
            if let Some((found, _)) = self.p.modules.get_key_value(name.as_str()) {
                return Some(found.clone());
            }
            // A package without a file of its own: `google.cloud`.
        }
        if self.p.missing.is_some() {
            self.missing.borrow_mut().extend(tries.iter().cloned());
        }
        // `src.app.x` imported as `app.x`, or a Go path below the module name.
        // With its `go.mod`, a Go module has its full name.
        let absolute = unit.lang == Lang::Python && !written.starts_with('.');
        let written = if absolute { written } else { tries.first()?.as_str() };
        let tail = written.rsplit(['.', '/']).next()?;
        if matches!(unit.lang, Lang::TypeScript | Lang::JavaScript)
            || self.rules(u).open_modules
            || !written.contains(['.', '/']) && unit.lang != Lang::Go
        {
            return None;
        }
        let mut near: Vec<&Name> = self
            .p
            .tails
            .get(tail)?
            .iter()
            .filter(|m| {
                let (long, short) = if m.len() > written.len() {
                    (&***m, written)
                } else {
                    (written, &***m)
                };
                !short.is_empty()
                    && long.ends_with(short)
                    && (long.len() == short.len()
                        || long[..long.len() - short.len()].ends_with(['.', '/']))
                    && (m.len() > written.len() || unit.lang == Lang::Go)
            })
            .collect();
        // One file under its two names.
        near.dedup_by(|a, b| self.p.modules[*a] == self.p.modules[*b]);
        match near.as_slice() {
            // `log` of the project is not the `log` of the library.
            [one] if unit.lang != Lang::Go || self.p.modules[*one].iter().all(|u| !self.p.units[*u as usize].library) => {
                Some((*one).clone())
            }
            _ => None,
        }
    }

    // Classes.

    fn class_of(&self, ty: &Ty) -> Option<Id> {
        match ty {
            Ty::Class(id) | Ty::Obj(id, _) | Ty::Super(id, _) => Some(*id),
            _ => None,
        }
    }

    fn vars(&self, id: Id) -> Vec<Name> {
        let class = self.p.class(id);
        if self.p.units[id.unit as usize].lang == Lang::Ruby {
            return self.rb_vars(id);
        }
        if !class.vars.is_empty() {
            return class.vars.clone();
        }
        if self.p.units[id.unit as usize].lang != Lang::Python {
            return Vec::new();
        }
        let mut out = Vec::new();
        for generic_only in [true, false] {
            for base in &class.bases {
                if let Ex::Inst(class, args) = base {
                    let generic = matches!(&**class, Ex::Name(n) if matches!(&**n, "Generic" | "Protocol"))
                        || matches!(&**class, Ex::Import(_, Some(n)) if matches!(&**n, "Generic" | "Protocol"));
                    if generic || !generic_only {
                        for arg in args.iter() {
                            collect_vars(&self.eval(id.unit, arg), &mut out);
                        }
                    }
                }
            }
            if !out.is_empty() {
                break;
            }
        }
        out
    }

    /// `Manager[Book]` of `Manager(Generic[M, Q])`, with `Q = TypeVar("Q", default=QuerySet[M])`.
    fn default_args(&self, class: Id, args: &mut Vec<Ty>) {
        let vars = self.vars(class);
        while args.len() < vars.len() {
            let home = &self.p.units[class.unit as usize].exports;
            let default = home.iter().find(|e| e.0 == vars[args.len()]).and_then(|e| match &e.1 {
                Ex::Call(_, given, _) => given.iter().find(|a| a.name.as_deref() == Some("default")),
                _ => None,
            });
            let Some(default) = default else { return };
            let ty = subst(&self.eval(class.unit, &default.value), &vars[..args.len()], args);
            args.push(ty);
        }
    }

    fn line(&self, id: Id) -> Arc<Line> {
        if self.p.units[id.unit as usize].lang == Lang::Ruby {
            return self.rb_line(id);
        }
        if let Some(line) = self.lines.borrow().get(&id) {
            return line.clone();
        }
        if !self.lining.borrow_mut().insert(id) {
            return Arc::default();
        }
        let own: Arc<[Ty]> = self.vars(id).into_iter().map(Ty::Var).collect();
        let mut line = Line {
            classes: vec![(id, own)],
            ..Line::default()
        };
        let given = self.given.take();
        let mut lines: Vec<Vec<(Id, Arc<[Ty]>)>> = Vec::new();
        let mut direct: Vec<(Id, Arc<[Ty]>)> = Vec::new();
        let decl = self.p.class(id);
        let gives = decl.bases.len() - (decl.promised as usize).min(decl.bases.len());
        let mixed = decl.mixed.iter().map(|(_, ex)| (false, ex));
        for (promise, base) in mixed.chain(decl.bases.iter().enumerate().map(|(i, b)| (i >= gives, b))) {
            // Words of the type system, not parents.
            if let Ex::Inst(of, _) = base {
                if matches!(&**of, Ex::Name(n) | Ex::Import(_, Some(n)) | Ex::Member(_, n)
                    if matches!(&**n, "Generic" | "Protocol"))
                {
                    continue;
                }
            }
            let base = match self.eval(id.unit, base) {
                Ty::Class(b) => Ty::Obj(b, Arc::new([])),
                other => self.plain(id.unit, &other).unwrap_or(other),
            };
            match base {
                Ty::Obj(b, args) if b != id => {
                    let above = self.line(b);
                    let names = self.vars(b);
                    let above_args = |their: &Arc<[Ty]>| -> Arc<[Ty]> {
                        their.iter().map(|t| subst(t, &names, &args)).collect()
                    };
                    let mine: Vec<_> =
                        above.classes.iter().map(|(c, their)| (*c, above_args(their))).collect();
                    direct.extend(mine.first().cloned());
                    lines.push(mine);
                    line.outside.extend(above.outside.iter().cloned());
                    line.promised.extend(above.promised.iter().cloned());
                    line.unknown |= above.unknown;
                }
                Ty::Lib(name) | Ty::LibObj(name) if promise => line.promised.push(name),
                Ty::Lib(name) | Ty::LibObj(name) => line.outside.push(name),
                _ => line.unknown = true,
            }
        }
        self.given.replace(given);
        lines.push(direct);
        merge(lines, &mut line.classes, self.rules(id.unit).linear);
        for names in [&mut line.outside, &mut line.promised] {
            let mut seen = HashSet::new();
            names.retain(|n| seen.insert(n.clone()));
        }
        self.lining.borrow_mut().remove(&id);
        let line = Arc::new(line);
        self.lines.borrow_mut().insert(id, line.clone());
        line
    }

    /// `name` on class `id` with type arguments `args`; `of_class` when the class itself is asked.
    fn find(&self, id: Id, args: &[Ty], name: &str, above: Option<Id>, receiver: &Ty) -> Ty {
        let line = self.line(id);
        let vars = self.vars(id);
        // The traits of a class are part of it.
        let skipped = above.map_or(0, |a| {
            let after = 1 + line.classes.iter().position(|(c, _)| *c == a).unwrap_or(0);
            let traits = line.classes[after..].iter();
            after + traits.take_while(|(c, _)| self.p.class(*c).op == Op::Trait).count()
        });
        for (class, their) in line.classes.iter().skip(skipped) {
            let bind = |ty: Ty| {
                let names = self.vars(*class);
                let ty = subst(&ty, &names, their);
                subst(&ty, &vars, args)
            };
            if let Some(ids) = self.p.methods.get(class).and_then(|m| m.get(name)) {
                let first = self.p.function(ids[0]);
                if first.flags & flag::ACCESSOR != 0 {
                    let on_class = matches!(receiver, Ty::Class(c) if line.classes[0].0 == id && self.line(*c).classes.iter().any(|l| l.0 == id));
                    if first.decorators.is_empty() && on_class {
                        return Ty::Unknown(Why::Expression);
                    }
                    let mut ty = bind(self.returned_on(ids[0], Some(receiver)));
                    let mut free = Vec::new();
                    collect_vars(&ty, &mut free);
                    if !free.is_empty() {
                        let mut found = vec![None; free.len()];
                        self.unify_this(ids[0], receiver, &free, &mut found);
                        for (name, value) in free.into_iter().zip(found) {
                            if let Some(value) = value {
                                ty = subst(&ty, &[name], &[value]);
                            }
                        }
                    }
                    return with_self(ty, Some(receiver));
                }
                if let Decorated::Value(value @ Ty::Obj(..)) = self.decorated(ids[0]) {
                    if let Some(ty) = self.handed(&value, receiver) {
                        return match ty {
                            Ty::Unknown(_) if !matches!(receiver, Ty::Class(_)) => {
                                with_self(bind(self.returned_on(ids[0], Some(receiver))), Some(receiver))
                            }
                            ty => with_self(bind(ty), Some(receiver)),
                        };
                    }
                }
                return Ty::Fn(ids.clone().into(), Some(Arc::new(receiver.clone())));
            }
            let decl = self.p.class(*class);
            if let Some(f) = decl.fields.iter().position(|(n, _)| **n == *name) {
                // `objects: ClassVar[Manager[Self]]`: the class that is asked, not the manager.
                let ty = with_self(bind(self.field(*class, f as u32)), Some(receiver));
                return match self.handed(&ty, receiver).unwrap_or(ty) {
                    // `use T { save as _save; }`
                    Ty::Fn(ids, Some(_)) if !decl.mixed.is_empty() && !name.starts_with('$') => {
                        Ty::Fn(ids, Some(Arc::new(receiver.clone())))
                    }
                    other => other,
                };
            }
            if decl.op == Op::Alias && decl.fields.first().is_some_and(|f| &*f.0 == "=") {
                let named = bind(self.field(*class, 0));
                if !matches!(&named, Ty::Obj(c, _) if c == class) {
                    self.depth.set(self.depth.get() + 1);
                    let found = if self.depth.get() < MAX_DEPTH {
                        self.member(class.unit, &named, name)
                    } else {
                        Ty::Unknown(Why::Deep)
                    };
                    self.depth.set(self.depth.get() - 1);
                    return found;
                }
            }
            let nested = format!("{}.{name}", decl.path);
            let unit = &self.p.units[class.unit as usize];
            if let Some(c) = unit
                .classes
                .iter()
                .position(|c| c.outer == Some(class.item) && *c.path == *nested)
            {
                return Ty::Class(Id {
                    unit: class.unit,
                    item: c as u32,
                });
            }
        }
        if line.outside.is_empty()
            && !line.unknown
            && self.p.units[id.unit as usize].lang == Lang::Python
        {
            // Every class inherits from `object`.
            if let Some(Ty::Class(object)) = self.export("builtins", "object") {
                if let Some(ids) = self.p.methods.get(&object).and_then(|m| m.get(name)) {
                    return Ty::Fn(ids.clone().into(), Some(Arc::new(receiver.clone())));
                }
            }
        }
        if self.rules(id.unit).folds && !name.starts_with('$') {
            for (class, _) in line.classes.iter().skip(skipped) {
                let mut methods = self.p.methods.get(class).into_iter().flat_map(HashMap::keys);
                if let Some(real) = methods.find(|n| n.eq_ignore_ascii_case(name) && ***n != *name) {
                    return self.find(id, args, real, above, receiver);
                }
            }
        }
        if self.p.class(id).op == Op::Trait {
            // In a trait, `$this` is an object of a class that uses it.
            let users = self.p.using(id);
            let mut found: Vec<Ty> = Vec::new();
            for user in users.iter().take(64) {
                let of = match receiver {
                    Ty::Class(_) => Ty::Class(*user),
                    _ => Ty::Obj(*user, Arc::new([])),
                };
                let ty = match self.find(*user, &[], name, None, &of) {
                    // One method for all of them, whoever asks.
                    Ty::Fn(ids, Some(_)) => Ty::Fn(ids, Some(Arc::new(receiver.clone()))),
                    other => other,
                };
                if !found.contains(&ty) {
                    found.push(ty);
                }
            }
            if !found.is_empty() {
                return join(found);
            }
        }
        if line.outside.is_empty() && !line.unknown && !name.starts_with('$') {
            for any in self.rules(id.unit).any_member {
                let of = line.classes.iter().find_map(|(c, _)| self.p.methods.get(c)?.get(*any));
                let right = matches!(receiver, Ty::Class(_)) == any.ends_with("Static");
                if let Some(ids) = of.filter(|_| right) {
                    return Ty::Fn(ids.clone().into(), Some(Arc::new(receiver.clone())));
                }
            }
        }
        let outside = if line.outside.is_empty() { &line.promised } else { &line.outside };
        match outside.as_slice() {
            [one] if !line.unknown => Ty::Lib(format!("{one}.{name}").into()),
            [] if !line.unknown => Ty::Unknown(Why::Member),
            _ => Ty::Unknown(Why::Mixed),
        }
    }

    fn field(&self, class: Id, f: u32) -> Ty {
        let key = (class, f);
        if let Some(found) = self.fields.borrow().get(&key) {
            return match found {
                Some((ty, guess)) => {
                    self.guess.set(self.guess.get() | guess);
                    ty.clone()
                }
                None => self.cut(),
            };
        }
        self.fields.borrow_mut().insert(key, None);
        let before = self.guess.replace(false);
        let given = self.given.take();
        let mut ty = self.eval(class.unit, &self.p.class(class).fields[f as usize].1);
        self.given.replace(given);
        // `self.x = None` first, a real value later.
        if let Ty::Or(parts) = &ty {
            let known: Vec<Ty> = parts
                .iter()
                .filter(|t| !matches!(t, Ty::Unknown(Why::Deep)))
                .cloned()
                .collect();
            ty = join(known);
        }
        self.fields
            .borrow_mut()
            .insert(key, Some((ty.clone(), self.guess.get())));
        self.guess.set(before | self.guess.get());
        ty
    }

    fn metaclass(&self, id: Id) -> bool {
        self.rules(id.unit).lang == Lang::Python
            && self.line(id).classes.iter().any(|(c, _)| {
                &*self.p.class(*c).name == "type" && self.p.units[c.unit as usize].library
            })
    }

    /// The object a class is: an instance of its metaclass, when it has one.
    fn above(&self, id: Id) -> Option<Ty> {
        self.line(id).classes.iter().find_map(|(c, _)| {
            let meta = self.p.class(*c).meta.as_ref()?;
            let meta = self.class_of(&self.eval(c.unit, meta)).filter(|m| *m != id)?;
            Some(Ty::Obj(meta, Arc::new([])))
        })
    }

    /// What the classes below `id` give for `name`, the highest that have it only,
    /// and whether some other might have it too.
    fn heirs(&self, id: Id, name: &str, above: Option<Id>, of_class: bool, most: usize) -> (Vec<Ty>, bool) {
        let mut todo = self.p.children.get(&id).cloned().unwrap_or_default();
        let (mut met, mut found, mut unsure) = (HashSet::new(), Vec::new(), false);
        while let Some(class) = todo.pop() {
            if !met.insert(class) || met.len() > most {
                continue;
            }
            let line = self.line(class);
            let from = above.and_then(|a| line.classes.iter().position(|(c, _)| *c == a));
            let has = line.classes.iter().skip(from.map_or(0, |at| at + 1)).any(|(c, _)| {
                self.p.methods.get(c).is_some_and(|m| m.contains_key(name))
                    || self.p.class(*c).fields.iter().any(|(n, _)| **n == *name)
            });
            if has {
                // Its children inherit it, or say otherwise only by overriding.
                let this = if of_class { Ty::Class(class) } else { Ty::Obj(class, Arc::new([])) };
                found.push(self.find(class, &[], name, above, &this));
            } else {
                unsure |= line.unknown || !line.outside.is_empty() || !line.promised.is_empty();
                todo.extend(self.p.children.get(&class).into_iter().flatten());
            }
        }
        (found, unsure)
    }

    /// A member that `id` only counts on: any of those its heirs have.
    fn below(&self, id: Id, name: &str, above: Option<Id>) -> Option<Ty> {
        let mut found = self.heirs(id, name, above, false, 40).0;
        found.retain(|ty| !matches!(ty, Ty::Unknown(_)));
        if found.is_empty() {
            return None;
        }
        for ty in &mut found {
            if let Ty::Fn(_, this) = ty {
                *this = Some(Arc::new(Ty::Obj(id, Arc::new([]))));
            }
        }
        self.guess.set(true);
        Some(join(found))
    }

    /// What a descriptor held by a class gives when it is read from `receiver`.
    fn handed(&self, held: &Ty, receiver: &Ty) -> Option<Ty> {
        let Ty::Obj(class, args) = held else { return None };
        if self.p.units[class.unit as usize].lang != Lang::Python {
            return None;
        }
        let has = self.line(*class).classes.iter().any(|(c, _)| {
            self.p.methods.get(c).is_some_and(|m| m.contains_key("__get__"))
        });
        if !has {
            return None;
        }
        let Ty::Fn(ids, me) = self.find(*class, args, "__get__", None, held) else {
            return None;
        };
        let of_class = matches!(receiver, Ty::Class(_));
        // One signature takes `None` for the instance: the class itself was asked.
        let wants_none = |id: &Id| {
            let first = self.p.function(*id).params.get(1).and_then(|p| p.ty.as_ref());
            matches!(first, Some(Ex::Lit(Op::Null)))
        };
        let id = *ids.iter().find(|id| wants_none(id) == of_class).unwrap_or(&ids[0]);
        let ty = self.result(id, me.as_deref(), &[None, Some(receiver.clone())]);
        Some(with_self(ty, Some(held)))
    }

    /// A member that the class of `of` does not declare: given by `__getattr__`, or by
    /// the classes that mix it in.
    fn computed(&self, u: u32, id: Id, args: &[Ty], name: &str, of: &Ty) -> Ty {
        if !(name.starts_with("__") && name.ends_with("__")) {
            if let f @ Ty::Fn(..) = self.find(id, args, "__getattr__", None, of) {
                return self.called(u, &f, &[], false);
            }
        }
        self.below(id, name, None).unwrap_or(Ty::Unknown(Why::Member))
    }

    fn member(&self, u: u32, of: &Ty, name: &str) -> Ty {
        if name == "__class__" && self.rules(u).lang == Lang::Python {
            return match of {
                Ty::Obj(id, _) => Ty::Class(*id),
                Ty::Var(name) => Ty::VarClass(name.clone()),
                Ty::LibObj(name) => Ty::Lib(name.clone()),
                Ty::Seq(..) | Ty::Tuple(_) => match self.plain(u, of) {
                    Some(Ty::Obj(id, _)) => Ty::Class(id),
                    _ => Ty::Unknown(Why::Expression),
                },
                Ty::Or(parts) => join(
                    parts.iter().filter(|t| **t != Ty::Null).map(|t| self.member(u, t, name)).collect(),
                ),
                Ty::Unknown(why) => Ty::Unknown(*why),
                _ => Ty::Unknown(Why::Expression),
            };
        }
        if name == "class" && self.rules(u).sigil {
            // `Foo::class`, `$x::class`: the class as a value.
            return match of {
                Ty::Obj(id, _) => Ty::Class(*id),
                Ty::LibObj(n) => Ty::Lib(n.clone()),
                other => other.clone(),
            };
        }
        let found = self.own_member(u, of, name);
        if matches!(found, Ty::Lib(_)) && name.starts_with('$') {
            // The class of what the field holds is written in the library.
            return Ty::Unknown(Why::LibraryResult);
        }
        if self.rules(u).narrows && (lacks(&found) || self.catches(&found, name)) {
            return self.lower(of, name).unwrap_or(found);
        }
        found
    }

    /// `__call`, which takes the names that no method has.
    fn catches(&self, ty: &Ty, name: &str) -> bool {
        let Ty::Fn(ids, _) = ty else { return false };
        let found = self.p.function(ids[0]);
        *found.name != *name && self.rules(ids[0].unit).any_member.contains(&&*found.name)
    }

    /// The declared class lacks the member and one class below it has it: the
    /// writer knew that the object is one of those.
    fn lower(&self, of: &Ty, name: &str) -> Option<Ty> {
        let mut found: Vec<(Id, Ty)> = Vec::new();
        let parts = if let Ty::Or(parts) = of { &parts[..] } else { std::slice::from_ref(of) };
        for part in parts {
            let (Ty::Obj(id, _) | Ty::Class(id)) = part else { continue };
            let (heirs, unsure) = self.heirs(*id, name, None, matches!(part, Ty::Class(_)), 2000);
            if unsure {
                return None;
            }
            for ty in heirs {
                let Ty::Fn(ids, _) = &ty else { return None };
                let owner = *self.p.owners.get(&ids[0])?;
                if !found.iter().any(|(o, _)| *o == owner) {
                    found.push((owner, ty));
                }
            }
        }
        // A method and those that override it are one.
        let owners: Vec<Id> = found.iter().map(|f| f.0).collect();
        found.retain(|(o, _)| !self.line(*o).classes.iter().skip(1).any(|(c, _)| owners.contains(c)));
        if found.len() != 1 {
            return None;
        }
        self.guess.set(true);
        found.pop().map(|f| f.1)
    }

    fn own_member(&self, u: u32, of: &Ty, name: &str) -> Ty {
        match of {
            Ty::Raw(id) => self.member(u, &Ty::Fn(Arc::new([*id]), None), name),
            Ty::Fn(ids, _) if !matches!(self.decorated(ids[0]), Decorated::Same) => {
                match self.decorated(ids[0]) {
                    Decorated::Value(value @ (Ty::Obj(..) | Ty::LibObj(_))) => self.member(u, &value, name),
                    _ => Ty::Unknown(Why::Value),
                }
            }
            Ty::Partial(_) => match self.export("functools", "partial") {
                Some(Ty::Class(id)) => self.member(u, &Ty::Obj(id, Arc::new([])), name),
                _ => Ty::Lib(format!("functools.partial.{name}").into()),
            },
            Ty::Obj(id, args) => match self.find(*id, args, name, None, of) {
                Ty::Unknown(Why::Member) if self.rules(id.unit).lang == Lang::Python => {
                    self.computed(u, *id, args, name, of)
                }
                found => found,
            },
            Ty::Class(id) => match self.find(*id, &[], name, None, of) {
                Ty::Unknown(why @ (Why::Member | Why::Mixed))
                    if self.rules(id.unit).lang == Lang::Python =>
                {
                    match self.above(*id) {
                        // The class is the `self` of its metaclass.
                        Some(Ty::Obj(meta, _)) => match self.find(meta, &[], name, None, of) {
                            Ty::Unknown(Why::Member) => self.computed(u, meta, &[], name, of),
                            found => found,
                        },
                        Some(meta) => self.member(u, &meta, name),
                        None => self.below(*id, name, None).unwrap_or(Ty::Unknown(why)),
                    }
                }
                found => found,
            },
            Ty::Super(id, above) => match self.find(*id, &[], name, Some(*above), of) {
                // `super()` in a mixin: what comes next depends on who mixes it in.
                Ty::Unknown(Why::Member) => {
                    self.below(*id, name, Some(*above)).unwrap_or(Ty::Unknown(Why::Member))
                }
                found => found,
            },
            Ty::Module(m) => match self.export(m, name) {
                Some(ty) => ty,
                None if !self.p.modules.contains_key(m) && self.rules(u).lang == Lang::Go => {
                    Ty::Lib(format!("{m}.{name}").into())
                }
                None if self.rules(u).open_modules => Ty::Lib(format!("{m}.{name}").into()),
                // A folder of scripts, `redis/`, next to the library.
                None if self.rules(u).lang == Lang::Python && !self.p.modules.contains_key(m) => Ty::Lib(format!("{m}.{name}").into()),
                None => Ty::Unknown(Why::Name),
            },
            Ty::LibObj(n) if scalar(n) => Ty::Unknown(Why::Member),
            // A variable of a package: its name is not that of its type.
            Ty::Lib(n) if self.rules(u).lang == Lang::Go => match self.held(n) {
                Ty::Lib(_) => Ty::Unknown(Why::LibraryResult),
                held => self.member(u, &held, name),
            },
            // `Token.attrs.get`: a method of whatever the attribute holds.
            Ty::Lib(n) if self.rules(u).lang == Lang::Python && attribute(n) => {
                Ty::Path(format!("{n}.{name}").into())
            }
            Ty::Path(n) => Ty::Path(format!("{n}.{name}").into()),
            Ty::Lib(n) | Ty::LibObj(n) => Ty::Lib(format!("{n}.{name}").into()),
            Ty::Seq(op, args) => {
                let which = match op {
                    Op::MapOf => 6,
                    Op::SetOf => 7,
                    Op::Generator => 8,
                    _ => 5,
                };
                match self.native(u, which) {
                    Ty::Obj(id, _) => self.find(id, args, name, None, &Ty::Obj(id, args.clone())),
                    other => self.member(u, &other, name),
                }
            }
            Ty::Tuple(_) => {
                if self.p.units[u as usize].lang == Lang::Python {
                    match self.export("builtins", "tuple") {
                        Some(Ty::Class(id)) => {
                            return self.find(id, &[], name, None, &Ty::Obj(id, Arc::new([])))
                        }
                        _ => return Ty::Lib(format!("builtins.tuple.{name}").into()),
                    }
                }
                self.member(u, &Ty::Seq(Op::ListOf, Arc::new([])), name)
            }
            Ty::Or(parts) => {
                let real: Vec<&Ty> = parts.iter().filter(|t| **t != Ty::Null).collect();
                let mut found: Vec<Ty> = real.into_iter().map(|t| self.own_member(u, t, name)).collect();
                if self.rules(u).sigil && !found.iter().all(lacks) {
                    // A value without the member is not there: the call would fail.
                    found.retain(|t| !lacks(t));
                    if !found.iter().all(|t| self.catches(t, name)) {
                        found.retain(|t| !self.catches(t, name));
                    }
                }
                join(found)
            }
            Ty::Fn(..) | Ty::Callable(..) => match self.native(u, 9) {
                Ty::Obj(id, args) => self.find(id, &args, name, None, of),
                other => self.member(u, &other, name),
            },
            Ty::Var(_) => match self.under(of) {
                Ty::Var(_) => Ty::Unknown(Why::Parameter),
                bound => self.member(u, &bound, name),
            },
            Ty::VarClass(_) => Ty::Unknown(Why::Parameter),
            Ty::Null => Ty::Unknown(Why::Expression),
            Ty::Unknown(why) => Ty::Unknown(*why),
        }
    }

    /// The type behind a named one, or what bounds a type parameter.
    fn under(&self, ty: &Ty) -> Ty {
        let mut ty = ty.clone();
        for _ in 0..8 {
            ty = match &ty {
                Ty::Obj(id, args) => {
                    let class = self.p.class(*id);
                    if class.op != Op::Alias || class.fields.first().is_none_or(|f| &*f.0 != "=") {
                        break;
                    }
                    let named = subst(&self.field(*id, 0), &self.vars(*id), args);
                    if named == ty {
                        break;
                    }
                    named
                }
                Ty::Lib(name) => match self.held(name) {
                    Ty::Lib(_) => break,
                    held => held,
                },
                Ty::Var(name) => match self.p.bounds.get(name) {
                    Some((u, b)) => {
                        match self.eval(*u, &self.p.units[*u as usize].bounds[*b as usize].ex) {
                            Ty::Unknown(_) => break,
                            bound => bound,
                        }
                    }
                    None => break,
                },
                _ => break,
            };
        }
        ty
    }

    // Functions.

    /// `ty` is what the body or the signature of `id` says.
    fn settled(&self, id: Id, ty: Ty) -> Ty {
        if self.rules(id.unit).inherits_types && vague(&ty) {
            if let Some(above) = self.overridden(id).map(|m| self.returned(m)).filter(|t| !vague(t)) {
                return above;
            }
        }
        if self.p.function(id).annotated {
            ty
        } else {
            without_deep(ty)
        }
    }

    fn returned(&self, id: Id) -> Ty {
        self.cached(&self.returns, id, || {
            let decl = self.p.function(id);
            let ty = self.eval(id.unit, &decl.ret);
            self.settled(id, ty)
        })
    }

    /// What method `id` returns on `receiver`, which may be of a class below its own.
    fn returned_on(&self, id: Id, receiver: Option<&Ty>) -> Ty {
        let class = receiver.and_then(|r| self.class_of(r));
        let (Some(class), Some(owner)) = (class, self.p.owners.get(&id)) else {
            return self.returned(id);
        };
        let decl = self.p.function(id);
        if class == *owner || !decl.from_this {
            return self.returned(id);
        }
        let this = match decl.receiver {
            Receiver::Object => Ty::Obj(class, self.vars(class).into_iter().map(Ty::Var).collect()),
            _ => Ty::Class(class),
        };
        self.once((id, class), id, vec![((id, THIS), this)])
    }

    /// The value of the `return`s of `body` with `given`, computed once for `key`.
    fn once(&self, key: (Id, Id), body: Id, given: Vec<((Id, u16), Ty)>) -> Ty {
        if let Some(found) = self.on.borrow().get(&key) {
            return match found {
                Some((ty, guess)) => {
                    self.guess.set(self.guess.get() | guess);
                    ty.clone()
                }
                None => Ty::Unknown(Why::Deep),
            };
        }
        self.on.borrow_mut().insert(key, None);
        let before = self.guess.replace(false);
        let calls = self.calls.replace(0);
        let given = self.given.replace(given);
        let ty = self.body(body);
        self.given.replace(given);
        self.calls.set(calls);
        self.on.borrow_mut().insert(key, Some((ty.clone(), self.guess.get())));
        self.guess.set(before | self.guess.get());
        ty
    }

    /// The value of the `return`s of `id`, whose parameters hold what `given` says.
    fn body(&self, id: Id) -> Ty {
        self.calls.set(self.calls.get() + 1);
        let ty = self.eval(id.unit, &self.p.function(id).ret);
        self.calls.set(self.calls.get() - 1);
        self.settled(id, ty)
    }

    /// What a call to `id` gives. `args` has one entry per parameter, receiver included.
    fn result(&self, id: Id, receiver: Option<&Ty>, args: &[Option<Ty>]) -> Ty {
        let decl = self.p.function(id);
        let known = |t: &Option<Ty>| t.as_ref().is_some_and(|t| !matches!(t, Ty::Unknown(_)));
        if !decl.from_params || self.calls.get() >= MAX_CALLS || !args.iter().any(known) {
            return self.returned_on(id, receiver);
        }
        let mut given = Vec::new();
        if let (Some(receiver), Receiver::Object | Receiver::Class) = (receiver, decl.receiver) {
            if let Some(class) = self.class_of(receiver) {
                let this = match decl.receiver {
                    Receiver::Object => Ty::Obj(class, Arc::new([])),
                    _ => Ty::Class(class),
                };
                given.push(((id, THIS), this));
            }
        }
        for (i, param) in decl.params.iter().enumerate() {
            if param.ty.is_some() || param.variadic {
                continue;
            }
            match args.get(i).cloned().flatten() {
                Some(ty) if !matches!(ty, Ty::Unknown(_)) => given.push(((id, i as u16), ty)),
                Some(_) => {}
                // Not passed: the default, when it is the end of the story.
                None => {
                    if let Some(default) = &param.default {
                        given.push(((id, i as u16), self.eval(id.unit, default)));
                    }
                }
            }
        }
        let before = self.given.replace(given);
        let ty = self.body(id);
        self.given.replace(before);
        ty
    }

    /// The argument each parameter receives; the receiver is left out.
    fn passed(&self, u: u32, id: Id, args: &[Arg], bound: bool) -> Vec<Option<Ty>> {
        let decl = self.p.function(id);
        let mut out = vec![None; decl.params.len()];
        if decl.from_params {
            let shift = self.shift(id, bound);
            for (i, arg) in args.iter().enumerate() {
                if let Some(at) = slot(decl, shift, i, arg) {
                    out[at] = Some(self.eval(u, &arg.value));
                }
            }
        }
        out
    }

    fn decorated(&self, id: Id) -> Decorated {
        let decl = self.p.function(id);
        if decl.decorators.is_empty() {
            return Decorated::Same;
        }
        if let Some(found) = self.decorated.borrow().get(&id) {
            return found.clone().unwrap_or(Decorated::Same);
        }
        self.decorated.borrow_mut().insert(id, None);
        let given = self.given.take();
        let guess = self.guess.get();
        let mut out = Decorated::Same;
        for decorator in &decl.decorators {
            let by = self.eval(id.unit, decorator);
            let value = match &out {
                Decorated::Value(value) => value.clone(),
                _ => Ty::Fn(Arc::new([id]), None),
            };
            match self.applied(id, &by, &value) {
                Decorated::Same => {}
                other => out = other,
            }
        }
        self.guess.set(guess);
        self.given.replace(given);
        self.decorated.borrow_mut().insert(id, Some(out.clone()));
        out
    }

    fn applied(&self, id: Id, by: &Ty, value: &Ty) -> Decorated {
        let object = |ty: Ty| match ty {
            Ty::Obj(..) | Ty::LibObj(_) => Decorated::Value(ty),
            Ty::Callable(_, ref ret) if !matches!(**ret, Ty::Unknown(_) | Ty::Var(_)) => {
                Decorated::Value(ty)
            }
            _ => Decorated::Same,
        };
        match by {
            // The class of the object is what matters; most take the function's result as `T`.
            Ty::Class(class) => {
                let vars = self.vars(*class);
                let args = match vars.len() {
                    1 => vec![self.returned(id)].into(),
                    _ => Arc::new([]) as Arc<[Ty]>,
                };
                Decorated::Value(Ty::Obj(*class, args))
            }
            Ty::Fn(ids, receiver) => {
                let by = ids[0];
                let decl = self.p.function(by);
                let first = usize::from(receiver.is_some() && decl.receiver != Receiver::None);
                if decl.annotated {
                    let ret = self.returned(by);
                    let mut free = Vec::new();
                    collect_vars(&ret, &mut free);
                    let mut found = vec![None; free.len()];
                    if let Some(want) = decl.params.get(first).and_then(|p| p.ty.as_ref()) {
                        self.unify(by.unit, &self.eval(by.unit, want), value, &free, &mut found);
                    }
                    let found: Vec<Ty> =
                        found.into_iter().map(|t| t.unwrap_or(Ty::Unknown(Why::Parameter))).collect();
                    return object(subst(&ret, &free, &found));
                }
                let mut args = vec![None; first];
                args.push(Some(value.clone()));
                match self.result(by, receiver.as_deref(), &args) {
                    Ty::Fn(inner, None) if inner[0] != id => {
                        let closure = self.p.function(inner[0]);
                        if inner[0].unit == by.unit && closure.outer == Some(by.item) {
                            Decorated::Inner(inner[0], by)
                        } else {
                            Decorated::Same
                        }
                    }
                    ty => object(ty),
                }
            }
            _ => Decorated::Same,
        }
    }

    /// Calling a decorated function: what the closure put in its place returns.
    fn through(&self, id: Id, inner: Id, by: Id, receiver: Option<&Ty>) -> Ty {
        let taken = self.p.function(by);
        let at = u16::from(taken.receiver != Receiver::None);
        let mut given = vec![((by, at), Ty::Raw(id))];
        let mut on = inner;
        if let Some(class) = receiver.and_then(|r| self.class_of(r)) {
            on = class;
            let this = match self.p.function(id).receiver {
                Receiver::Object => Ty::Obj(class, Arc::new([])),
                _ => Ty::Class(class),
            };
            given.push(((inner, 0), this));
        }
        self.once((id, on), inner, given)
    }

    /// The method that method `id` overrides.
    fn overridden(&self, id: Id) -> Option<Id> {
        let name = &self.p.function(id).name;
        let line = self.line(*self.p.owners.get(&id)?);
        let mut above = line.classes.iter().skip(1);
        above.find_map(|(c, _)| self.p.methods.get(c)?.get(name)?.first().copied())
    }

    /// Position in `args` of parameter `i`, the receiver being passed apart.
    fn shift(&self, id: Id, bound: bool) -> usize {
        let decl = self.p.function(id);
        // A method of a Go interface does not write its receiver.
        let written = self.rules(id.unit).lang != Lang::Go || !matches!(decl.owner, Owner::Class(_));
        usize::from(
            bound && written && decl.receiver != Receiver::None && self.rules(id.unit).self_param,
        )
    }

    fn pick(&self, u: u32, ids: &[Id], args: &[Arg], bound: bool) -> Id {
        if ids.len() > 1 && self.rules(u).lang == Lang::Python {
            return self.fitting(u, ids, args, bound);
        }
        if ids.len() > 1 && !args.iter().any(|a| a.name.is_some()) {
            for id in ids {
                let decl = self.p.function(*id);
                let shift = self.shift(*id, bound);
                let params = decl.params.get(shift..).unwrap_or(&[]);
                let most = if params.iter().any(|p| p.variadic && !p.keywords) {
                    usize::MAX
                } else {
                    params.iter().filter(|p| !p.named && !p.keywords).count()
                };
                let least = params
                    .iter()
                    .filter(|p| p.default.is_none() && !p.variadic)
                    .count();
                if (least..=most).contains(&args.len()) {
                    return *id;
                }
            }
        }
        ids[0]
    }

    /// The first signature that takes these arguments.
    fn fitting(&self, u: u32, ids: &[Id], args: &[Arg], bound: bool) -> Id {
        let spread = args.iter().any(|a| a.name.as_deref() == Some("*"));
        // Which signature applies rarely rests on a guess, even when an argument does.
        let guess = self.guess.get();
        let have: Vec<Ty> = args.iter().map(|a| self.eval(u, &a.value)).collect();
        let arity = |id: &Id| {
            let decl = self.p.function(*id);
            let shift = self.shift(*id, bound);
            let slots: Vec<_> =
                args.iter().enumerate().map(|(i, a)| slot(decl, shift, i, a)).collect();
            let filled = |(at, p): (usize, &ParamDecl)| {
                at < shift || p.default.is_some() || p.variadic || slots.contains(&Some(at))
            };
            let known = |(s, a): (&Option<usize>, &Arg)| {
                s.is_some()
                    || a.name.as_deref().is_some_and(|n| n != "*")
                        && decl.params.iter().any(|p| p.keywords)
            };
            spread
                || slots.iter().zip(args).all(known) && decl.params.iter().enumerate().all(filled)
        };
        let types = |id: &Id| {
            let decl = self.p.function(*id);
            let shift = self.shift(*id, bound);
            args.iter().zip(&have).enumerate().all(|(i, (arg, have))| {
                let Some(want) = slot(decl, shift, i, arg)
                    .filter(|_| arg.name.as_deref() != Some("*"))
                    .and_then(|at| decl.params[at].ty.as_ref())
                else {
                    return true;
                };
                match (self.literals(id.unit, want, 0), &arg.value) {
                    (Some(values), Ex::Exact(_, value)) => values.contains(value),
                    (Some(_), _) => matches!(have, Ty::Unknown(_)),
                    _ => !self.refuses(id.unit, &self.eval(id.unit, want), have, 0),
                }
            })
        };
        let able: Vec<Id> = ids.iter().copied().filter(arity).collect();
        let first = able.first().unwrap_or(&ids[0]);
        let found = *able.iter().find(|id| types(id)).unwrap_or(first);
        self.guess.set(guess);
        found
    }

    /// The values of a type made of literals only, through its aliases.
    fn literals(&self, u: u32, ex: &Ex, depth: u32) -> Option<Vec<Name>> {
        if depth > 6 {
            return None;
        }
        match ex {
            Ex::OneOf(_, values) => Some(values.to_vec()),
            Ex::Or(parts) => {
                let mut out = Vec::new();
                for part in parts.iter() {
                    out.extend(self.literals(u, part, depth + 1)?);
                }
                Some(out)
            }
            Ex::Inst(of, args) if args.is_empty() => {
                let module = self.p.units[u as usize].module.clone();
                let (module, name) = match &**of {
                    Ex::Name(name) => (module, name),
                    Ex::Import(module, Some(name)) => (self.module(u, module)?, name),
                    _ => return None,
                };
                let at = *self.p.globals.get(format!("{module}.{name}").as_str())?.first()?;
                let ex = &self.p.units[at.unit as usize].exports[at.item as usize].1;
                match ex {
                    Ex::OneOf(..) | Ex::Or(_) | Ex::Inst(..) | Ex::Import(_, Some(_)) => {
                        let ex = match ex {
                            Ex::Import(..) => &Ex::Inst(ex.clone().into(), Arc::new([])),
                            other => other,
                        };
                        self.literals(at.unit, ex, depth + 1)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Is a value of type `have` surely not a `want`?
    fn refuses(&self, u: u32, want: &Ty, have: &Ty, depth: u32) -> bool {
        if depth > 4 {
            return false;
        }
        let deeper = |want: &Ty, have: &Ty| self.refuses(u, want, have, depth + 1);
        match (want, have) {
            (Ty::Unknown(_) | Ty::Var(_) | Ty::Lib(_) | Ty::LibObj(_) | Ty::Path(_), _) => false,
            (_, Ty::Unknown(_) | Ty::Var(_) | Ty::VarClass(_) | Ty::Lib(_) | Ty::LibObj(_) | Ty::Path(_)) => false,
            (Ty::Or(parts), have) => parts.iter().all(|w| deeper(w, have)),
            (want, Ty::Or(parts)) => parts.iter().all(|h| deeper(want, h)),
            (Ty::Null, have) => *have != Ty::Null,
            (Ty::Obj(c, _), Ty::Null) => &*self.p.class(*c).name != "object",
            (_, Ty::Null) => true,
            (Ty::Tuple(_), Ty::Tuple(_)) => false,
            (Ty::Tuple(_), Ty::Obj(..) | Ty::Seq(..)) => match self.plain(u, want) {
                Some(want) => deeper(&want, have),
                None => false,
            },
            (Ty::Seq(a, x), Ty::Seq(b, y)) => {
                a != b || x.iter().zip(y.iter()).any(|(x, y)| deeper(x, y))
            }
            (Ty::Seq(Op::ListOf, _), Ty::Tuple(_)) => false,
            (Ty::Seq(..), Ty::Obj(..) | Ty::Tuple(_)) => match self.plain(u, want) {
                Some(want) => deeper(&want, have),
                None => false,
            },
            (Ty::Obj(..), Ty::Seq(..) | Ty::Tuple(_)) => match self.plain(u, have) {
                Some(have) => deeper(want, &have),
                None => false,
            },
            (Ty::Obj(c, x), Ty::Obj(d, y)) => {
                if c == d {
                    return x.iter().zip(y.iter()).any(|(x, y)| deeper(x, y));
                }
                let line = self.line(*d);
                if let Some((_, their)) = line.classes.iter().find(|(k, _)| k == c) {
                    let vars = self.vars(*d);
                    return x.iter().zip(their.iter()).any(|(x, t)| deeper(x, &subst(t, &vars, y)));
                }
                let (a, b) = (&*self.p.class(*c).name, &*self.p.class(*d).name);
                let number = matches!(
                    (a, b),
                    ("float" | "complex", "int" | "bool") | ("complex", "float")
                );
                if line.unknown || !line.outside.is_empty() || number || a == "object" {
                    return false;
                }
                let protocol = self.p.class(*c).bases.iter().any(|b| {
                    let b = if let Ex::Inst(b, _) = b { b } else { b };
                    matches!(b, Ex::Name(n) | Ex::Import(_, Some(n)) if &**n == "Protocol")
                });
                // A protocol asks for methods, not for a parent.
                !protocol
                    || self.p.methods.get(c).is_some_and(|m| {
                        m.keys().any(|name| {
                            !line.classes.iter().any(|(k, _)| {
                                self.p.methods.get(k).is_some_and(|m| m.contains_key(name))
                            })
                        })
                    })
            }
            (Ty::Class(c), Ty::Class(d)) => {
                let line = self.line(*d);
                !line.unknown && line.outside.is_empty() && !line.classes.iter().any(|(k, _)| k == c)
            }
            (Ty::Class(_) | Ty::VarClass(_), Ty::Obj(..) | Ty::Seq(..) | Ty::Tuple(_)) => true,
            (Ty::Callable(..), Ty::Obj(d, a)) => {
                !matches!(self.find(*d, a, self.rules(d.unit).invoke, None, have), Ty::Fn(..))
            }
            (Ty::Callable(..), Ty::Seq(..) | Ty::Tuple(_)) => true,
            (Ty::Seq(..) | Ty::Tuple(_), Ty::Fn(..) | Ty::Class(_) | Ty::Callable(..)) => true,
            (Ty::Obj(c, _), Ty::Fn(..) | Ty::Class(_)) => {
                matches!(&*self.p.class(*c).name, "str" | "int" | "float" | "bytes" | "bool")
            }
            _ => false,
        }
    }

    fn called(&self, u: u32, callee: &Ty, args: &[Arg], new: bool) -> Ty {
        match callee {
            Ty::Class(id) => {
                if let ([_, bases, _], true) = (args, self.metaclass(*id)) {
                    return match self.eval(u, &bases.value) {
                        Ty::Tuple(parts) if !parts.is_empty() => match &parts[0] {
                            class @ (Ty::Class(_) | Ty::Lib(_)) => class.clone(),
                            _ => Ty::Unknown(Why::Expression),
                        },
                        _ => Ty::Unknown(Why::Expression),
                    };
                }
                if &*self.p.class(*id).name == "partial" {
                    let first = args.first().map(|a| self.eval(u, &a.value));
                    if let Some(first @ (Ty::Fn(..) | Ty::Class(_) | Ty::Partial(_))) = first {
                        return Ty::Partial(first.into());
                    }
                }
                let vars = self.vars(*id);
                let mut bound: Vec<Option<Ty>> = vec![None; vars.len()];
                if !vars.is_empty() {
                    for ctor in self.rules(id.unit).constructors {
                        if let Ty::Fn(ids, _) = self.find(*id, &[], ctor, None, callee) {
                            self.unify_args(
                                u,
                                self.pick(u, &ids, args, true),
                                args,
                                true,
                                &vars,
                                &mut bound,
                            );
                            break;
                        }
                    }
                }
                let args = if bound.iter().all(Option::is_none) {
                    Arc::new([]) as Arc<[Ty]>
                } else {
                    bound
                        .into_iter()
                        .map(|b| b.unwrap_or(Ty::Unknown(Why::Expression)))
                        .collect()
                };
                Ty::Obj(*id, args)
            }
            Ty::Raw(id) => {
                // `method(self, …)`: the receiver comes first.
                let receiver = args.first().map(|a| self.eval(u, &a.value));
                let receiver = receiver.filter(|r| self.class_of(r).is_some());
                let mut passed = self.passed(u, *id, args, false);
                if let Some(first) = passed.first_mut() {
                    *first = None;
                }
                let ty = self.result(*id, receiver.as_ref(), &passed);
                with_self(ty, receiver.as_ref())
            }
            Ty::Fn(ids, receiver) => {
                let bound = receiver.is_some();
                let id = self.pick(u, ids, args, bound);
                let mut ty = match self.decorated(id) {
                    Decorated::Same => match &self.p.function(id).ret {
                        ret @ Ex::Depends(..) => {
                            self.eval(id.unit, self.chosen(u, id, ret, args, bound))
                        }
                        _ => {
                            let passed = self.passed(u, id, args, bound);
                            self.result(id, receiver.as_deref(), &passed)
                        }
                    },
                    Decorated::Inner(inner, by) => self.through(id, inner, by, receiver.as_deref()),
                    Decorated::Value(value) => self.called(u, &value, args, false),
                };
                if let Some(receiver) = receiver {
                    if let (Ty::Obj(class, args), Some(owner)) =
                        (&**receiver, self.p.owners.get(&id))
                    {
                        let line = self.line(*class);
                        if let Some((_, their)) = line.classes.iter().find(|(c, _)| c == owner) {
                            ty = subst(&ty, &self.vars(*owner), their);
                            ty = subst(&ty, &self.vars(*class), args);
                        }
                    }
                    ty = with_self(ty, Some(receiver));
                    // `return self` gives the class of the receiver, not of the method.
                    if let Some(owner) = self.p.owners.get(&id) {
                        if matches!(&ty, Ty::Obj(c, _) if c == owner)
                            && matches!(self.p.function(id).ret, Ex::This(_))
                        {
                            ty = match &**receiver {
                                Ty::Class(c) | Ty::Super(c, _) => Ty::Obj(*c, Arc::new([])),
                                other => other.clone(),
                            };
                        }
                    }
                }
                let mut free = Vec::new();
                collect_vars(&ty, &mut free);
                if !free.is_empty() {
                    // `S ~[]E`: the parameters depend on each other.
                    for name in &self.p.function(id).vars {
                        if !free.contains(name) {
                            free.push(name.clone());
                        }
                    }
                    let mut found = vec![None; free.len()];
                    if let Some(receiver) = receiver {
                        self.unify_this(id, receiver, &free, &mut found);
                    }
                    self.unify_args(u, id, args, bound, &free, &mut found);
                    let found: Vec<Ty> = found
                        .into_iter()
                        .map(|t| t.unwrap_or(Ty::Unknown(Why::Parameter)))
                        .collect();
                    ty = subst(&ty, &free, &found);
                }
                ty
            }
            Ty::Obj(..) if self.rules(u).fixed_types => match self.under(callee) {
                Ty::Callable(_, ret) => (*ret).clone(),
                Ty::Unknown(why) => Ty::Unknown(why),
                _ => Ty::Unknown(Why::Value),
            },
            Ty::Obj(id, targs) => match self.find(*id, targs, self.rules(id.unit).invoke, None, callee) {
                f @ Ty::Fn(..) => self.called(u, &f, args, false),
                // The layers of torch: what `forward` returns, hooks apart.
                _ if self.held_call(*id).is_some() => {
                    self.guess.set(true);
                    match self.find(*id, targs, "forward", None, callee) {
                        f @ Ty::Fn(..) => self.called(u, &f, args, false),
                        _ => Ty::Unknown(Why::LibraryResult),
                    }
                }
                _ => Ty::Unknown(Why::Value),
            },
            Ty::Callable(_, ret) => (**ret).clone(),
            Ty::Lib(name) if self.rules(u).lang == Lang::Go => self.told(name),
            Ty::Partial(inner) => self.called(u, inner, &[], new),
            Ty::Lib(name) => {
                let last = name.rsplit('.').next().unwrap_or("");
                // By convention a capital starts a class; `new` leaves no doubt.
                if new || last.starts_with(char::is_uppercase) && last.contains(char::is_lowercase)
                {
                    Ty::LibObj(name.clone())
                } else {
                    Ty::Unknown(Why::LibraryResult)
                }
            }
            Ty::LibObj(_) | Ty::Path(_) => Ty::Unknown(Why::LibraryResult),
            Ty::Or(parts) => join(
                parts
                    .iter()
                    .filter(|t| **t != Ty::Null)
                    .map(|t| self.called(u, t, args, new))
                    .collect(),
            ),
            Ty::Unknown(why) => Ty::Unknown(*why),
            _ => Ty::Unknown(Why::Value),
        }
    }

    // Libraries nobody described, Go only: the types their users write.

    /// The type of an undescribed variable or field, or its name.
    fn held(&self, name: &Name) -> Ty {
        let known = self.p.learned.parts.get(&(name.clone(), VALUE));
        known.map_or(Ty::Lib(name.clone()), |ty| self.trusted(ty))
    }

    /// A value given where `lib.T` is asked is a `lib.T`, unless that is an
    /// interface: then it only is something that has its methods.
    fn trusted(&self, ty: &Ty) -> Ty {
        if matches!(ty, Ty::LibObj(name) if !self.p.learned.solid.contains(name)) {
            self.guess.set(true);
        }
        ty.clone()
    }

    /// What a call of the undescribed `name` gives.
    fn told(&self, name: &Name) -> Ty {
        let learned = &self.p.learned;
        let part = |i: u16| learned.parts.get(&(name.clone(), i));
        if let Some(ty) = part(RESULT) {
            return self.trusted(ty);
        }
        // `NewClient` gives the `Client` somebody writes elsewhere.
        let built = name.rsplit_once(".New").map(|(p, n)| format!("{p}.{n}"));
        let built = built.and_then(|b| learned.types.get(b.as_str()));
        let first = part(0).cloned().or(built.map(|b| Ty::LibObj(b.clone())));
        let first = first.map(|ty| self.trusted(&ty));
        let last = (1..6).rev().find(|i| part(*i).is_some());
        match (first, last) {
            (first, Some(last)) => {
                let hole = Ty::Unknown(Why::LibraryResult);
                let rest = (1..=last).map(|i| part(i).cloned().unwrap_or(hole.clone()));
                let first = first.unwrap_or(hole.clone());
                Ty::Tuple(std::iter::once(first).chain(rest).collect())
            }
            (Some(one), None) => one,
            // A conversion.
            (None, None) if learned.types.contains(name) => Ty::LibObj(name.clone()),
            (None, None) => Ty::Unknown(Why::LibraryResult),
        }
    }

    /// Notes `ty` for what `value` asks of an undescribed library.
    fn learn(&self, u: u32, value: &Ex, ty: impl Fn() -> Ty, seen: &mut Seen) {
        if *value == Ex::Unknown {
            if let Ty::LibObj(name) = ty() {
                seen.solid.push(name);
            }
            return;
        }
        let (of, part) = match value {
            Ex::Index(of, Some(i)) if matches!(&**of, Ex::Call(..)) => (&**of, *i),
            Ex::Call(..) => (value, RESULT),
            Ex::Member(..) => (value, VALUE),
            _ => return,
        };
        let asked = match of {
            Ex::Call(callee, ..) => callee,
            _ => value,
        };
        let Ty::Lib(name) = self.eval(u, asked) else {
            return;
        };
        let ty = ty();
        // An interface says what is asked, not what is given.
        let exact = match &ty {
            Ty::LibObj(_) | Ty::Seq(..) | Ty::Callable(..) => true,
            Ty::Obj(id, _) => {
                self.p.class(*id).op != Op::Interface || &*self.p.class(*id).name == "error"
            }
            _ => false,
        };
        let mut vars = Vec::new();
        collect_vars(&ty, &mut vars);
        if exact && vars.is_empty() {
            seen.facts.push(((name, part), ty));
        }
    }

    /// The branch of return type `ret` that the arguments select, as far as they do.
    fn chosen<'a>(&self, u: u32, id: Id, mut ret: &'a Ex, args: &[Arg], bound: bool) -> &'a Ex {
        let params = &self.p.function(id).params;
        while let Ex::Depends(name, when, both) = ret {
            let Some(at) = params.iter().position(|p| p.name == *name) else { break };
            let arg = args.iter().find(|a| a.name.as_ref() == Some(name));
            let arg = arg.or_else(|| args.get(at.checked_sub(self.shift(id, bound))?).filter(|a| a.name.is_none()));
            let ty = match (arg, &params[at].default) {
                (Some(arg), _) => self.eval(u, &arg.value),
                (None, Some(default)) => self.eval(id.unit, default),
                _ => break,
            };
            let Some(yes) = passes(&ty, *when, &|t| *t == self.native(id.unit, 0)) else { break };
            ret = &both[usize::from(!yes)];
        }
        ret
    }

    /// `def all(self: Manager[M])`, `def objects(cls: type[M])`
    fn unify_this(&self, id: Id, receiver: &Ty, vars: &[Name], out: &mut [Option<Ty>]) {
        if self.shift(id, true) == 1 {
            if let Some(ty) = self.p.function(id).params.first().and_then(|p| p.ty.as_ref()) {
                self.unify(id.unit, &self.eval(id.unit, ty), receiver, vars, out);
            }
        }
    }

    fn unify_args(
        &self,
        u: u32,
        id: Id,
        args: &[Arg],
        bound: bool,
        vars: &[Name],
        out: &mut [Option<Ty>],
    ) {
        let decl = self.p.function(id);
        let shift = self.shift(id, bound);
        for (i, arg) in args.iter().enumerate() {
            let param = slot(decl, shift, i, arg).map(|at| &decl.params[at]);
            if let Some(ty) = param.and_then(|p| p.ty.as_ref()) {
                let ty = self.eval(id.unit, ty);
                let mut inside = Vec::new();
                collect_vars(&ty, &mut inside);
                if inside.iter().any(|v| vars.contains(v)) {
                    self.unify(u, &ty, &self.eval(u, &arg.value), vars, out);
                }
            }
        }
    }

    fn unify(&self, u: u32, want: &Ty, have: &Ty, vars: &[Name], out: &mut [Option<Ty>]) {
        if let (Ty::Obj(..) | Ty::Seq(..) | Ty::Callable(..), Ty::Obj(..) | Ty::Seq(..) | Ty::Callable(..)) =
            (want, have)
        {
            let same = matches!((want, have), (Ty::Obj(a, _), Ty::Obj(b, _)) if a == b);
            // A named type and the one it names are the same here.
            let (w, h) = (self.under(want), self.under(have));
            if !same && (w != *want || h != *have) {
                return self.unify(u, &w, &h, vars, out);
            }
        }
        match (want, have) {
            (Ty::Var(name), have) => {
                if let Some(i) = vars.iter().position(|v| v == name) {
                    if out[i].is_none() && !matches!(have, Ty::Unknown(_)) {
                        out[i] = Some(have.clone());
                        match self.under(want) {
                            Ty::Var(_) => {}
                            bound => self.unify(u, &bound, &self.under(have), vars, out),
                        }
                    }
                }
            }
            (Ty::VarClass(name), Ty::Class(id)) => {
                let object = Ty::Obj(*id, Arc::new([]));
                self.unify(u, &Ty::Var(name.clone()), &object, vars, out);
            }
            (Ty::Or(parts), have) => parts.iter().for_each(|p| self.unify(u, p, have, vars, out)),
            (Ty::Obj(c, want), have) if !want.is_empty() => {
                // `class Books(Manager[Book])` given where `Manager[M]` is asked.
                let same = match have {
                    Ty::Obj(h, a) if h != c => {
                        let line = self.line(*h);
                        let found = line.classes.iter().find(|l| l.0 == *c);
                        found.map(|(_, their)| {
                            let their = their.iter().map(|t| subst(t, &self.vars(*h), a));
                            Ty::Obj(*c, their.collect())
                        })
                    }
                    _ => None,
                };
                let have = same.as_ref().unwrap_or(have);
                let inner = match have {
                    Ty::Obj(_, a) | Ty::Seq(_, a) if a.len() >= want.len() => a.clone(),
                    other => vec![self.element(u, other)].into(),
                };
                for (w, h) in want.iter().zip(inner.iter()) {
                    self.unify(u, w, h, vars, out);
                }
            }
            (Ty::Tuple(want), Ty::Tuple(have)) => {
                want.iter().zip(have.iter()).for_each(|(w, h)| self.unify(u, w, h, vars, out));
            }
            (Ty::Seq(_, want), Ty::Obj(_, have) | Ty::Seq(_, have)) => {
                want.iter()
                    .zip(have.iter())
                    .for_each(|(w, h)| self.unify(u, w, h, vars, out));
            }
            (Ty::Callable(params, ret), Ty::Callable(theirs, back)) => {
                let pairs = params.iter().zip(theirs.iter());
                pairs.for_each(|(w, h)| self.unify(u, w, h, vars, out));
                self.unify(u, ret, back, vars, out);
            }
            (Ty::Callable(params, ret), Ty::Fn(ids, _)) => {
                if self.rules(ids[0].unit).fixed_types {
                    let theirs = &self.p.function(ids[0]).params;
                    for (w, h) in params.iter().zip(theirs) {
                        if let Some(ty) = &h.ty {
                            self.unify(u, w, &self.eval(ids[0].unit, ty), vars, out);
                        }
                    }
                }
                self.unify(u, ret, &self.returned(ids[0]), vars, out)
            }
            (Ty::Callable(_, ret), Ty::Class(id)) => {
                self.unify(u, ret, &Ty::Obj(*id, Arc::new([])), vars, out)
            }
            _ => {}
        }
    }

    fn parameter(&self, id: Id, i: u16) -> Ty {
        if let Some((_, ty)) = self.given.borrow().iter().find(|(key, _)| *key == (id, i)) {
            return ty.clone();
        }
        // What a call being evaluated passes may show through: not kept.
        if !self.given.borrow().is_empty() {
            return self.parameter_type(id, i);
        }
        let key = (id, i);
        if let Some(found) = self.params.borrow().get(&key) {
            return match found {
                Some((ty, guess)) => {
                    self.guess.set(self.guess.get() | guess);
                    ty.clone()
                }
                None => Ty::Unknown(Why::Deep),
            };
        }
        self.params.borrow_mut().insert(key, None);
        let before = self.guess.replace(false);
        let ty = self.parameter_type(id, i);
        self.params
            .borrow_mut()
            .insert(key, Some((ty.clone(), self.guess.get())));
        self.guess.set(before | self.guess.get());
        ty
    }

    fn parameter_type(&self, id: Id, i: u16) -> Ty {
        let decl = self.p.function(id);
        let Some(param) = decl.params.get(i as usize) else {
            return Ty::Unknown(Why::Parameter);
        };
        let wrap = |ty: Ty| {
            if param.keywords {
                let key = self.native(id.unit, 0);
                Ty::Seq(Op::MapOf, vec![key, ty].into())
            } else if param.variadic {
                Ty::Seq(Op::ListOf, vec![ty].into())
            } else {
                ty
            }
        };
        if let Some(ty) = &param.ty {
            let this = self.p.owners.get(&id).map(|c| Ty::Obj(*c, Arc::new([])));
            let ty = with_self(self.eval(id.unit, ty), this.as_ref());
            if self.rules(id.unit).inherits_types && vague(&ty) {
                if let Some(above) = self.overridden(id).map(|m| self.parameter(m, i)).filter(|t| !vague(t)) {
                    return above;
                }
            }
            return wrap(ty);
        }
        if self.rules(id.unit).inherits_types && &*decl.name != "__construct" {
            if let Some(above) = self.overridden(id) {
                let ty = self.parameter(above, i);
                if !vague(&ty) {
                    return ty;
                }
            }
        }
        if param.variadic {
            return wrap(Ty::Unknown(Why::Parameter));
        }
        if let Some((call, at)) = decl.passed {
            // A closure handed to a function that says what it will pass.
            if let Some(site) = self.p.units[id.unit as usize].calls.get(call as usize) {
                if let Ty::Fn(ids, receiver) = self.eval(id.unit, &site.callee) {
                    let bound = receiver.is_some();
                    let f = self.pick(id.unit, &ids, &site.args, bound);
                    let want = self
                        .p
                        .function(f)
                        .params
                        .get(at as usize + self.shift(f, bound));
                    if let Some(ty) = want.and_then(|p| p.ty.as_ref()) {
                        let mut ty = self.eval(f.unit, ty);
                        if let (Some(Ty::Obj(class, args)), Some(owner)) =
                            (receiver.as_deref(), self.p.owners.get(&f))
                        {
                            if let Some((_, their)) =
                                self.line(*class).classes.iter().find(|(c, _)| c == owner)
                            {
                                ty = subst(
                                    &subst(&ty, &self.vars(*owner), their),
                                    &self.vars(*class),
                                    args,
                                );
                            }
                        }
                        // `array_map(fn ($x) => …, $xs)`: the other arguments say what `T` is.
                        let mut free = Vec::new();
                        collect_vars(&ty, &mut free);
                        if !free.is_empty() && site.args.len() > 1 {
                            let mut args = site.args.to_vec();
                            if let Some(own) = args.get_mut(at as usize) {
                                own.value = Ex::Unknown;
                            }
                            let mut out = vec![None; free.len()];
                            self.unify_args(id.unit, f, &args, bound, &free, &mut out);
                            for (name, found) in free.iter().zip(out) {
                                if let Some(found) = found {
                                    ty = subst(&ty, std::slice::from_ref(name), &[found]);
                                }
                            }
                        }
                        let real = |t: &Ty| match t {
                            Ty::Callable(params, _) => params.get(i as usize).cloned(),
                            _ => None,
                        };
                        let found = match &ty {
                            Ty::Or(parts) => parts.iter().find_map(real),
                            other => real(other),
                        };
                        if let Some(found) =
                            found.filter(|t| !matches!(t, Ty::Var(_) | Ty::Unknown(_)))
                        {
                            return found;
                        }
                    }
                }
            }
        }
        if let Some(ty) = self.fixture(id, &param.name).or_else(|| self.cases(id, &param.name)) {
            return ty;
        }
        // `lambda self: …` in the body of a class: a method in a table.
        if i == 0 && &*param.name == "self" && decl.owner == Owner::None {
            if let Some(class) = decl.within {
                self.guess.set(true);
                return Ty::Obj(Id { unit: id.unit, item: class }, Arc::new([]));
            }
        }
        if let Some(seen) = self.p.observed.get(&(id, i)) {
            if !matches!(seen, Ty::Unknown(_)) {
                self.guess.set(true);
                return seen.clone();
            }
        }
        match param.default.as_ref().map(|d| self.eval(id.unit, d)) {
            Some(ty @ (Ty::Obj(..) | Ty::LibObj(_) | Ty::Seq(..))) => {
                self.guess.set(true);
                ty
            }
            _ => Ty::Unknown(Why::Parameter),
        }
    }

    /// `@pytest.mark.parametrize("a, b", [(1, 2), …])`
    fn cases(&self, id: Id, name: &str) -> Option<Ty> {
        for decorator in &self.p.function(id).decorators {
            let Ex::Call(callee, args, _) = decorator else { continue };
            let (Ex::Member(_, called), [names, values, ..]) = (&**callee, &args[..]) else {
                continue;
            };
            if &**called != "parametrize" {
                continue;
            }
            let names: Vec<&str> = match &names.value {
                Ex::Exact(_, names) => names.split(',').map(str::trim).collect(),
                _ => continue,
            };
            let Some(at) = names.iter().position(|n| *n == name) else { continue };
            let one = self.element(id.unit, &self.eval(id.unit, &values.value));
            let ty = if names.len() > 1 { self.indexed(id.unit, &one, Some(at as u16)) } else { one };
            return Some(ty).filter(|t| !matches!(t, Ty::Unknown(_)));
        }
        None
    }

    /// pytest fills the parameters of a test by name.
    fn fixture(&self, id: Id, name: &str) -> Option<Ty> {
        let unit = &self.p.units[id.unit as usize];
        let decl = self.p.function(id);
        let fixture = |d: &FnDecl| d.fixture;
        let test = decl.name.starts_with("test") && decl.outer.is_none();
        if unit.lang != Lang::Python || !(test || fixture(decl)) {
            return None;
        }
        let known = |module: &str, class: &str| match self.export(module, class) {
            Some(Ty::Class(c)) => Ty::Obj(c, Arc::new([])),
            _ => Ty::LibObj(format!("{module}.{class}").into()),
        };
        let given = |id: Id| match self.returned(id) {
            Ty::Seq(Op::Generator, args) => {
                args.first().cloned().unwrap_or(Ty::Unknown(Why::Parameter))
            }
            other => other,
        };
        let here = unit
            .functions
            .iter()
            .position(|d| fixture(d) && *d.name == *name);
        if let Some(f) = here {
            return Some(given(Id {
                unit: id.unit,
                item: f as u32,
            }));
        }
        let mut found = self
            .p
            .fixtures
            .get(name)
            .map_or(&[][..], Vec::as_slice)
            .iter();
        if let (Some(one), None) = (found.next(), found.next()) {
            return Some(given(*one));
        }
        Some(match name {
            "tmp_path" => known("pathlib", "Path"),
            "monkeypatch" => known("pytest", "MonkeyPatch"),
            "capsys" => known("pytest", "CaptureFixture"),
            "caplog" => known("pytest", "LogCaptureFixture"),
            "tmpdir" => known("py.path", "local"),
            "request" => known("pytest", "FixtureRequest"),
            _ => return None,
        })
    }

    /// What the first variable of a loop over two receives.
    fn key(&self, u: u32, of: &Ty) -> Ty {
        match self.under(of) {
            Ty::Seq(Op::MapOf | Op::Generator, args) => {
                args.first().cloned().unwrap_or(Ty::Unknown(Why::Expression))
            }
            Ty::Seq(..) | Ty::Tuple(_) => self.native(u, 1),
            Ty::Callable(params, _) => yielded(&params, 0),
            // A number counts up to itself, a string gives positions.
            Ty::Obj(id, args) if &*self.p.class(id).name != "string" => Ty::Obj(id, args),
            Ty::Obj(..) => self.native(u, 1),
            Ty::Unknown(why) => Ty::Unknown(why),
            Ty::Lib(_) | Ty::LibObj(_) => Ty::Unknown(Why::LibraryResult),
            _ => Ty::Unknown(Why::Expression),
        }
    }

    fn element(&self, u: u32, of: &Ty) -> Ty {
        let named = self.under(of);
        if named != *of {
            return self.element(u, &named);
        }
        let keyed = self.rules(u).each == Each::KeyValue;
        match of {
            // `foreach ($map as $value)`
            Ty::Seq(Op::MapOf, args) if keyed && args.len() == 2 => args[1].clone(),
            Ty::Obj(id, args) if keyed => {
                let known = |ty: &Ty| !matches!(ty, Ty::Unknown(_) | Ty::Var(_));
                // `implements IteratorAggregate<int, Foo>`
                for (class, their) in &self.line(*id).classes {
                    if &*self.p.class(*class).name == "Traversable" && their.len() == 2 {
                        let ty = subst(&their[1], &self.vars(*id), args);
                        if known(&ty) {
                            return ty;
                        }
                    }
                }
                for name in self.rules(id.unit).iterate {
                    let f = self.find(*id, args, name, None, of);
                    if !matches!(f, Ty::Fn(..)) {
                        continue;
                    }
                    let ty = self.called(id.unit, &f, &[], false);
                    let ty = if *name == "current" || ty == *of { ty } else { self.element(u, &ty) };
                    if known(&ty) {
                        return ty;
                    }
                }
                args.get(1).or(args.first()).cloned().unwrap_or(Ty::Unknown(Why::Expression))
            }
            Ty::Seq(_, args) => args
                .first()
                .cloned()
                .unwrap_or(Ty::Unknown(Why::Expression)),
            Ty::Tuple(parts) => join(parts.to_vec()),
            Ty::Obj(id, args) => {
                // Two arguments or more: the class says which one it yields.
                if let [one] = &args[..] {
                    return one.clone();
                }
                match self.find(*id, args, self.rules(id.unit).iterate[0], None, of) {
                    f @ Ty::Fn(..) => match self.called(id.unit, &f, &[], false) {
                        Ty::Obj(again, args) if args.is_empty() && again == *id => {
                            Ty::Unknown(Why::Expression)
                        }
                        inner @ (Ty::Obj(..) | Ty::Seq(..)) if inner != *of => match inner {
                            Ty::Obj(_, args) | Ty::Seq(_, args) => args
                                .first()
                                .cloned()
                                .unwrap_or(Ty::Unknown(Why::Expression)),
                            _ => Ty::Unknown(Why::Expression),
                        },
                        _ => args.first().cloned().unwrap_or(Ty::Unknown(Why::Expression)),
                    },
                    _ => args.first().cloned().unwrap_or(Ty::Unknown(Why::Expression)),
                }
            }
            Ty::Or(parts) => join(
                parts
                    .iter()
                    .filter(|t| **t != Ty::Null && !empty(t))
                    .map(|t| self.element(u, t))
                    .collect(),
            ),
            Ty::Lib(_) | Ty::LibObj(_) | Ty::Path(_) => Ty::Unknown(Why::LibraryResult),
            Ty::Unknown(why) => Ty::Unknown(*why),
            _ => Ty::Unknown(Why::Expression),
        }
    }

    /// `x[a:b]`: the same kind of thing, unless its class says otherwise.
    fn sliced(&self, of: &Ty) -> Ty {
        match of {
            Ty::Obj(id, args) if !matches!(&*self.p.units[id.unit as usize].module, "builtins" | "collections") => {
                match self.find(*id, args, "__getitem__", None, of) {
                    Ty::Fn(ids, me) => {
                        // `df.iloc[1:3]`, `df.iloc[:, 0]`: the signature for whatever is no single key.
                        let last = Ty::Fn(Arc::new([ids[ids.len() - 1]]), me);
                        self.called(id.unit, &last, &[], false)
                    }
                    _ => Ty::Unknown(Why::Expression),
                }
            }
            Ty::Or(parts) => {
                join(parts.iter().filter(|t| **t != Ty::Null).map(|t| self.sliced(t)).collect())
            }
            other => other.clone(),
        }
    }

    fn indexed(&self, u: u32, of: &Ty, at: Option<u16>) -> Ty {
        let named = self.under(of);
        if named != *of {
            return self.indexed(u, &named, at);
        }
        match of {
            Ty::Callable(params, _) => yielded(params, 1),
            // `f[int]`
            Ty::Fn(..) if self.rules(u).fixed_types => of.clone(),
            Ty::Tuple(parts) => match at {
                Some(i) => parts
                    .get(i as usize)
                    .cloned()
                    .unwrap_or(Ty::Unknown(Why::Expression)),
                None => join(parts.to_vec()),
            },
            Ty::Seq(Op::MapOf, args) => {
                args.get(1).cloned().unwrap_or(Ty::Unknown(Why::Expression))
            }
            Ty::Seq(..) => self.element(u, of),
            Ty::Obj(id, args) => match args.len() {
                0 => match self.find(*id, args, self.rules(id.unit).index, None, of) {
                    f @ Ty::Fn(..) => self.called(id.unit, &f, &[], false),
                    _ => Ty::Unknown(Why::Expression),
                },
                1 => args[0].clone(),
                _ => args[1].clone(),
            },
            // `Generic[T]`, `list[int]` used as values.
            Ty::Class(_) => of.clone(),
            Ty::Or(parts) => join(
                parts
                    .iter()
                    .filter(|t| **t != Ty::Null && !empty(t))
                    .map(|t| self.indexed(u, t, at))
                    .collect(),
            ),
            Ty::Lib(_) | Ty::LibObj(_) | Ty::Path(_) => Ty::Unknown(Why::LibraryResult),
            Ty::Unknown(why) => Ty::Unknown(*why),
            _ => Ty::Unknown(Why::Expression),
        }
    }

    fn eval(&self, u: u32, ex: &Ex) -> Ty {
        if self.depth.get() >= MAX_DEPTH {
            return self.cut();
        }
        self.depth.set(self.depth.get() + 1);
        let ty = self.value(u, ex);
        self.depth.set(self.depth.get() - 1);
        ty
    }

    fn value(&self, u: u32, ex: &Ex) -> Ty {
        let id = |item: u32| Id { unit: u, item };
        if self.p.units[u as usize].lang == Lang::Ruby {
            if let Some(ty) = self.rb_value(u, ex) {
                return ty;
            }
        }
        match ex {
            Ex::Unknown => Ty::Unknown(Why::Expression),
            Ex::Name(name) => self.named(u, name),
            Ex::Implicit(f, name) => {
                if let Some(class) = self.p.owners.get(&id(*f)) {
                    let this = Ty::Obj(*class, Arc::new([]));
                    let found = self.find(*class, &[], name, None, &this);
                    if !matches!(found, Ty::Unknown(Why::Member | Why::Mixed)) {
                        return found;
                    }
                }
                self.named(u, name)
            }
            Ex::Exact(op, _) | Ex::OneOf(op, _) => self.value(u, &Ex::Lit(*op)),
            Ex::Op(op, left, right) => self.operated(u, *op, left, right),
            Ex::Lit(op) => match op {
                Op::Null | Op::Undefined => Ty::Null,
                Op::Str | Op::Char | Op::Regex => self.native(u, 0),
                Op::Int => self.native(u, 1),
                Op::Float => self.native(u, 2),
                Op::Bool => self.native(u, 3),
                Op::Bytes => self.native(u, 4),
                _ => Ty::Unknown(Why::Expression),
            },
            Ex::This(f) => {
                if let Some((_, ty)) =
                    self.given.borrow().iter().find(|(key, _)| *key == (id(*f), THIS))
                {
                    return ty.clone();
                }
                let decl = &self.p.units[u as usize].functions[*f as usize];
                let class = self.p.owners.get(&id(*f)).copied().or(match decl.owner {
                    Owner::Class(c) => Some(id(c)),
                    _ => None,
                });
                match (class, decl.receiver) {
                    (Some(c), Receiver::Object) => {
                        Ty::Obj(c, self.vars(c).into_iter().map(Ty::Var).collect())
                    }
                    (Some(c), _) => Ty::Class(c),
                    _ => Ty::Unknown(Why::Expression),
                }
            }
            Ex::Super(f) => match self.value(u, &Ex::This(*f)) {
                Ty::Obj(c, _) | Ty::Class(c) => {
                    Ty::Super(c, self.p.owners.get(&id(*f)).copied().unwrap_or(c))
                }
                other => other,
            },
            Ex::Above(f, class) => match (self.value(u, &Ex::This(*f)), self.eval(u, class)) {
                (Ty::Obj(c, _) | Ty::Class(c), Ty::Class(above)) => Ty::Super(c, above),
                (_, other) => other,
            },
            Ex::Param(f, i) => {
                let given = self.given.borrow().iter().find(|(k, _)| *k == (id(*f), *i)).cloned();
                if let Some((_, ty)) = given {
                    return ty;
                }
                let decl = &self.p.units[u as usize].functions[*f as usize];
                if *i == 0 && self.rules(u).self_param && decl.receiver != Receiver::None {
                    return self.value(u, &Ex::This(*f));
                }
                self.parameter(id(*f), *i)
            }
            Ex::Function(f) => Ty::Fn(Arc::new([id(*f)]), None),
            Ex::Class(c) if self.p.class(id(*c)).op == Op::Namespace => {
                let unit = &self.p.units[u as usize];
                let full = format!("{}.{}", unit.module, self.p.class(id(*c)).path);
                Ty::Module(full.trim_start_matches('.').into())
            }
            Ex::Class(c) => Ty::Class(id(*c)),
            Ex::Import(module, item) => match self.module(u, module) {
                Some(found) => match item {
                    None => Ty::Module(found),
                    Some(name) if &**name == "default" => self
                        .export(&found, "default")
                        .unwrap_or(Ty::Unknown(Why::Name)),
                    Some(name) => {
                        // `from . import x` inside `x` itself, or a submodule.
                        self.export(&found, name).unwrap_or_else(|| {
                            if self.rules(u).open_modules {
                                Ty::Lib(format!("{found}.{name}").trim_start_matches('.').into())
                            } else {
                                Ty::Unknown(Why::Name)
                            }
                        })
                    }
                },
                None => {
                    if let (true, Some(name)) = (self.rules(u).folds, item) {
                        if let Some(ty) = self.export("", &format!("{module}.{name}")) {
                            return ty;
                        }
                    }
                    // `from lib import text`: `lib` is a folder without `__init__.py`.
                    if let (Lang::Python, Some(name)) = (self.rules(u).lang, item) {
                        let dot = if module.ends_with('.') { "" } else { "." };
                        if let Some(found) = self.module(u, &format!("{module}{dot}{name}")) {
                            return Ty::Module(found);
                        }
                    }
                    let module = module.trim_start_matches('.');
                    // `import a.b` binds `a`, which may hold known modules only.
                    let inside =
                        item.is_none()
                            && self.rules(u).bare_import != crate::rules::Bare::Last
                            && self.p.modules.keys().any(|m| {
                                m.starts_with(module) && m[module.len()..].starts_with('.')
                            });
                    match item {
                        _ if inside => Ty::Module(module.into()),
                        Some(name) => Ty::Lib(format!("{module}.{name}").into()),
                        None if self.rules(u).lang == Lang::Go => Ty::Module(module.into()),
                        None => Ty::Lib(module.into()),
                    }
                }
            },
            Ex::Member(of, name) => {
                let of = self.eval(u, of);
                self.member(u, &of, name)
            }
            Ex::Call(callee, args, new) => {
                let (callee, known) = self.callee(u, callee, *new);
                if let (Some(types), Ty::Fn(ids, _)) = (known, &callee) {
                    // `f[int](x)` says what the parameters of `f` are.
                    let names: Vec<Name> = self.p.function(ids[0]).vars.clone();
                    let types: Vec<Ty> = types.iter().map(|t| self.eval(u, t)).collect();
                    if names.len() == types.len() {
                        return subst(&self.returned(ids[0]), &names, &types);
                    }
                }
                self.called(u, &callee, args, *new)
            }
            Ex::Index(of, Some(SLICE)) => {
                let whole = self.eval(u, of);
                self.sliced(&whole)
            }
            Ex::Index(of, at) => {
                let whole = self.eval(u, of);
                if let (Ex::Call(..), Ty::LibObj(_), Some(0)) = (&**of, &whole, at) {
                    // `c, err := lib.NewClient()`
                    if self.rules(u).lang == Lang::Go {
                        return whole;
                    }
                }
                self.indexed(u, &whole, *at)
            }
            Ex::Elem(of) => {
                let of = self.eval(u, of);
                self.element(u, &of)
            }
            Ex::Key(of) => {
                let of = self.eval(u, of);
                self.key(u, &of)
            }
            Ex::Enter(of) => match self.eval(u, of) {
                Ty::Seq(Op::Generator, args) => args
                    .first()
                    .cloned()
                    .unwrap_or(Ty::Unknown(Why::Expression)),
                Ty::Or(parts) => join(parts.iter().map(|t| self.entered(u, t)).collect()),
                ty => self.entered(u, &ty),
            },
            Ex::Await(of) => match self.eval(u, of) {
                Ty::Obj(c, args)
                    if args.len() == 1
                        && matches!(
                            &*self.p.class(c).name,
                            "Promise" | "Awaitable" | "Future" | "Task"
                        ) =>
                {
                    args[0].clone()
                }
                Ty::Obj(c, args) if args.len() == 3 && &*self.p.class(c).name == "Coroutine" => {
                    args[2].clone()
                }
                other => other,
            },
            Ex::Unwrap(of) => match self.eval(u, of) {
                Ty::Or(parts) => {
                    let real: Vec<Ty> = parts.iter().filter(|t| **t != Ty::Null).cloned().collect();
                    join(real)
                }
                other => other,
            },
            Ex::Seq(op, parts) => Ty::Seq(*op, parts.iter().map(|p| self.eval(u, p)).collect()),
            Ex::Tuple(parts) => Ty::Tuple(parts.iter().map(|p| self.eval(u, p)).collect()),
            Ex::Depends(_, _, both) => join(both.iter().map(|b| self.eval(u, b)).collect()),
            Ex::Or(parts) => {
                let types: Vec<Ty> = parts.iter().map(|p| self.eval(u, p)).collect();
                if types.iter().all(|t| matches!(t, Ty::Fn(_, None))) {
                    return self.overloads(types);
                }
                join(types)
            }
            Ex::Inst(class, args) => match self.eval(u, class) {
                Ty::Class(c) => {
                    let mut args: Vec<Ty> = args.iter().map(|a| self.eval(u, a)).collect();
                    if !args.is_empty() && self.rules(u).lang == Lang::Python {
                        self.default_args(c, &mut args);
                    }
                    Ty::Obj(c, args.into())
                }
                Ty::Lib(name) => {
                    if self.rules(u).lang == Lang::Go {
                        self.types.borrow_mut().insert(name.clone());
                    }
                    Ty::LibObj(name)
                }
                // `T = TypeVar("T")`
                Ty::Obj(c, _)
                    if matches!(
                        &*self.p.class(c).name,
                        "TypeVar" | "ParamSpec" | "TypeVarTuple"
                    ) =>
                {
                    match &**class {
                        Ex::Name(n) | Ex::Import(_, Some(n)) => Ty::Var(n.clone()),
                        Ex::Member(_, n) => Ty::Var(n.clone()),
                        _ => Ty::Unknown(Why::Parameter),
                    }
                }
                Ty::LibObj(n) if n.ends_with("TypeVar") => Ty::Unknown(Why::Parameter),
                // `Any`, `Final`, `ClassVar`…: words of the type system, not types.
                Ty::Obj(c, _) if &*self.p.class(c).name == "_SpecialForm" => {
                    Ty::Unknown(Why::Expression)
                }
                // An alias of a written type: `Json = dict[str, Any]`, `A | B`.
                ty @ (Ty::Or(_) | Ty::Tuple(_) | Ty::Obj(..) | Ty::Callable(..) | Ty::Seq(..)) => {
                    // `Pair[int]` of `Pair = tuple[T, T]`
                    let mut names = Vec::new();
                    if !args.is_empty() && self.rules(u).lang == Lang::Python {
                        collect_vars(&ty, &mut names);
                    }
                    let args: Vec<_> = args.iter().take(names.len()).map(|a| self.eval(u, a)).collect();
                    names.truncate(args.len());
                    subst(&ty, &names, &args)
                }
                ty @ Ty::Fn(..) => ty,
                Ty::Unknown(why) => Ty::Unknown(why),
                _ => Ty::Unknown(Why::Expression),
            },
            Ex::Var(name) => Ty::Var(name.clone()),
            Ex::Callable(params, ret) => Ty::Callable(
                params.iter().map(|p| self.eval(u, p)).collect(),
                self.eval(u, ret).into(),
            ),
            // Spoken by the languages that are evaluated apart.
            Ex::Local(_)
            | Ex::And(_)
            | Ex::Given(..)
            | Ex::Want(..)
            | Ex::Rel(..)
            | Ex::Within(..)
            | Ex::Site(_)
            | Ex::Record(_)
            | Ex::Symbol(_) => Ty::Unknown(Why::Expression),
        }
    }

    /// `left + right`: the method of the left side, else the mirrored one of the right.
    fn operated(&self, u: u32, op: Op, left: &Ex, right: &Ex) -> Ty {
        let Some(name) = crate::lang::python::method(op) else {
            return Ty::Unknown(Why::Expression);
        };
        let of = self.eval(u, left);
        let by = |ty: &Ty, name: &str, arg: &Ex| match self.member(u, ty, name) {
            f @ Ty::Fn(..) => {
                let Ty::Fn(ids, _) = &f else { return None };
                let args = [Arg { name: None, value: arg.clone() }];
                let id = self.pick(u, ids, &args, true);
                let want = self.p.function(id).params.get(1).and_then(|p| p.ty.as_ref());
                let fits = want.is_none_or(|w| {
                    !self.refuses(id.unit, &self.eval(id.unit, w), &self.eval(u, arg), 0)
                });
                fits.then(|| self.called(u, &f, &args, false))
            }
            _ => None,
        };
        let one = |ty: &Ty| {
            if let Ty::Unknown(why) = ty {
                return Ty::Unknown(*why);
            }
            let mirrored = match name {
                "lt" => "gt".into(),
                "gt" => "lt".into(),
                "le" => "ge".into(),
                "ge" => "le".into(),
                "eq" | "ne" => name.to_owned(),
                other => format!("r{other}"),
            };
            by(ty, &format!("__{name}__"), right)
                .or_else(|| by(&self.eval(u, right), &format!("__{mirrored}__"), left))
                .unwrap_or(Ty::Unknown(Why::Expression))
        };
        match &of {
            Ty::Or(parts) => join(parts.iter().filter(|t| **t != Ty::Null).map(one).collect()),
            other => one(other),
        }
    }

    fn entered(&self, u: u32, ty: &Ty) -> Ty {
        match ty {
            Ty::Obj(..) => match self.member(u, ty, "__enter__") {
                f @ Ty::Fn(..) => self.called(u, &f, &[], false),
                _ => match self.member(u, ty, "__aenter__") {
                    f @ Ty::Fn(..) => self.called(u, &f, &[], false),
                    _ => Ty::Unknown(Why::Expression),
                },
            },
            // A context manager nearly always hands over itself.
            Ty::LibObj(_) => ty.clone(),
            Ty::Unknown(why) => Ty::Unknown(*why),
            _ => Ty::Unknown(Why::Expression),
        }
    }

    // Answers.

    fn target(&self, u: u32, ty: &Ty, args: &[Arg]) -> Target {
        match ty {
            Ty::Fn(ids, receiver) => self.written(u, ids, args, receiver.is_some()),
            Ty::Raw(id) => Target::Function(*id),
            Ty::Partial(inner) => self.target(u, inner, &[]),
            // `new static` in a trait builds an object of the class that uses it.
            Ty::Class(id) if self.p.class(*id).op == Op::Trait => {
                let users = self.p.using(*id).into_iter().take(64);
                let mut built: Vec<Target> = users.map(|c| self.target(u, &Ty::Class(c), args)).collect();
                built.dedup();
                match built.len() {
                    1 => built.remove(0),
                    _ => Target::Unknown(Why::Mixed),
                }
            }
            Ty::Class(id) => {
                for ctor in self.rules(id.unit).constructors {
                    if let Ty::Fn(ids, _) = self.find(*id, &[], ctor, None, ty) {
                        // The constructor of `object` or of `BaseException` says nothing:
                        // the class does.
                        if !self.p.units[ids[0].unit as usize].library
                            || self.p.owners.get(&ids[0]) == Some(id)
                        {
                            return self.written(u, &ids, args, true);
                        }
                    }
                }
                Target::Class(*id)
            }
            // Some class, some function: which one is not known.
            Ty::Obj(id, _)
                if self.p.units[id.unit as usize].library
                    && matches!(&*self.p.class(*id).name, "type" | "FunctionType" | "MethodType") =>
            {
                Target::Unknown(Why::Value)
            }
            Ty::Obj(id, targs) => match self.find(*id, targs, self.rules(id.unit).invoke, None, ty) {
                // An instance of a metaclass is a class, no one says which.
                Ty::Fn(ids, _)
                    if self.p.units[ids[0].unit as usize].library
                        && self.p.owners.get(&ids[0]).is_some_and(|c| &*self.p.class(*c).name == "type") =>
                {
                    Target::Unknown(Why::Value)
                }
                Ty::Fn(ids, _) => Target::Function(self.pick(u, &ids, args, true)),
                _ => match self.held_call(*id) {
                    Some(name) => Target::Library(name),
                    None => Target::Unknown(Why::Value),
                },
            },
            Ty::Lib(name) => Target::Library(name.clone()),
            Ty::LibObj(name) if scalar(name) => Target::Unknown(Why::Value),
            Ty::LibObj(name) => Target::Library(format!("{name}.__call__").into()),
            Ty::Path(_) => Target::Unknown(Why::LibraryResult),
            Ty::Or(parts) => {
                let mut out = Vec::new();
                let mut unknown = false;
                for part in parts.iter().filter(|t| **t != Ty::Null) {
                    match self.target(u, part, args) {
                        Target::OneOf(more) => out.extend(more),
                        Target::Unknown(_) => unknown = true,
                        one if !out.contains(&one) => out.push(one),
                        _ => {}
                    }
                }
                if unknown {
                    // One class is known, something else may come: likely, not certain.
                    if out.is_empty() {
                        return Target::Unknown(Why::Mixed);
                    }
                    self.guess.set(true);
                }
                match out.len() {
                    0 => Target::Unknown(Why::Expression),
                    1 => out.remove(0),
                    _ => Target::OneOf(out),
                }
            }
            Ty::Unknown(why) => Target::Unknown(*why),
            _ => Target::Unknown(Why::Value),
        }
    }

    /// The definition behind the signatures of one name.
    fn written(&self, u: u32, ids: &[Id], args: &[Arg], bound: bool) -> Target {
        let real: Vec<Id> =
            ids.iter().copied().filter(|id| !self.p.function(*id).overload).collect();
        if self.p.units[ids[0].unit as usize].lang != Lang::Python || real.is_empty() {
            return Target::Function(self.pick(u, ids, args, bound));
        }
        match real.as_slice() {
            [one] => Target::Function(*one),
            // Written twice in a class: the last one stays.
            [.., last] if self.p.owners.contains_key(last) => Target::Function(*last),
            many => Target::OneOf(many.iter().map(|id| Target::Function(*id)).collect()),
        }
    }

    /// `__call__: Callable = …` in a class of a library: its name.
    fn held_call(&self, id: Id) -> Option<Name> {
        let line = self.line(id);
        let (class, _) = line.classes.iter().find(|(c, _)| {
            self.p.class(*c).fields.iter().any(|(name, _)| &**name == "__call__")
        })?;
        let unit = &self.p.units[class.unit as usize];
        let path = &self.p.class(*class).path;
        unit.library.then(|| format!("{}.{path}.__call__", unit.module).into())
    }

    /// The only common class that has every method called on `of` in this file.
    fn by_use(&self, u: u32, of: &Ex, name: &Name) -> Option<Id> {
        let mut uses = self.uses.borrow_mut();
        if uses.0 != Some(u) {
            let mut all: HashMap<Ex, Vec<Name>> = HashMap::new();
            for site in &self.p.units[u as usize].calls {
                if let Ex::Member(of, name) = &site.callee {
                    if **of != Ex::Unknown {
                        all.entry((**of).clone()).or_default().push(name.clone());
                    }
                }
            }
            *uses = (Some(u), all);
        }
        let mine = [name.clone()];
        let names = uses.1.get(of).map_or(&mine[..], Vec::as_slice);
        let mut found = None;
        for (module, class) in self.rules(u).usual {
            let Some(Ty::Class(class)) = self.export(module, class) else { continue };
            let object = Ty::Obj(class, Arc::new([]));
            let has = |n: &Name| !n.starts_with("__") && matches!(self.find(class, &[], n, None, &object), Ty::Fn(..));
            if names.iter().all(has) {
                if found.is_some() {
                    return None;
                }
                match self.find(class, &[], name, None, &object) {
                    Ty::Fn(ids, _) => found = Some(ids[0]),
                    _ => return None,
                }
            }
        }
        found
    }

    /// What is called, and the types of `f[int](x)`. A variable of type `F` is
    /// written the same way, without being the type itself.
    fn callee<'e>(&self, u: u32, ex: &'e Ex, new: bool) -> (Ty, Option<&'e Arc<[Ex]>>) {
        if let Ex::Inst(callee, types) = ex {
            if self.rules(u).lang == Lang::Go && !types.is_empty() {
                let ty = self.eval(u, callee);
                if !matches!(ty, Ty::Class(_)) {
                    return (ty, Some(types));
                }
            }
        }
        let ty = self.eval(u, ex);
        if let (Ex::Name(name), Ty::Class(_), false) = (ex, &ty, new || !self.rules(u).folds) {
            // `config()` is not the class `Config`.
            let function = self.export("", name).filter(|t| !matches!(t, Ty::Class(_)));
            return (function.unwrap_or_else(|| Ty::Lib(name.clone())), None);
        }
        (built(ty, new), None)
    }

    /// `call_user_func('A\\B::m', …)`, `call_user_func([$t, 'm'], …)`: the
    /// callable says which method is called, unsure.
    fn php_via(&self, u: u32, site: &CallSite) -> Option<Target> {
        let last = match &site.callee {
            Ex::Name(name) | Ex::Member(_, name) | Ex::Import(_, Some(name)) => name.trim_start_matches('\\').to_ascii_lowercase(),
            _ => return None,
        };
        let array = match last.as_str() {
            "call_user_func" => false,
            "call_user_func_array" => true,
            _ => return None,
        };
        let ours = |t: &Target| match t {
            Target::Function(id) => !self.p.units[id.unit as usize].library,
            Target::OneOf(many) => many.iter().any(|t| matches!(t, Target::Function(id) if !self.p.units[id.unit as usize].library)),
            _ => false,
        };
        let pick = |ty: &Ty| {
            let target = self.target(u, ty, if array { &site.args[..0] } else { &site.args[1..] });
            ours(&target).then_some(target)
        };
        let text = |ex: &Ex| match ex {
            Ex::Exact(Op::Str, name) => Some(name.clone()),
            _ => None,
        };
        match &site.args.first()?.value {
            Ex::Exact(Op::Str, name) => match name.split_once("::") {
                Some((class, method)) => {
                    let receiver = self.php_class(u, site, class)?;
                    pick(&self.member(u, &receiver, method))
                }
                None => {
                    let ty = self.php_named(u, name)?;
                    pick(&ty)
                }
            },
            Ex::Tuple(parts) | Ex::Seq(_, parts) => {
                let receiver = self.php_receiver(u, site, parts.first()?)?;
                pick(&self.member(u, &receiver, &text(parts.get(1)?)?))
            }
            Ex::Inst(class, parts) if class.ends_in("array") => {
                let receiver = self.php_receiver(u, site, parts.first()?)?;
                pick(&self.member(u, &receiver, &text(parts.get(1)?)?))
            }
            _ => None,
        }
    }

    fn php_class(&self, u: u32, site: &CallSite, class: &str) -> Option<Ty> {
        let class = class.trim_start_matches('\\');
        if class.eq_ignore_ascii_case("self") || class.eq_ignore_ascii_case("static") {
            let owner = site.caller.and_then(|f| self.p.owners.get(&Id { unit: u, item: f }).copied())?;
            return Some(Ty::Class(owner));
        }
        self.php_named(u, class)
    }

    fn php_receiver(&self, u: u32, site: &CallSite, ex: &Ex) -> Option<Ty> {
        match ex {
            Ex::Exact(Op::Str, class) => self.php_class(u, site, class),
            _ => {
                let ty = self.eval(u, ex);
                (!matches!(ty, Ty::Unknown(_))).then_some(ty)
            }
        }
    }

    /// A written name, `A\\B\\C`, seen as the name `A.B.C` in reach.
    fn php_named(&self, u: u32, name: &str) -> Option<Ty> {
        let full: Name = name.trim_start_matches('\\').replace('\\', ".").into();
        match self.eval(u, &Ex::Name(full)) {
            Ty::Unknown(_) => None,
            ty => Some(ty),
        }
    }

    fn answer(&self, u: u32, site: &CallSite, seen: &mut Seen) -> Answer {
        if self.p.units[u as usize].lang == Lang::Ruby {
            return self.rb_answer(u, site, &mut seen.passed);
        }
        self.guess.set(false);
        let (ty, _) = self.callee(u, &site.callee, site.new);
        let mut target = match &ty {
            // A function type of a library: which function is not said.
            Ty::LibObj(_) if self.rules(u).lang == Lang::Go => Target::Unknown(Why::Value),
            ty => self.target(u, ty, &site.args),
        };
        let mut via = false;
        if self.p.units[u as usize].lang == Lang::Php {
            if let Some(found) = self.php_via(u, site) {
                target = found;
                via = true;
            }
        }
        // `shutil.rmtree(…)`: an object of a private class, known by its public name.
        if let (Ty::Obj(id, _), Target::Function(_)) = (&ty, &target) {
            if self.p.units[id.unit as usize].library && self.p.class(*id).name.starts_with('_') {
                let public = match &site.callee {
                    Ex::Import(module, Some(name)) => Some(format!("{module}.{name}")),
                    Ex::Member(of, name) => match self.eval(u, of) {
                        Ty::Module(module) => Some(format!("{module}.{name}")),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(public) = public {
                    target = Target::Library(public.into());
                }
            }
        }
        let observed = self.guess.get() || via;
        if !via {
            if let Target::Function(id) = target {
                if !self.p.units[id.unit as usize].library {
                    let bound = matches!(&ty, Ty::Fn(_, Some(r)) if !matches!(**r, Ty::Class(_)) || self.p.function(id).receiver == Receiver::Class)
                        || matches!(ty, Ty::Class(_) | Ty::Obj(..));
                    let shift = self.shift(id, bound);
                    let decl = self.p.function(id);
                    let partial = matches!(ty, Ty::Partial(_));
                    for (i, arg) in site.args.iter().enumerate().filter(|_| !partial) {
                        let at = slot(decl, shift, i, arg);
                        if let Some(at) =
                            at.filter(|at| decl.params[*at].ty.is_none() && !decl.params[*at].variadic)
                        {
                            seen.passed.push((id, at as u16, self.eval(u, &arg.value)));
                        }
                    }
                }
            }
        }
        if self.rules(u).lang == Lang::Go {
            if let (Target::Function(id), Ty::Fn(_, receiver)) = (&target, &ty) {
                let shift = self.shift(*id, receiver.is_some());
                let params = &self.p.function(*id).params;
                for (arg, param) in site.args.iter().zip(params.get(shift..).unwrap_or(&[])) {
                    if let Some(ty) = param.ty.as_ref().filter(|_| !param.variadic) {
                        self.learn(u, &arg.value, || self.eval(id.unit, ty), seen);
                    }
                }
            }
        }
        let likely = match (&target, &site.callee) {
            (Target::Unknown(_), Ex::Member(of, name)) => match self.p.by_name.contains_key(name) {
                true => self.p.only_named(name),
                false => self.by_use(u, of, name),
            },
            _ => None,
        };
        let path = match &ty {
            Ty::Path(path) => Some(path.clone()),
            _ => None,
        };
        Answer {
            target,
            observed,
            likely,
            path,
            basis: Basis::Written,
        }
    }
}

/// What `for a, b := range f` receives from `f func(yield func(A, B) bool)`.
fn yielded(params: &[Ty], i: usize) -> Ty {
    match params.first() {
        Some(Ty::Callable(given, _)) => {
            given.get(i).cloned().unwrap_or(Ty::Unknown(Why::Expression))
        }
        _ => Ty::Unknown(Why::Value),
    }
}

fn in_tests(path: &str) -> bool {
    path.split('/').any(|part| {
        matches!(part, "tests" | "test" | "testing" | "__tests__" | "spec")
            || part.starts_with("test_")
            || part.starts_with("conftest.")
            || part.contains("_test.")
            || part.contains(".test.")
            || part.contains(".spec.")
    })
}

/// `module.Class.name`: what an attribute of an object holds is not known.
fn attribute(path: &str) -> bool {
    path.rsplit('.').nth(1).is_some_and(|class| {
        class.starts_with(char::is_uppercase) && class.contains(char::is_lowercase)
    })
}

/// A recursive function returns what its other branches return.
fn without_deep(ty: Ty) -> Ty {
    match ty {
        Ty::Or(parts) => join(
            parts.iter().filter(|t| !matches!(t, Ty::Unknown(Why::Deep))).cloned().collect(),
        ),
        other => other,
    }
}

/// The parameter that receives argument `i` of a call.
fn slot(decl: &FnDecl, shift: usize, i: usize, arg: &Arg) -> Option<usize> {
    match &arg.name {
        Some(name) => decl.params.iter().position(|p| p.name == *name && !p.variadic),
        None => Some(i + shift)
            .filter(|at| decl.params.get(*at).is_some_and(|p| !p.named && !p.keywords))
            .or_else(|| decl.params.iter().position(|p| p.variadic && !p.keywords)),
    }
}

/// Whether every value of the type passes the test, or none does.
fn passes(ty: &Ty, when: When, text: &dyn Fn(&Ty) -> bool) -> Option<bool> {
    match (ty, when) {
        (Ty::Unknown(_) | Ty::Var(_), _) => None,
        (Ty::Or(parts), _) => {
            let first = passes(&parts[0], when, text)?;
            parts.iter().all(|p| passes(p, when, text) == Some(first)).then_some(first)
        }
        (_, When::Null) => Some(*ty == Ty::Null),
        (_, When::List) => Some(matches!(ty, Ty::Seq(..) | Ty::Tuple(_))),
        // Text may be the name of a class that is not known here.
        (Ty::Class(_) | Ty::Lib(_), When::Class | When::Text) => Some(true),
        (Ty::Callable(params, _), When::Class | When::Text) if params.is_empty() => Some(true),
        (_, When::Text) => Some(text(ty)),
        (_, When::Class) => Some(false),
    }
}

/// `[]`, filled elsewhere.
fn empty(ty: &Ty) -> bool {
    matches!(ty, Ty::Seq(_, args) if args.is_empty())
}

/// Says nothing of what is inside.
fn vague(ty: &Ty) -> bool {
    match ty {
        Ty::Unknown(_) | Ty::Null => true,
        Ty::Seq(_, args) => args.iter().all(vague),
        _ => false,
    }
}

/// `new static`, `new $object`: its class is built.
fn built(callee: Ty, new: bool) -> Ty {
    match callee {
        Ty::Obj(id, _) if new => Ty::Class(id),
        Ty::LibObj(name) if new && scalar(&name) => Ty::Unknown(Why::Value),
        Ty::LibObj(name) if new => Ty::Lib(name),
        other => other,
    }
}

/// A class of the language without methods (PHP).
fn scalar(name: &str) -> bool {
    matches!(name, "string" | "int" | "float" | "bool" | "array")
}

/// The class does not have the member.
fn lacks(ty: &Ty) -> bool {
    matches!(ty, Ty::Unknown(Why::Member))
}

/// `Self` in a signature is the class of the receiver.
fn with_self(ty: Ty, receiver: Option<&Ty>) -> Ty {
    match receiver {
        Some(Ty::Class(c) | Ty::Super(c, _)) => {
            subst(&ty, &["Self".into()], &[Ty::Obj(*c, Arc::new([]))])
        }
        Some(other) => subst(&ty, &["Self".into()], std::slice::from_ref(other)),
        None => ty,
    }
}

/// The lines of the parents one after the other, or the order of Python (C3): a class
/// comes before its parents, and parents in the order they are written; the first one
/// left when there is none.
fn merge(mut lines: Vec<Vec<(Id, Arc<[Ty]>)>>, out: &mut Vec<(Id, Arc<[Ty]>)>, linear: bool) {
    loop {
        lines.retain(|l| !l.is_empty());
        let heads = || lines.iter().map(|l| &l[0]);
        let free = |c: Id| !linear || lines.iter().all(|l| l[1..].iter().all(|(o, _)| *o != c));
        let Some(next) = heads().find(|h| free(h.0)).or_else(|| heads().next()).cloned() else {
            return;
        };
        for l in &mut lines {
            l.retain(|(c, _)| *c != next.0);
        }
        if out.iter().all(|(c, _)| *c != next.0) {
            out.push(next);
        }
    }
}

fn collect_vars(ty: &Ty, out: &mut Vec<Name>) {
    match ty {
        Ty::Var(name) | Ty::VarClass(name) if !out.contains(name) => out.push(name.clone()),
        Ty::Obj(_, many) | Ty::Seq(_, many) | Ty::Tuple(many) | Ty::Or(many) => {
            many.iter().for_each(|t| collect_vars(t, out))
        }
        Ty::Callable(many, ret) => {
            many.iter().for_each(|t| collect_vars(t, out));
            collect_vars(ret, out);
        }
        _ => {}
    }
}

fn class_of_value(ty: Option<&Ty>) -> Ty {
    match ty {
        Some(Ty::Obj(id, _)) => Ty::Class(*id),
        Some(Ty::LibObj(name)) => Ty::Lib(name.clone()),
        Some(Ty::Var(name)) => Ty::VarClass(name.clone()),
        Some(Ty::Or(parts)) => join(parts.iter().map(|t| class_of_value(Some(t))).collect()),
        Some(Ty::Unknown(why)) => Ty::Unknown(*why),
        _ => Ty::Unknown(Why::Expression),
    }
}

fn subst(ty: &Ty, names: &[Name], values: &[Ty]) -> Ty {
    if names.is_empty() {
        return ty.clone();
    }
    let all = |many: &Arc<[Ty]>| {
        many.iter()
            .map(|t| subst(t, names, values))
            .collect::<Arc<[Ty]>>()
    };
    match ty {
        Ty::Var(name) => match names.iter().position(|n| n == name) {
            Some(i) => values
                .get(i)
                .cloned()
                .unwrap_or(Ty::Unknown(Why::Expression)),
            None => ty.clone(),
        },
        Ty::VarClass(name) => match names.iter().position(|n| n == name) {
            Some(i) => class_of_value(values.get(i)),
            None => ty.clone(),
        },
        Ty::Obj(id, args) => Ty::Obj(*id, all(args)),
        Ty::Seq(op, args) => Ty::Seq(*op, all(args)),
        Ty::Tuple(parts) => Ty::Tuple(all(parts)),
        Ty::Or(parts) => join(parts.iter().map(|t| subst(t, names, values)).collect()),
        Ty::Callable(params, ret) => Ty::Callable(all(params), subst(ret, names, values).into()),
        _ => ty.clone(),
    }
}
