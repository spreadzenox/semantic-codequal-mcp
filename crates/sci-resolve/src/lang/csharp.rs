//! C#.
//!
//! The one language here whose compiler writes the answer down: every value has
//! a type, an overload is chosen by the types of its arguments, an extension
//! method by the type before the dot and the namespaces in reach. `link` knows
//! nothing of overloads, so C# brings its own evaluation, a small part of what
//! a compiler does: `Table` holds what all files declare, `Sharp` evaluates.
//! What it cannot tell stays unknown, or one of the overloads that remain.
use crate::link::{parallel, Answer, Id, Project, Target, Why};
use crate::rules::{Bare, Rules, BASE};
use crate::unit::*;
use sci_uast::{flag, Lang, Op};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

pub const RULES: Rules = Rules {
    lang: Lang::CSharp,
    implicit_this: true,
    fixed_types: true,
    shared_module: true,
    bare_import: Bare::Star,
    builtins: "System",
    natives: [
        "System.String",
        "System.Int32",
        "System.Double",
        "System.Boolean",
        "System.Byte",
        "System.Array",
        "System.Collections.Generic.Dictionary`2",
        "System.Collections.Generic.HashSet`1",
        "System.Collections.Generic.IEnumerable`1",
        "System.Delegate",
    ],
    ..BASE
};

/// Namespaces the SDK opens in every file (`ImplicitUsings`). A project that
/// does not ask for them has to name them, so they only ever fill a hole.
const IMPLICIT: &[&str] = &[
    "System",
    "System.Collections.Generic",
    "System.IO",
    "System.Linq",
    "System.Net.Http",
    "System.Net.Http.Json",
    "System.Threading",
    "System.Threading.Tasks",
    "Microsoft.AspNetCore.Builder",
    "Microsoft.AspNetCore.Hosting",
    "Microsoft.AspNetCore.Http",
    "Microsoft.AspNetCore.Routing",
    "Microsoft.Extensions.Configuration",
    "Microsoft.Extensions.DependencyInjection",
    "Microsoft.Extensions.Hosting",
    "Microsoft.Extensions.Logging",
];

const MAX_DEPTH: u32 = 220;

type Args = Arc<[Ty]>;

#[derive(Clone, Debug, PartialEq)]
enum Ty {
    Unknown(Why),
    Null,
    Void,
    /// `throw` where a value is expected.
    Never,
    /// The class itself, with its arguments.
    Class(Id, Args),
    Obj(Id, Args),
    Array(Arc<Ty>),
    Tuple(Arc<[(Name, Ty)]>),
    Var(Name),
    /// `[a, b]`: whatever collection its place asks for.
    Listed(Arc<[Ty]>),
    Group(Arc<Group>),
    Lambda(Id),
    Space(Name),
    /// A type of a library we have no description of, or one of its members.
    Lib(Name),
    LibObj(Name),
}

/// Methods of one name, nearest class first.
#[derive(Clone, Debug, PartialEq)]
struct Group {
    name: Name,
    ids: Vec<Id>,
    receiver: Option<Ty>,
    /// Called on their first parameter.
    extension: bool,
    /// Written type arguments.
    args: Vec<Ty>,
}

#[derive(Default)]
struct Scope {
    /// Namespaces that enclose the code of the file, innermost first.
    around: Vec<Name>,
    using: Vec<Name>,
    /// `using static`
    statics: Vec<Name>,
    aliases: HashMap<Name, (u32, Ex)>,
    /// Imported, and described by nobody or only in part.
    foreign: Vec<Name>,
}

/// What the files declare, before any evaluation.
#[derive(Default)]
pub(crate) struct Table {
    /// Full name with arity (``N.List`1``) to classes, one per group of parts.
    types: HashMap<Name, Vec<Id>>,
    spaces: HashSet<Name>,
    whole: HashMap<Id, Id>,
    parts: HashMap<Id, Vec<Id>>,
    vars: HashMap<Id, Vec<Name>>,
    methods: HashMap<Id, HashMap<Name, Vec<Id>>>,
    makers: HashMap<Id, Vec<Id>>,
    accessors: HashMap<Id, HashMap<Name, Id>>,
    fields: HashMap<Id, HashMap<Name, (Id, u32)>>,
    nested: HashMap<Id, HashMap<Name, Id>>,
    owners: HashMap<Id, Id>,
    /// Extension methods by name, with their namespace and their static class.
    extensions: HashMap<Name, Vec<(Id, Name)>>,
    /// Static members of `extension(T) { … }`, with that block and its namespace.
    added: HashMap<Name, Vec<(Id, Id, Name)>>,
    bounds: HashMap<Name, (u32, Arc<[Ex]>)>,
    scopes: Vec<Scope>,
    /// Names no file declares, and the one namespace that can hold them.
    foreign: HashMap<Name, Name>,
    /// Names of types, or what looks like one, that the repository writes.
    written: HashSet<Name>,
}

fn prefixes(space: &str) -> Vec<Name> {
    let mut out = Vec::new();
    let mut s = space;
    while !s.is_empty() {
        out.push(s.into());
        s = s.rsplit_once('.').map_or("", |(up, _)| up);
    }
    out
}

/// How many directories two files have in common.
fn shared(a: &str, b: &str) -> usize {
    a.split('/')
        .zip(b.split('/'))
        .take_while(|(a, b)| a == b)
        .count()
}

fn dir(path: &str) -> &str {
    super::dir(path)
}

pub fn is_manifest(name: &str) -> bool {
    name.ends_with(".csproj") || name.ends_with(".props")
}

/// The packages a project file asks for, and the .NET it is built for: `net8`
/// for 5 to 9, `net10` after.
pub fn manifest(path: &str, text: &str) -> Unit {
    let mut uses: Vec<Name> = Vec::new();
    for tag in ["<PackageReference ", "<PackageVersion "] {
        let tags = text.split(tag).skip(1).filter_map(|rest| rest.split('>').next());
        uses.extend(tags.filter_map(|t| t.split_once("Include=\"")?.1.split('"').next()).map(Name::from));
    }
    for tag in ["<TargetFramework>", "<TargetFrameworks>"] {
        for one in text.split(tag).skip(1).flat_map(|rest| rest.split('<').next().unwrap_or("").split(';')) {
            let version = one.trim().strip_prefix("net").map(|v| v.split(['.', '-']).next().unwrap_or(""));
            match version.and_then(|v| v.parse::<u32>().ok()) {
                Some(5..=9) => uses.push("net8".into()),
                Some(10..=39) => uses.push("net10".into()),
                _ => {}
            }
        }
    }
    Unit { manifest: true, uses, ..Unit::new(Lang::CSharp, path, "", false) }
}

/// Answers for the C# of a project, by the rules of its compiler.
pub(crate) fn resolve(p: &mut Project, out: &mut [Vec<Answer>]) {
    let Some(table) = Table::new(&p.units) else {
        return;
    };
    let todo: Vec<u32> = (0..p.units.len() as u32)
        .filter(|u| p.units[*u as usize].lang == Lang::CSharp && !p.units[*u as usize].library)
        .collect();
    let found = parallel(
        &todo,
        || Sharp::new(&p.units, &table),
        |sharp, u| {
            let calls = p.units[u as usize].calls.len() as u32;
            (0..calls).map(|site| sharp.answer(p, u, site)).collect()
        },
    );
    for (u, answers) in found {
        out[u as usize] = answers;
    }
    p.owners.extend(table.owners);
}

impl Table {
    fn new(units: &[Unit]) -> Option<Self> {
        if !units.iter().any(|u| u.lang == Lang::CSharp) {
            return None;
        }
        let mut t = Self::default();
        let sharp = || {
            units
                .iter()
                .enumerate()
                .filter(|(_, u)| u.lang == Lang::CSharp)
        };
        // Names of the classes, with their arity.
        let mut keys: HashMap<Id, Name> = HashMap::new();
        for (u, unit) in sharp() {
            for (c, class) in unit.classes.iter().enumerate() {
                let id = Id {
                    unit: u as u32,
                    item: c as u32,
                };
                if class.op == Op::Namespace {
                    for space in prefixes(&class.path) {
                        t.spaces.insert(space);
                    }
                    keys.insert(id, class.path.clone());
                    continue;
                }
                let mut own = String::from(&*class.name);
                if !class.vars.is_empty() {
                    own = format!("{own}`{}", class.vars.len());
                }
                let outer = class.outer.map(|o| Id {
                    unit: u as u32,
                    item: o,
                });
                let key: Name = match outer.and_then(|o| keys.get(&o)) {
                    Some(up) => format!("{up}.{own}").into(),
                    None => own.as_str().into(),
                };
                keys.insert(id, key.clone());
                // `extension(T x) { … }` declares no type.
                if class.op == Op::Impl {
                    let vars = class.vars.clone();
                    t.vars.insert(id, vars);
                    continue;
                }
                let list = t.types.entry(key).or_default();
                let whole = class.partial.then(|| {
                    list.iter().copied().find(|w| {
                        units[w.unit as usize].classes[w.item as usize].partial
                            && units[w.unit as usize].library == unit.library
                    })
                });
                let whole = match whole.flatten() {
                    Some(whole) => whole,
                    None => {
                        list.push(id);
                        id
                    }
                };
                t.whole.insert(id, whole);
                t.parts.entry(whole).or_default().push(id);
                let mut vars = outer
                    .and_then(|o| t.vars.get(&t.whole(o)))
                    .cloned()
                    .unwrap_or_default();
                vars.extend(class.vars.iter().cloned());
                t.vars.entry(whole).or_insert(vars);
                if let Some(outer) = outer {
                    if unit.classes[outer.item as usize].op != Op::Namespace {
                        let outer = t.whole(outer);
                        t.nested
                            .entry(outer)
                            .or_default()
                            .insert(own.as_str().into(), whole);
                    }
                }
                let fields = t.fields.entry(whole).or_default();
                for (f, (name, _)) in class.fields.iter().enumerate() {
                    fields.entry(name.clone()).or_insert((id, f as u32));
                }
            }
            for bound in &unit.bounds {
                if let Ex::And(all) = &bound.ex {
                    t.bounds
                        .entry(bound.name.clone())
                        .or_insert((u as u32, all.clone()));
                }
            }
        }
        for (u, unit) in sharp() {
            for (f, decl) in unit.functions.iter().enumerate() {
                let Owner::Class(c) = decl.owner else {
                    continue;
                };
                let id = Id {
                    unit: u as u32,
                    item: f as u32,
                };
                let mut class = Id {
                    unit: u as u32,
                    item: c,
                };
                // `extension(T x) { … }` stands inside its static class.
                if unit.classes[c as usize].op == Op::Impl {
                    if let Some(outer) = unit.classes[c as usize].outer {
                        class.item = outer;
                    }
                }
                let class = t.whole(class);
                t.owners.insert(id, class);
                if decl.flags & flag::CONSTRUCTOR != 0 {
                    if decl.flags & flag::STATIC == 0 {
                        t.makers.entry(class).or_default().push(id);
                    }
                    continue;
                }
                if decl.flags & flag::ACCESSOR != 0 {
                    let slot = t.accessors.entry(class).or_default();
                    // The getter knows the type; a setter names it on `value`.
                    if decl.annotated || !slot.contains_key(&decl.name) {
                        slot.insert(decl.name.clone(), id);
                    }
                    continue;
                }
                t.methods
                    .entry(class)
                    .or_default()
                    .entry(decl.name.clone())
                    .or_default()
                    .push(id);
                let block = unit.classes[c as usize].op == Op::Impl;
                if block || decl.params.first().is_some_and(|p| p.receiver) {
                    let mut space = c;
                    while unit.classes[space as usize].op != Op::Namespace {
                        match unit.classes[space as usize].outer {
                            Some(up) => space = up,
                            None => break,
                        }
                    }
                    let space = &unit.classes[space as usize];
                    let space = if space.op == Op::Namespace {
                        space.path.clone()
                    } else {
                        "".into()
                    };
                    if block && decl.flags & flag::STATIC != 0 {
                        let block = Id {
                            unit: u as u32,
                            item: c,
                        };
                        t.added
                            .entry(decl.name.clone())
                            .or_default()
                            .push((id, block, space));
                        continue;
                    }
                    t.extensions
                        .entry(decl.name.clone())
                        .or_default()
                        .push((id, space));
                }
            }
        }
        t.scopes(units);
        t.attribute(units);
        t.tested(units);
        Some(t)
    }

    fn whole(&self, id: Id) -> Id {
        self.whole.get(&id).copied().unwrap_or(id)
    }

    fn scopes(&mut self, units: &[Unit]) {
        // What `global using` opens below the directory of its file.
        let mut global: Vec<(&str, bool, &str)> = Vec::new();
        let mut names: Vec<(&str, Name, (u32, Ex))> = Vec::new();
        for (u, unit) in units.iter().enumerate() {
            if unit.lang != Lang::CSharp || unit.library {
                continue;
            }
            let mut root = dir(&unit.path);
            if root.ends_with("Properties") {
                root = dir(root);
            }
            for star in &unit.stars {
                if let Some(star) = star.strip_prefix("global ") {
                    global.push((root, false, star));
                }
            }
            for (name, ex) in &unit.exports {
                if let Some(name) = name.strip_prefix("global ") {
                    names.push((root, name.into(), (u as u32, ex.clone())));
                }
            }
        }
        let below = |root: &str, path: &str| {
            root.is_empty() || path.starts_with(root) && path[root.len()..].starts_with('/')
        };
        for (u, unit) in units.iter().enumerate() {
            let mut s = Scope::default();
            if unit.lang != Lang::CSharp {
                self.scopes.push(s);
                continue;
            }
            for class in unit.classes.iter().filter(|c| c.op == Op::Namespace) {
                for space in prefixes(&class.path) {
                    if !s.around.contains(&space) {
                        s.around.push(space);
                    }
                }
            }
            s.around.sort_by_key(|p| std::cmp::Reverse(p.len()));
            let stars = unit.stars.iter().map(|x| &**x).chain(
                global
                    .iter()
                    .filter(|g| !unit.library && below(g.0, &unit.path))
                    .map(|g| g.2),
            );
            for star in stars {
                let star = star.trim_start_matches("global ");
                let tries = std::iter::once(Name::from(star))
                    .chain(s.around.iter().map(|a| format!("{a}.{star}").into()));
                let mut found = false;
                for name in tries {
                    if self.spaces.contains(&name) {
                        if !s.using.contains(&name) {
                            s.using.push(name);
                        }
                        found = true;
                    } else if self.types.contains_key(&name) {
                        s.statics.push(name);
                        found = true;
                    }
                    if found {
                        break;
                    }
                }
                // Packages share the namespaces of Microsoft.
                if !found || star.starts_with("Microsoft.") || star.starts_with("System.Windows") {
                    s.foreign.push(star.into());
                }
            }
            for (name, ex) in &unit.exports {
                let name = name.trim_start_matches("global ");
                s.aliases.insert(name.into(), (u as u32, ex.clone()));
            }
            for (root, name, ex) in &names {
                if !unit.library && below(root, &unit.path) {
                    s.aliases.entry(name.clone()).or_insert(ex.clone());
                }
            }
            self.scopes.push(s);
        }
    }

    /// A type no file declares comes from a namespace no file describes. One
    /// file that imports two of them does not say which; all the files that use
    /// the name often do: only one namespace is imported by every one of them.
    fn attribute(&mut self, units: &[Unit]) {
        let mut declared: HashSet<&str> = HashSet::new();
        for unit in units.iter().filter(|u| u.lang == Lang::CSharp) {
            for class in &unit.classes {
                declared.insert(&class.name);
                if !unit.library {
                    declared.extend(class.fields.iter().map(|f| &*f.0));
                }
            }
            if !unit.library {
                declared.extend(unit.functions.iter().map(|f| &*f.name));
                declared.extend(
                    unit.exports
                        .iter()
                        .map(|e| e.0.trim_start_matches("global ")),
                );
            }
        }
        let mut seen: HashMap<Name, Vec<Name>> = HashMap::new();
        for (unit, scope) in units.iter().zip(&self.scopes) {
            if unit.library || unit.lang != Lang::CSharp {
                continue;
            }
            let mut names = HashSet::new();
            mentioned(unit, &mut names);
            for name in names {
                self.written.insert(name.clone());
                let bare = name.split('`').next().unwrap_or("");
                if declared.contains(bare) || self.spaces.contains(&**name) {
                    continue;
                }
                match seen.entry(name.clone()) {
                    std::collections::hash_map::Entry::Vacant(slot) => {
                        slot.insert(scope.foreign.clone());
                    }
                    std::collections::hash_map::Entry::Occupied(mut slot) => {
                        slot.get_mut().retain(|s| scope.foreign.contains(s));
                    }
                }
            }
        }
        for (name, spaces) in seen {
            // A namespace that is described in part is not worth a guess.
            if let [one] = spaces.as_slice() {
                if !self.spaces.contains(one) {
                    self.foreign.insert(name, one.clone());
                }
            }
        }
    }
}

/// Test frameworks open their namespaces from the project file or from the
/// package, where no source says so.
const TESTS: &[&[&str]] = &[
    &["Xunit"],
    &["NUnit.Framework"],
    &["Microsoft.VisualStudio.TestTools.UnitTesting"],
    &[
        "TUnit.Core",
        "TUnit.Assertions",
        "TUnit.Assertions.Extensions",
    ],
];

impl Table {
    /// Which one a file without its `using` means: the one that has all the
    /// members the repository calls on such names.
    fn tested(&mut self, units: &[Unit]) {
        let known: Vec<&&[&str]> = TESTS
            .iter()
            .filter(|t| t.iter().any(|s| self.spaces.contains(*s)))
            .collect();
        let has = |spaces: &[&str], class: &str, member: Option<&Name>| {
            spaces.iter().any(|s| {
                let ids = self.types.get(format!("{s}.{class}").as_str());
                ids.into_iter().flatten().any(|id| {
                    member.is_none_or(|m| {
                        self.methods.get(id).is_some_and(|all| all.contains_key(m))
                            || self
                                .accessors
                                .get(id)
                                .is_some_and(|all| all.contains_key(m))
                    })
                })
            })
        };
        let mut files = Vec::new();
        let mut votes = vec![0; known.len()];
        for (u, unit) in units.iter().enumerate() {
            if unit.library || unit.lang != Lang::CSharp {
                continue;
            }
            let scope = &self.scopes[u];
            // Another file, or another namespace of the framework, names it.
            for (vote, spaces) in votes.iter_mut().zip(&known) {
                let root = spaces[0].split('.').next().unwrap_or("");
                let theirs = |s: &Name| {
                    root != "Microsoft" && s.split('.').next() == Some(root) || **s == *spaces[0]
                };
                if scope.using.iter().any(theirs) {
                    *vote += 1000;
                }
            }
            if known
                .iter()
                .any(|t| t.iter().any(|s| scope.using.iter().any(|x| **x == **s)))
            {
                continue;
            }
            let mut any = false;
            for site in &unit.calls {
                let Ex::Member(of, member) = &site.callee else {
                    continue;
                };
                let Ex::Within(_, class, false) = &**of else {
                    continue;
                };
                let reached = scope
                    .around
                    .iter()
                    .chain(&scope.using)
                    .any(|s| self.types.contains_key(format!("{s}.{class}").as_str()));
                if reached || self.types.contains_key(class) {
                    continue;
                }
                for (vote, spaces) in votes.iter_mut().zip(&known) {
                    if has(spaces, class, Some(member)) {
                        *vote += 1;
                        any = true;
                    }
                }
            }
            if any {
                files.push(u);
            }
        }
        let most = votes.iter().copied().max().unwrap_or(0);
        let mut first = votes
            .iter()
            .enumerate()
            .filter(|(_, v)| **v == most && most > 0);
        if let (Some((best, _)), None) = (first.next(), first.next()) {
            for u in files {
                self.scopes[u]
                    .using
                    .extend(known[best].iter().map(|s| Name::from(*s)));
            }
        }
    }
}

/// Names of `unit` that can only be types, or look like one.
fn mentioned<'u>(unit: &'u Unit, out: &mut HashSet<&'u Name>) {
    let mut stack: Vec<&Ex> = Vec::new();
    for f in &unit.functions {
        stack.push(&f.ret);
        stack.extend(f.params.iter().filter_map(|p| p.ty.as_ref()));
    }
    for c in &unit.classes {
        stack.extend(&c.bases);
        stack.extend(c.fields.iter().map(|f| &f.1));
    }
    for site in &unit.calls {
        stack.push(&site.callee);
        stack.extend(site.args.iter().map(|a| &a.value));
    }
    while let Some(ex) = stack.pop() {
        match ex {
            Ex::Within(_, name, true) => {
                out.insert(name);
            }
            Ex::Member(of, _) => {
                if let Ex::Within(_, name, false) = &**of {
                    if name.starts_with(char::is_uppercase) {
                        out.insert(name);
                    }
                }
                stack.push(of);
            }
            Ex::Index(a, _) | Ex::Elem(a) | Ex::Await(a) | Ex::Unwrap(a) => stack.push(a),
            Ex::Given(a, many) | Ex::Inst(a, many) => {
                stack.push(a);
                stack.extend(many.iter());
            }
            Ex::Or(many) | Ex::Seq(_, many) => stack.extend(many.iter()),
            Ex::Record(many) => stack.extend(many.iter().map(|m| &m.1)),
            Ex::Op(_, a, b) => stack.extend([&**a, &**b]),
            _ => {}
        }
    }
}

/// A class with what it inherits: base classes, then interfaces, then `object`.
#[derive(Default)]
struct Line {
    classes: Vec<(Id, Args)>,
    outside: Vec<Name>,
    unknown: bool,
    /// How many entries come before what is out of reach.
    sure: usize,
}

/// One way to read a call: which argument goes where.
#[derive(Clone)]
struct Fit {
    id: Id,
    /// Type that each argument must have.
    asks: Vec<Ty>,
    /// The same as written, to tell `Task<T>` from `T`.
    raw: Vec<Ty>,
    /// `params` filled one by one.
    expanded: bool,
    /// Parameters left to their default.
    omitted: usize,
    names: Vec<Name>,
    values: Vec<Ty>,
}

struct Given<'e> {
    name: Option<&'e Name>,
    ty: Ty,
    /// An integer written as such becomes any number.
    number: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ok {
    No,
    Maybe,
    Yes,
}

pub(crate) struct Sharp<'p> {
    units: &'p [Unit],
    t: &'p Table,
    lines: RefCell<HashMap<Id, Rc<Line>>>,
    busy: RefCell<HashSet<Id>>,
    asked: RefCell<HashSet<(u32, u32, u16)>>,
    names: RefCell<HashMap<(u32, u32, Name, bool, bool), Option<Ty>>>,
    sites: RefCell<HashMap<(u32, u32), Option<Ty>>>,
    callees: RefCell<HashMap<(u32, u32), Option<Ty>>>,
    rough: RefCell<HashMap<(u32, u32), Option<Rc<Vec<Fit>>>>>,
    sure: RefCell<HashMap<(u32, u32), Option<Rc<Vec<Fit>>>>>,
    signs: RefCell<HashMap<Id, Rc<Vec<Ty>>>>,
    returns: RefCell<HashMap<Id, Option<Ty>>>,
    given: RefCell<HashMap<(Id, u16), Option<Ty>>>,
    fields: RefCell<HashMap<(Id, u32), Option<Ty>>>,
    depth: Cell<u32>,
}

fn none() -> Args {
    Arc::new([])
}

fn subst(ty: &Ty, names: &[Name], values: &[Ty]) -> Ty {
    if names.is_empty() {
        return ty.clone();
    }
    let all = |many: &Args| -> Args { many.iter().map(|t| subst(t, names, values)).collect() };
    match ty {
        Ty::Var(name) => match names.iter().position(|n| n == name) {
            Some(i) => values.get(i).cloned().unwrap_or(ty.clone()),
            None => ty.clone(),
        },
        Ty::Obj(id, args) if !args.is_empty() => Ty::Obj(*id, all(args)),
        Ty::Class(id, args) if !args.is_empty() => Ty::Class(*id, all(args)),
        Ty::Array(of) => Ty::Array(subst(of, names, values).into()),
        Ty::Tuple(parts) => Ty::Tuple(
            parts
                .iter()
                .map(|(n, t)| (n.clone(), subst(t, names, values)))
                .collect(),
        ),
        _ => ty.clone(),
    }
}

fn mentions(ty: &Ty, names: &[Name]) -> bool {
    match ty {
        Ty::Var(name) => names.contains(name),
        Ty::Obj(_, args) | Ty::Class(_, args) => args.iter().any(|t| mentions(t, names)),
        Ty::Array(of) => mentions(of, names),
        Ty::Tuple(parts) => parts.iter().any(|p| mentions(&p.1, names)),
        _ => false,
    }
}

fn vague(ty: &Ty) -> bool {
    match ty {
        Ty::Unknown(_) => true,
        Ty::Obj(_, args) | Ty::Class(_, args) => args.iter().any(vague),
        Ty::Array(of) => vague(of),
        Ty::Tuple(parts) => parts.iter().any(|p| vague(&p.1)),
        Ty::Listed(parts) => parts.iter().any(vague),
        _ => false,
    }
}

/// The same type, names of tuple elements aside.
fn same(a: &Ty, b: &Ty) -> bool {
    let all =
        |a: &Args, b: &Args| a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| same(a, b));
    match (a, b) {
        (Ty::Obj(a, x), Ty::Obj(b, y)) => a == b && all(x, y),
        (Ty::Array(a), Ty::Array(b)) => same(a, b),
        (Ty::Tuple(a), Ty::Tuple(b)) => {
            a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| same(&a.1, &b.1))
        }
        _ => a == b,
    }
}

/// Is `a` written more precisely than `b`: `Task<T>` than `T`?
fn precise(a: &Ty, b: &Ty) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    match (a, b) {
        (Ty::Var(_), Ty::Var(_)) => Equal,
        (Ty::Var(_), _) => Less,
        (_, Ty::Var(_)) => Greater,
        (Ty::Obj(a, x), Ty::Obj(b, y)) if a == b => {
            let mut out = Equal;
            for (x, y) in x.iter().zip(y.iter()) {
                match (out, precise(x, y)) {
                    (_, Equal) => {}
                    (Equal, one) => out = one,
                    (seen, one) if seen != one => return Equal,
                    _ => {}
                }
            }
            out
        }
        (Ty::Array(a), Ty::Array(b)) => precise(a, b),
        _ => Equal,
    }
}

/// Position among the numbers that widen into each other.
fn number(name: &str) -> Option<(u8, bool)> {
    Some(match name {
        "SByte" => (1, true),
        "Byte" => (1, false),
        "Int16" => (2, true),
        "UInt16" => (2, false),
        "Char" => (2, false),
        "Int32" => (3, true),
        "UInt32" => (3, false),
        "IntPtr" => (4, true),
        "UIntPtr" => (4, false),
        "Int64" => (5, true),
        "UInt64" => (5, false),
        "Single" => (7, true),
        "Double" => (8, true),
        "Decimal" => (9, true),
        _ => return None,
    })
}

fn widens(from: &str, to: &str) -> bool {
    let (Some((a, signed)), Some((b, wide))) = (number(from), number(to)) else {
        return false;
    };
    if to == "Char" || from == to {
        return false;
    }
    if to == "Decimal" {
        return a < 7;
    }
    if from == "Decimal" || a >= b || (from, to) == ("UInt32", "IntPtr") {
        return false;
    }
    b >= 7 || wide || !signed
}

impl<'p> Sharp<'p> {
    fn new(units: &'p [Unit], table: &'p Table) -> Self {
        Self {
            units,
            t: table,
            lines: RefCell::default(),
            busy: RefCell::default(),
            asked: RefCell::default(),
            names: RefCell::default(),
            sites: RefCell::default(),
            callees: RefCell::default(),
            rough: RefCell::default(),
            sure: RefCell::default(),
            signs: RefCell::default(),
            returns: RefCell::default(),
            given: RefCell::default(),
            fields: RefCell::default(),
            depth: Cell::new(0),
        }
    }

    /// Memoised, and unknown when it needs itself.
    fn once<K: std::hash::Hash + Eq + Clone>(
        &self,
        memo: &RefCell<HashMap<K, Option<Ty>>>,
        key: K,
        f: impl FnOnce() -> Ty,
    ) -> Ty {
        if let Some(found) = memo.borrow().get(&key) {
            return found.clone().unwrap_or(Ty::Unknown(Why::Deep));
        }
        memo.borrow_mut().insert(key.clone(), None);
        let ty = f();
        memo.borrow_mut().insert(key, Some(ty.clone()));
        ty
    }

    fn class(&self, id: Id) -> &'p ClassDecl {
        &self.units[id.unit as usize].classes[id.item as usize]
    }

    fn function(&self, id: Id) -> &'p FnDecl {
        &self.units[id.unit as usize].functions[id.item as usize]
    }

    fn vars(&self, id: Id) -> &'p [Name] {
        self.t.vars.get(&id).map_or(&[], Vec::as_slice)
    }

    /// `args` completed with what an inner class takes from the outer one.
    fn close(&self, id: Id, args: &[Ty]) -> Args {
        let vars = self.vars(id);
        if args.len() >= vars.len() {
            return args[args.len() - vars.len()..].into();
        }
        let missing = vars.len() - args.len();
        vars[..missing]
            .iter()
            .map(|v| Ty::Var(v.clone()))
            .chain(args.iter().cloned())
            .collect()
    }

    /// Full name of a class of the framework, `System.` left out.
    fn system(&self, ty: &Ty) -> Option<&'p str> {
        let Ty::Obj(id, _) = ty else { return None };
        let name = self.class(*id).path.strip_prefix("System.")?;
        (!name.contains('.')).then_some(name)
    }

    /// An instance of `System.<name>`.
    fn native(&self, name: &str) -> Ty {
        self.known(&format!("System.{name}"), &[])
    }

    fn known(&self, name: &str, args: &[Ty]) -> Ty {
        match self.t.types.get(name).and_then(|t| self.framework(t)) {
            Some(id) => Ty::Obj(id, args.into()),
            None => Ty::LibObj(name.split('`').next().unwrap_or(name).into()),
        }
    }

    fn framework(&self, ids: &[Id]) -> Option<Id> {
        let library = |id: &&Id| self.units[id.unit as usize].library;
        ids.iter().find(library).or(ids.first()).copied()
    }

    /// Several classes of one name: two projects of one repository. The nearest file wins.
    fn nearest(&self, ids: &[Id], from: u32) -> Option<Id> {
        let here = &self.units[from as usize];
        let near = |id: &Id| {
            let there = &self.units[id.unit as usize];
            (
                there.library == here.library,
                shared(&here.path, &there.path),
            )
        };
        // The first of the best, so that the order of files decides ties.
        ids.iter().rev().max_by_key(|id| near(id)).copied()
    }

    // Names.

    /// Classes around class `c` of unit `u`, innermost first.
    fn around(&self, u: u32, c: u32) -> Vec<Id> {
        let mut out = Vec::new();
        let mut at = (c != u32::MAX).then_some(c);
        while let Some(c) = at {
            let class = &self.units[u as usize].classes[c as usize];
            if class.op == Op::Namespace {
                break;
            }
            if class.op == Op::Impl {
                at = class.outer;
                continue;
            }
            out.push(self.t.whole(Id { unit: u, item: c }));
            at = class.outer;
        }
        out
    }

    fn name(&self, u: u32, c: u32, name: &Name, types: bool, invoked: bool) -> Ty {
        let key = (u, c, name.clone(), types, invoked);
        self.once(&self.names, key, || self.look(u, c, name, types, invoked))
    }

    fn look(&self, u: u32, c: u32, name: &str, types: bool, invoked: bool) -> Ty {
        let around = self.around(u, c);
        let (mut outside, mut unknown) = (Vec::new(), false);
        for class in &around {
            if types {
                let line = self.line(*class);
                for (above, their) in &line.classes {
                    if let Some(inner) = self.t.nested.get(above).and_then(|n| n.get(name)) {
                        return Ty::Class(*inner, their.clone());
                    }
                }
                continue;
            }
            let this = Ty::Obj(*class, self.close(*class, &[]));
            if let Some(found) = self.find(&this, name, invoked) {
                return found;
            }
            let line = self.line(*class);
            outside.extend(line.outside.iter().cloned());
            unknown |= line.unknown;
        }
        if !invoked {
            if let Some(ty) = self.type_named(u, name) {
                return ty;
            }
        }
        let scope = &self.t.scopes[u as usize];
        for class in &scope.statics {
            if let Some(id) = self.t.types.get(class).and_then(|t| self.nearest(t, u)) {
                if let Some(found) = self.find(&Ty::Class(id, none()), name, invoked) {
                    return found;
                }
            }
        }
        if invoked && !types {
            // Nothing else gives a bare name to call.
            if let ([one], false) = (outside.as_slice(), unknown) {
                return Ty::Lib(format!("{one}.{name}").into());
            }
        }
        if !outside.is_empty() || unknown {
            if !types {
                return Ty::Unknown(Why::Mixed);
            }
        }
        match self.t.foreign.get(name) {
            Some(space) if !invoked => {
                let bare = name.split('`').next().unwrap_or(name);
                Ty::Lib(format!("{space}.{bare}").into())
            }
            _ => Ty::Unknown(Why::Name),
        }
    }

    /// A type or a namespace called `name` in file `u`.
    fn type_named(&self, u: u32, name: &str) -> Option<Ty> {
        let scope = &self.t.scopes[u as usize];
        let class = |full: &str| {
            let id = self.t.types.get(full).and_then(|t| self.nearest(t, u))?;
            Some(Ty::Class(id, none()))
        };
        for space in &scope.around {
            let full = format!("{space}.{name}");
            if let Some(ty) = class(&full) {
                return Some(ty);
            }
            if self.t.spaces.contains(full.as_str()) {
                return Some(Ty::Space(full.into()));
            }
        }
        if let Some((unit, ex)) = scope.aliases.get(name) {
            return Some(self.value(*unit, ex));
        }
        if let Some(ty) = class(name) {
            return Some(ty);
        }
        let using = scope.using.iter().map(|s| &**s);
        for space in using.chain(IMPLICIT.iter().copied()) {
            if let Some(ty) = class(&format!("{space}.{name}")) {
                return Some(ty);
            }
        }
        if self.t.spaces.contains(name) {
            return Some(Ty::Space(name.into()));
        }
        let root = |s: &Name| s.strip_prefix(name).is_some_and(|r| r.starts_with('.'));
        scope
            .foreign
            .iter()
            .any(root)
            .then(|| Ty::Space(name.into()))
    }

    // Classes.

    fn interface(&self, id: Id) -> bool {
        self.class(id).op == Op::Interface
    }

    fn line(&self, id: Id) -> Rc<Line> {
        if let Some(line) = self.lines.borrow().get(&id) {
            return line.clone();
        }
        let own = self.close(id, &[]);
        if !self.busy.borrow_mut().insert(id) {
            return Rc::new(Line {
                classes: vec![(id, own)],
                ..Line::default()
            });
        }
        let mut bases = Vec::new();
        let mut line = Line {
            classes: vec![(id, own)],
            ..Line::default()
        };
        let kind = self.class(id).op;
        for part in self.t.parts.get(&id).into_iter().flatten() {
            if kind == Op::Enum {
                break;
            }
            for base in &self.class(*part).bases {
                match self.value(part.unit, base) {
                    Ty::Obj(b, args) if b != id => {
                        if !bases.iter().any(|(c, _)| *c == b) {
                            bases.push((b, args));
                        }
                    }
                    Ty::Lib(name) | Ty::LibObj(name) => line.outside.push(name),
                    Ty::Obj(..) => {}
                    _ => line.unknown = true,
                }
            }
        }
        // The base class before the interfaces.
        bases.sort_by_key(|(b, _)| self.interface(*b));
        let mut above = Vec::new();
        for (base, args) in &bases {
            let theirs = self.line(*base);
            let names = self.vars(*base);
            for (class, their) in &theirs.classes {
                if !above.iter().any(|(c, _): &(Id, Args)| c == class) {
                    let args = their.iter().map(|t| subst(t, names, args)).collect();
                    above.push((*class, args));
                }
            }
            if !self.interface(*base) || kind == Op::Interface {
                line.outside.extend(theirs.outside.iter().cloned());
                line.unknown |= theirs.unknown;
            }
        }
        let root = match kind {
            Op::Enum => "System.Enum",
            Op::Alias => "System.MulticastDelegate",
            _ if self.class(id).value => "System.ValueType",
            _ => "System.Object",
        };
        let has_base = bases.iter().any(|(b, _)| !self.interface(*b));
        let mut roots = Vec::new();
        if !has_base {
            for name in [root, "System.Object"] {
                if let Some(root) = self.t.types.get(name).and_then(|t| self.framework(t)) {
                    if root != id {
                        for (c, args) in &self.line(root).classes {
                            if !above.iter().chain(&roots).any(|(a, _)| a == c) {
                                roots.push((*c, args.clone()));
                            }
                        }
                    }
                }
            }
        }
        above.extend(roots);
        let object = |id: &Id| &*self.class(*id).path == "System.Object";
        above.sort_by_key(|(c, _)| (self.interface(*c), object(c)));
        line.sure = 1 + above
            .iter()
            .filter(|(c, _)| !self.interface(*c) && !object(c))
            .count();
        line.classes.extend(above);
        self.busy.borrow_mut().remove(&id);
        let line = Rc::new(line);
        self.lines.borrow_mut().insert(id, line.clone());
        line
    }

    /// Arguments of class `owner` as seen from a value of type `of`.
    fn view(&self, of: &Ty, owner: Id) -> Option<Args> {
        match of {
            Ty::Obj(id, args) | Ty::Class(id, args) => {
                if *id == owner {
                    return Some(args.clone());
                }
                let line = self.line(*id);
                let (_, their) = line.classes.iter().find(|(c, _)| *c == owner)?;
                let names = self.vars(*id);
                Some(their.iter().map(|t| subst(t, names, args)).collect())
            }
            Ty::Array(of) => {
                let list = self.known("System.Collections.Generic.IList`1", &[(**of).clone()]);
                let list = matches!(list, Ty::Obj(..)).then(|| self.view(&list, owner));
                let array = self.native("Array");
                let read = self.known(
                    "System.Collections.Generic.IReadOnlyList`1",
                    &[(**of).clone()],
                );
                list.flatten()
                    .or_else(|| {
                        matches!(array, Ty::Obj(..))
                            .then(|| self.view(&array, owner))
                            .flatten()
                    })
                    .or_else(|| {
                        matches!(read, Ty::Obj(..))
                            .then(|| self.view(&read, owner))
                            .flatten()
                    })
            }
            Ty::Var(name) => self.bounds(name).iter().find_map(|b| self.view(b, owner)),
            _ => None,
        }
    }

    fn bounds(&self, var: &Name) -> Vec<Ty> {
        match self.t.bounds.get(var) {
            Some((unit, bounds)) => bounds
                .iter()
                .map(|b| self.value(*unit, b))
                .filter(|b| *b != Ty::Var(var.clone()))
                .collect(),
            None => Vec::new(),
        }
    }

    /// `where T : struct`
    fn copied(&self, var: &Name) -> bool {
        self.t.bounds.contains_key(var)
            && self
                .bounds(var)
                .iter()
                .any(|b| self.system(b) == Some("ValueType"))
    }

    /// Member `name` of `of`, extension methods aside.
    fn find(&self, of: &Ty, name: &str, invoked: bool) -> Option<Ty> {
        let (Ty::Obj(id, args) | Ty::Class(id, args)) = of else {
            return None;
        };
        let line = self.line(*id);
        let vars = self.vars(*id);
        let mut ids: Vec<Id> = Vec::new();
        for (class, their) in &line.classes {
            // What a class owes to its interfaces is reached through them alone.
            if self.interface(*class) && !self.interface(*id) {
                continue;
            }
            let bind = |ty: Ty| subst(&subst(&ty, self.vars(*class), their), vars, args);
            if let Some(more) = self.t.methods.get(class).and_then(|m| m.get(name)) {
                ids.extend(more);
                continue;
            }
            if !ids.is_empty() {
                continue;
            }
            let held = self
                .t
                .accessors
                .get(class)
                .and_then(|a| a.get(name))
                .map(|a| self.accessed(*a))
                .or_else(|| {
                    let (part, f) = self.t.fields.get(class)?.get(name)?;
                    Some(self.field(*part, *f))
                });
            if let Some(ty) = held {
                let ty = bind(ty);
                // `xs.Count()` next to a property `Count`.
                if invoked && !matches!(ty, Ty::Unknown(_) | Ty::Lib(_) | Ty::LibObj(_)) {
                    if self.delegate(&ty).is_none() {
                        continue;
                    }
                }
                return Some(ty);
            }
            if invoked {
                continue;
            }
            if let Some(inner) = self.t.nested.get(class).and_then(|n| n.get(name)) {
                let args = their.iter().map(|t| subst(t, vars, args)).collect();
                return Some(Ty::Class(*inner, args));
            }
        }
        (!ids.is_empty()).then(|| {
            Ty::Group(
                Group {
                    name: name.into(),
                    ids,
                    receiver: Some(of.clone()),
                    extension: false,
                    args: Vec::new(),
                }
                .into(),
            )
        })
    }

    /// Type of a property, from one of its accessors.
    fn accessed(&self, id: Id) -> Ty {
        let decl = self.function(id);
        if decl.annotated {
            return self.returned(id);
        }
        match decl.params.last().and_then(|p| p.ty.as_ref()) {
            Some(ty) => self.value(id.unit, ty),
            None => Ty::Unknown(Why::Expression),
        }
    }

    fn field(&self, class: Id, f: u32) -> Ty {
        self.once(&self.fields, (class, f), || {
            self.value(class.unit, &self.class(class).fields[f as usize].1)
        })
    }

    fn member(&self, u: u32, of: &Ty, name: &Name, invoked: bool) -> Ty {
        match of {
            Ty::Obj(id, _) | Ty::Class(id, _) => {
                if let Some(found) = self.find(of, name, invoked) {
                    return found;
                }
                // `a?.Count` is nullable, and we lost sight of it.
                if matches!(&**name, "Value" | "HasValue" | "GetValueOrDefault")
                    && self.class(*id).value
                {
                    let wrapped = self.known("System.Nullable`1", &[of.clone()]);
                    if let Some(found) = self.find(&wrapped, name, invoked) {
                        return found;
                    }
                }
                if let (true, Ty::Obj(..)) = (invoked, of) {
                    if let Some(found) = self.extended(u, of, name) {
                        return found;
                    }
                }
                if let (true, Ty::Class(..), Some(all)) = (invoked, of, self.t.added.get(name)) {
                    let ids: Vec<Id> = all
                        .iter()
                        .filter(|(_, _, space)| self.opened(u, space))
                        .filter(|(_, block, _)| {
                            let on = self
                                .class(*block)
                                .bases
                                .first()
                                .map(|b| self.value(block.unit, b));
                            matches!(on, Some(Ty::Obj(on, _)) if on == *id)
                        })
                        .map(|a| a.0)
                        .collect();
                    if !ids.is_empty() {
                        return Ty::Group(
                            Group {
                                name: name.clone(),
                                ids,
                                receiver: Some(of.clone()),
                                extension: false,
                                args: Vec::new(),
                            }
                            .into(),
                        );
                    }
                }
                let line = self.line(*id);
                match line.outside.as_slice() {
                    [_] if !line.unknown => Ty::Unknown(Why::LibraryResult),
                    [] if !line.unknown => Ty::Unknown(Why::Member),
                    _ => Ty::Unknown(Why::Mixed),
                }
            }
            Ty::Array(_) => {
                let array = self.native("Array");
                if let Some(found) = self.find(&array, name, invoked) {
                    return found;
                }
                match invoked.then(|| self.extended(u, of, name)).flatten() {
                    Some(found) => found,
                    None if matches!(array, Ty::LibObj(_)) => {
                        Ty::Lib(format!("System.Array.{name}").into())
                    }
                    None => Ty::Unknown(Why::Member),
                }
            }
            Ty::Var(var) => {
                let bounds = self.bounds(var);
                let object = self.native("Object");
                for bound in bounds.iter().chain([&object]) {
                    if let Some(found) = self.find(bound, name, invoked) {
                        return found;
                    }
                }
                if let Some(found) = invoked.then(|| self.extended(u, of, name)).flatten() {
                    return found;
                }
                match bounds
                    .iter()
                    .find(|b| matches!(b, Ty::Lib(_) | Ty::LibObj(_)))
                {
                    Some(bound) => self.member(u, bound, name, invoked),
                    None => Ty::Unknown(Why::Parameter),
                }
            }
            Ty::Tuple(parts) => {
                let at = parts.iter().position(|(n, _)| n == name).or_else(|| {
                    let i: usize = name.strip_prefix("Item")?.parse().ok()?;
                    i.checked_sub(1).filter(|i| *i < parts.len())
                });
                match at {
                    Some(i) => parts[i].1.clone(),
                    None => self
                        .find(&self.native("Object"), name, invoked)
                        .unwrap_or(Ty::Unknown(Why::Member)),
                }
            }
            Ty::Space(space) => {
                let full: Name = format!("{space}.{name}").into();
                if let Some(id) = self.t.types.get(&full).and_then(|t| self.nearest(t, u)) {
                    return Ty::Class(id, none());
                }
                let within = |s: &Name| {
                    s.strip_prefix(&*full)
                        .is_some_and(|r| r.is_empty() || r.starts_with('.'))
                };
                let scope = &self.t.scopes[u as usize];
                if self.t.spaces.contains(&full) || scope.foreign.iter().any(within) {
                    return Ty::Space(full);
                }
                Ty::Lib(full.split('`').next().unwrap_or(&full).into())
            }
            // Inherited, or an extension: only its own description would tell.
            Ty::LibObj(_) => match invoked.then(|| self.extended(u, of, name)).flatten() {
                Some(found) => found,
                None => Ty::Unknown(Why::LibraryResult),
            },
            Ty::Lib(class) => Ty::Lib(format!("{class}.{name}").into()),
            Ty::Unknown(why) => Ty::Unknown(*why),
            Ty::Group(_) | Ty::Lambda(_) => Ty::Unknown(Why::Value),
            Ty::Listed(_) => Ty::Unknown(Why::Expression),
            Ty::Null | Ty::Void | Ty::Never => Ty::Unknown(Why::Expression),
        }
    }

    fn nullable(&self, ty: &Ty) -> bool {
        matches!(ty, Ty::Obj(id, args) if args.len() == 1
            && &*self.class(*id).path == "System.Nullable")
    }

    /// Are the extensions of `space` in reach of file `u`?
    fn opened(&self, u: u32, space: &Name) -> bool {
        let scope = &self.t.scopes[u as usize];
        space.is_empty() || scope.around.contains(space) || scope.using.contains(space)
    }

    /// Extension methods `name` whose first parameter takes a `of`.
    fn extended(&self, u: u32, of: &Ty, name: &Name) -> Option<Ty> {
        let all = self.t.extensions.get(name)?;
        let fits = |id: &Id| {
            let decl = self.function(*id);
            let asks = &self.signature(*id)[0];
            let mut values = vec![None; decl.vars.len()];
            self.unify(asks, of, &decl.vars, &mut values);
            let free = values.iter().any(Option::is_none);
            let values = filled(values);
            let asks = subst(asks, &decl.vars, &values);
            let ok = self.converts(of, &asks);
            let sound = ok == Ok::Yes || ok == Ok::Maybe && !matches!(of, Ty::LibObj(_)) && free;
            sound && self.bounded(&decl.vars, &values)
        };
        for implicit in [false, true] {
            let ids: Vec<Id> = all
                .iter()
                .filter(|(_, space)| {
                    if implicit {
                        IMPLICIT.contains(&&**space)
                    } else {
                        self.opened(u, space)
                    }
                })
                .map(|e| e.0)
                .filter(fits)
                .collect();
            if !ids.is_empty() {
                return Some(Ty::Group(
                    Group {
                        name: name.clone(),
                        ids,
                        receiver: Some(of.clone()),
                        extension: true,
                        args: Vec::new(),
                    }
                    .into(),
                ));
            }
        }
        None
    }

    /// Do the inferred arguments respect the `where` clauses?
    fn bounded(&self, vars: &[Name], values: &[Ty]) -> bool {
        vars.iter().zip(values).all(|(var, value)| {
            vague(value)
                || self.bounds(var).iter().all(|bound| {
                    let bound = subst(bound, vars, values);
                    self.converts(value, &bound) != Ok::No
                })
        })
    }

    // Conversions.

    fn converts(&self, from: &Ty, to: &Ty) -> Ok {
        let all = |x: &Args, y: &Args, class: Id| {
            let mut out = Ok::Yes;
            let ways = &self.class(class).ways;
            // A class inside another one has more arguments than names.
            let skip = x.len().saturating_sub(ways.len());
            for (i, (x, y)) in x.iter().zip(y.iter()).enumerate() {
                let way = i.checked_sub(skip).and_then(|i| ways.get(i));
                if vague(x) || vague(y) {
                    out = Ok::Maybe;
                } else if !same(x, y) {
                    let value = |t: &Ty| matches!(t, Ty::Obj(id, _) if self.class(*id).value);
                    let fits = match way {
                        _ if value(x) || value(y) => Ok::No,
                        Some(Way::Out) => self.converts(x, y),
                        Some(Way::In) => self.converts(y, x),
                        _ => Ok::No,
                    };
                    match fits {
                        Ok::No => return Ok::No,
                        Ok::Maybe => out = Ok::Maybe,
                        Ok::Yes => {}
                    }
                }
            }
            out
        };
        match (from, to) {
            (Ty::Void, _) | (_, Ty::Void) => Ok::No,
            (Ty::Never, _) => Ok::Yes,
            (Ty::Unknown(_), _) | (_, Ty::Unknown(_)) => Ok::Maybe,
            _ if same(from, to) => Ok::Yes,
            (Ty::Lambda(f), Ty::Obj(..)) => match self.delegate(to) {
                Some((params, ret)) => self.lambda_fits(*f, &params, &ret),
                None if self.system(to) == Some("Delegate") => Ok::Yes,
                None => Ok::No,
            },
            (Ty::Group(group), Ty::Obj(..)) => match self.delegate(to) {
                Some((params, ret)) => self.group_fits(group, &params, &ret),
                None if self.system(to) == Some("Delegate") => Ok::Yes,
                None => Ok::No,
            },
            (Ty::Lambda(_) | Ty::Group(_), Ty::LibObj(_)) => Ok::Maybe,
            (Ty::Lambda(_) | Ty::Group(_) | Ty::Class(..) | Ty::Space(_) | Ty::Lib(_), _) => Ok::No,
            (Ty::Listed(parts), Ty::Obj(..) | Ty::Array(_)) => {
                if self.nullable(to) {
                    return match to {
                        Ty::Obj(_, args) => self.converts(from, &args[0]),
                        _ => Ok::No,
                    };
                }
                let want = match self.element(to) {
                    _ if self.system(to) == Some("String") => return Ok::No,
                    Ty::Unknown(Why::Expression) => return Ok::No,
                    want => want,
                };
                let constant = |t: &Ty| {
                    self.system(t) == Some("Int32")
                        && self.system(&want).is_some_and(|n| number(n).is_some())
                };
                let fits = parts.iter().map(|p| {
                    if constant(p) {
                        Ok::Yes
                    } else {
                        self.converts(p, &want)
                    }
                });
                fits.min_by_key(|ok| *ok as u8).unwrap_or(Ok::Yes)
            }
            (Ty::Listed(_), Ty::LibObj(_)) => Ok::Maybe,
            (Ty::Listed(_), _) => Ok::No,
            (Ty::Null, Ty::Obj(id, _)) => {
                if self.class(*id).value && !self.nullable(to) {
                    Ok::No
                } else {
                    Ok::Yes
                }
            }
            (Ty::Null, Ty::Tuple(_)) => Ok::No,
            (Ty::Null, _) => Ok::Yes,
            _ if self.system(to) == Some("Object") => Ok::Yes,
            (Ty::Obj(..), Ty::Obj(..))
                if self.nullable(from) && self.system(to) == Some("ValueType") =>
            {
                Ok::No
            }
            (Ty::Obj(..), Ty::Obj(_, wants)) if self.nullable(to) => self.converts(from, &wants[0]),
            (Ty::Obj(a, has), Ty::Obj(b, wants)) => {
                if a == b {
                    return all(has, wants, *b);
                }
                if let Some(seen) = self.view(from, *b) {
                    return all(&seen, wants, *b);
                }
                // The compiler writes that part of a record.
                if self.class(*a).op == Op::Record && self.system(to) == Some("IEquatable") {
                    return self.converts(from, &wants[0]);
                }
                if let (Some(x), Some(y)) = (self.system(from), self.system(to)) {
                    if number(x).is_some() && number(y).is_some() {
                        return if widens(x, y) { Ok::Yes } else { Ok::No };
                    }
                }
                if self.operator(from, to) {
                    return Ok::Yes;
                }
                let line = self.line(*a);
                if line.outside.is_empty() && !line.unknown {
                    Ok::No
                } else {
                    Ok::Maybe
                }
            }
            (Ty::Array(a), Ty::Array(b)) => {
                let value = |t: &Ty| matches!(t, Ty::Obj(id, _) if self.class(*id).value);
                if value(a) || value(b) {
                    if vague(a) || vague(b) {
                        Ok::Maybe
                    } else {
                        Ok::No
                    }
                } else {
                    self.converts(a, b)
                }
            }
            (Ty::Array(a), Ty::Obj(b, wants)) => {
                if let Some(seen) = self.view(from, *b) {
                    // `string[]` is an `IList<object>` too.
                    return match (wants.as_ref(), seen.as_ref()) {
                        ([want], [has]) if !vague(want) && !vague(has) => self.converts(
                            &Ty::Array(has.clone().into()),
                            &Ty::Array(want.clone().into()),
                        ),
                        _ => all(&seen, wants, *b),
                    };
                }
                let span = matches!(
                    self.system(to),
                    Some("Span" | "ReadOnlySpan" | "Memory" | "ReadOnlyMemory" | "ArraySegment")
                );
                match wants.first() {
                    Some(want) if span => {
                        if vague(want) || vague(a) {
                            Ok::Maybe
                        } else if same(a, want) {
                            Ok::Yes
                        } else {
                            Ok::No
                        }
                    }
                    _ => Ok::No,
                }
            }
            (Ty::Tuple(a), Ty::Tuple(b)) => {
                if a.len() != b.len() {
                    return Ok::No;
                }
                a.iter()
                    .zip(b.iter())
                    .map(|(a, b)| self.converts(&a.1, &b.1))
                    .min_by_key(|ok| *ok as u8)
                    .unwrap_or(Ok::Yes)
            }
            (Ty::Tuple(_), Ty::Obj(..)) if self.system(to) == Some("ValueType") => Ok::Yes,
            (Ty::Var(var), _) => {
                let mut out = Ok::No;
                for bound in self.bounds(var) {
                    match self.converts(&bound, to) {
                        Ok::Yes => return Ok::Yes,
                        Ok::Maybe => out = Ok::Maybe,
                        Ok::No => {}
                    }
                }
                out
            }
            (Ty::LibObj(_), Ty::Obj(..))
                if self.system(to).is_some_and(|n| number(n).is_some()) =>
            {
                Ok::No
            }
            (Ty::LibObj(a), Ty::LibObj(b)) => {
                if a == b {
                    Ok::Yes
                } else {
                    Ok::Maybe
                }
            }
            (Ty::LibObj(_), Ty::Obj(..)) | (_, Ty::LibObj(_)) => Ok::Maybe,
            _ => Ok::No,
        }
    }

    /// A conversion the class of one side declares.
    fn operator(&self, from: &Ty, to: &Ty) -> bool {
        for side in [from, to] {
            let Ty::Obj(id, args) = side else { continue };
            let Some(methods) = self.t.methods.get(id) else {
                continue;
            };
            for (name, ids) in methods {
                let conversion = name
                    .strip_prefix("operator ")
                    .is_some_and(|n| n.starts_with(|c: char| c.is_alphabetic() || c == '('));
                if !conversion || name.starts_with("operator true") {
                    continue;
                }
                for f in ids {
                    let vars = self.vars(*id);
                    let sign = self.signature(*f);
                    let Some(want) = sign.first() else { continue };
                    let want = subst(want, vars, args);
                    let give = subst(&self.returned(*f), vars, args);
                    if same(&give, to)
                        && (same(&want, from) || self.view(from, class_id(&want)).is_some())
                    {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Parameters and result of a delegate type.
    fn delegate(&self, ty: &Ty) -> Option<(Vec<Ty>, Ty)> {
        let Ty::Obj(id, args) = ty else { return None };
        let class = self.class(*id);
        if class.op != Op::Alias {
            return (&*class.path == "System.Linq.Expressions.Expression" && args.len() == 1)
                .then(|| self.delegate(&args[0]))
                .flatten();
        }
        let invoke = *self.t.methods.get(id)?.get("Invoke")?.first()?;
        let vars = self.vars(*id);
        let params = self
            .signature(invoke)
            .iter()
            .map(|t| subst(t, vars, args))
            .collect();
        Some((params, subst(&self.returned(invoke), vars, args)))
    }

    fn group_fits(&self, group: &Group, params: &[Ty], ret: &Ty) -> Ok {
        let skip = usize::from(group.extension);
        let mut out = Ok::No;
        for id in &group.ids {
            let sign = self.signature(*id);
            let vars = &self.function(*id).vars;
            if sign.len() != params.len() + skip {
                continue;
            }
            let class = self.t.owners.get(id).map_or(&[][..], |o| self.vars(*o));
            let mut fit = Ok::Yes;
            for (have, want) in params.iter().zip(&sign[skip..]) {
                fit = match self.converts(have, want) {
                    _ if mentions(want, vars) || mentions(want, class) => Ok::Maybe,
                    Ok::No => Ok::No,
                    ok if fit == Ok::Yes => ok,
                    _ => fit,
                };
                if fit == Ok::No {
                    break;
                }
            }
            let gives = self.returned(*id);
            fit = match (fit, &gives, ret) {
                (Ok::No, ..) => Ok::No,
                (_, Ty::Void, Ty::Void) => fit,
                (_, Ty::Void, _) | (_, _, Ty::Void) => Ok::No,
                _ if mentions(&gives, vars) || mentions(&gives, class) => Ok::Maybe,
                _ => match self.converts(&gives, ret) {
                    Ok::Yes => fit,
                    other => other,
                },
            };
            match fit {
                Ok::Yes => return Ok::Yes,
                Ok::Maybe => out = Ok::Maybe,
                Ok::No => {}
            }
        }
        out
    }

    fn lambda_fits(&self, f: Id, params: &[Ty], ret: &Ty) -> Ok {
        let decl = self.function(f);
        if decl.params.len() != params.len() {
            return Ok::No;
        }
        for (param, want) in decl.params.iter().zip(params) {
            if let Some(ty) = &param.ty {
                let ty = self.value(f.unit, ty);
                if !vague(&ty) && !vague(want) && !matches!(want, Ty::Var(_)) && !same(&ty, want) {
                    return Ok::No;
                }
            }
        }
        let silent = decl.ret == Ex::Lit(Op::Void);
        let wait = decl.flags & flag::ASYNC != 0;
        match (silent, ret) {
            (true, Ty::Void) => Ok::Yes,
            // `async () => { … }` gives a task without a value.
            (true, Ty::Obj(_, args)) if wait && args.is_empty() => Ok::Yes,
            (true, Ty::Unknown(_)) if wait => Ok::Maybe,
            (true, _) => Ok::No,
            _ => Ok::Yes,
        }
    }

    // Functions.

    fn signature(&self, id: Id) -> Rc<Vec<Ty>> {
        if let Some(found) = self.signs.borrow().get(&id) {
            return found.clone();
        }
        let types = self
            .function(id)
            .params
            .iter()
            .map(|p| match &p.ty {
                Some(ty) => self.value(id.unit, ty),
                None => Ty::Unknown(Why::Parameter),
            })
            .collect();
        let types = Rc::new(types);
        self.signs.borrow_mut().insert(id, Rc::clone(&types));
        types
    }

    fn returned(&self, id: Id) -> Ty {
        self.once(&self.returns, id, || {
            let decl = self.function(id);
            let ty = self.value(id.unit, &decl.ret);
            if decl.annotated || decl.flags & flag::ASYNC == 0 {
                return ty;
            }
            // An `async` lambda wraps what it returns.
            match ty {
                Ty::Void | Ty::Null => self.known("System.Threading.Tasks.Task", &[]),
                ty => self.known("System.Threading.Tasks.Task`1", &[ty]),
            }
        })
    }

    /// Type of parameter `i` of function `id`, where the lambda stands if it is one.
    fn parameter(&self, id: Id, i: u16) -> Ty {
        self.once(&self.given, (id, i), || {
            let decl = self.function(id);
            let Some(param) = decl.params.get(i as usize) else {
                return Ty::Unknown(Why::Parameter);
            };
            if let Some(ty) = &param.ty {
                return self.value(id.unit, ty);
            }
            let types = match &decl.wanted {
                Some(Ex::Want(site, at)) => self.wanted(id.unit, *site, *at),
                Some(ex) => vec![self.value(id.unit, ex)],
                None => vec![],
            };
            let mut out: Option<Ty> = None;
            for ty in types {
                let Some((params, _)) = self.delegate(&ty) else {
                    if let Ty::LibObj(_) | Ty::Unknown(Why::LibraryResult) = ty {
                        return Ty::Unknown(Why::LibraryResult);
                    }
                    continue;
                };
                let Some(one) = params.get(i as usize) else {
                    continue;
                };
                match &out {
                    Some(seen) if !same(seen, one) => return Ty::Unknown(Why::Mixed),
                    _ => out = Some(one.clone()),
                }
            }
            out.unwrap_or(Ty::Unknown(Why::Parameter))
        })
    }

    fn unify(&self, want: &Ty, have: &Ty, vars: &[Name], out: &mut [Option<Ty>]) {
        match (want, have) {
            (_, Ty::Unknown(_) | Ty::Null | Ty::Never | Ty::Void) => {}
            (Ty::Var(_), Ty::Listed(_)) => {}
            (Ty::Var(name), have) => {
                let Some(i) = vars.iter().position(|v| v == name) else {
                    return;
                };
                if matches!(
                    have,
                    Ty::Lambda(_) | Ty::Group(_) | Ty::Class(..) | Ty::Space(_) | Ty::Lib(_)
                ) {
                    return;
                }
                match &out[i] {
                    None => out[i] = Some(have.clone()),
                    // The wider of the two.
                    Some(seen) => {
                        if vague(seen) || !same(seen, have) && self.converts(seen, have) == Ok::Yes
                        {
                            out[i] = Some(have.clone());
                        }
                    }
                }
            }
            (Ty::Array(want), Ty::Array(have)) => self.unify(want, have, vars, out),
            (Ty::Array(want), Ty::Listed(parts)) => {
                parts.iter().for_each(|p| self.unify(want, p, vars, out))
            }
            (Ty::Obj(_, wants), Ty::Listed(parts)) => {
                if let [want] = &wants[..] {
                    parts.iter().for_each(|p| self.unify(want, p, vars, out))
                }
            }
            (Ty::Tuple(want), Ty::Tuple(have)) if want.len() == have.len() => want
                .iter()
                .zip(have.iter())
                .for_each(|(w, h)| self.unify(&w.1, &h.1, vars, out)),
            (Ty::Obj(class, wants), _) if !wants.is_empty() => {
                if self.nullable(want) && !self.nullable(have) {
                    return;
                }
                if let Some(seen) = self.view(have, *class) {
                    for (w, h) in wants.iter().zip(seen.iter()) {
                        self.unify(w, h, vars, out);
                    }
                    return;
                }
                // An array, a string or a span where a span is asked.
                if matches!(
                    self.system(want),
                    Some("Span" | "ReadOnlySpan" | "Memory" | "ReadOnlyMemory" | "ArraySegment")
                ) {
                    match have {
                        Ty::Array(of) => self.unify(&wants[0], of, vars, out),
                        Ty::Obj(_, args) if args.len() == 1 => {
                            self.unify(&wants[0], &args[0], vars, out)
                        }
                        _ if self.system(have) == Some("String") => {
                            self.unify(&wants[0], &self.native("Char"), vars, out)
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    /// `Box<T>` given a `Box<int?>`: `T` is that and nothing wider.
    fn exact(&self, want: &Ty, have: &Ty, vars: &[Name], out: &mut [Option<Ty>]) {
        let Ty::Obj(class, wants) = want else { return };
        let ways = &self.class(*class).ways;
        if wants.len() != ways.len() || self.nullable(want) {
            return;
        }
        let Some(seen) = self.view(have, *class) else {
            return;
        };
        for ((w, h), way) in wants.iter().zip(seen.iter()).zip(ways) {
            match w {
                Ty::Var(name) if *way == Way::None && !vague(h) => {
                    if let Some(i) = vars.iter().position(|v| v == name) {
                        out[i] = Some(h.clone());
                    }
                }
                _ => {}
            }
        }
    }

    /// Values of the type parameters of one candidate. Lambdas from number
    /// `upto` on are not looked into.
    fn infer(
        &self,
        fit: &Fit,
        given: &[Given<'_>],
        explicit: &[Ty],
        upto: usize,
    ) -> Vec<Option<Ty>> {
        let vars = &fit.names;
        let mut out: Vec<Option<Ty>> = vec![None; vars.len()];
        if explicit.len() == vars.len() {
            return explicit.iter().cloned().map(Some).collect();
        }
        for (want, given) in fit.raw.iter().zip(given) {
            if mentions(want, vars) {
                self.unify(want, &given.ty, vars, &mut out);
            }
        }
        for (want, given) in fit.raw.iter().zip(given) {
            if mentions(want, vars) {
                self.exact(want, &given.ty, vars, &mut out);
            }
        }
        for (i, (want, given)) in fit.raw.iter().zip(given).enumerate() {
            if i >= upto || !mentions(want, vars) {
                continue;
            }
            let (Ty::Lambda(_) | Ty::Group(_)) = &given.ty else {
                continue;
            };
            let Some((params, ret)) = self.delegate(want) else {
                continue;
            };
            match &given.ty {
                Ty::Lambda(f) => {
                    // Parameters written in full teach their types.
                    for (p, want) in self.function(*f).params.iter().zip(&params) {
                        if let Some(ty) = &p.ty {
                            self.unify(want, &self.value(f.unit, ty), vars, &mut out);
                        }
                    }
                    if mentions(&ret, vars) {
                        self.unify(&ret, &self.returned(*f), vars, &mut out);
                    }
                }
                Ty::Group(group) => {
                    let known: Vec<Ty> = params
                        .iter()
                        .map(|p| subst(p, vars, &filled(out.clone())))
                        .collect();
                    if let Some(id) = self.grouped(group, &known) {
                        let sign = self.signature(id);
                        let skip = usize::from(group.extension);
                        for (want, have) in params.iter().zip(&sign[skip..]) {
                            self.unify(want, have, vars, &mut out);
                        }
                        self.unify(&ret, &self.returned(id), vars, &mut out);
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// The method of `group` that takes these parameters.
    fn grouped(&self, group: &Group, params: &[Ty]) -> Option<Id> {
        let skip = usize::from(group.extension);
        let mut found = group.ids.iter().filter(|id| {
            let sign = self.signature(**id);
            sign.len() == params.len() + skip
                && params
                    .iter()
                    .zip(&sign[skip..])
                    .all(|(have, want)| self.converts(have, want) != Ok::No)
        });
        let first = *found.next()?;
        found
            .all(|id| same(&self.returned(*id), &self.returned(first)))
            .then_some(first)
    }

    /// Which parameter takes which argument, or `None` when the count is wrong.
    fn placed(&self, id: Id, group: &Group, given: &[Given<'_>]) -> Option<Fit> {
        let decl = self.function(id);
        if !group.args.is_empty() && group.args.len() != decl.vars.len() {
            return None;
        }
        let sign = self.signature(id);
        let count = sign.len();
        let variadic = decl.params.last().is_some_and(|p| p.variadic);
        let mut at = Vec::with_capacity(given.len());
        for (i, g) in given.iter().enumerate() {
            at.push(match g.name {
                Some(name) => decl.params.iter().position(|p| p.name == *name)?,
                None if i < count => i,
                None if variadic => count - 1,
                None => return None,
            });
        }
        let mut omitted = 0;
        for (i, param) in decl.params.iter().enumerate() {
            if !at.contains(&i) {
                if param.default.is_none() && !param.variadic {
                    return None;
                }
                omitted += 1;
            }
        }
        let on_last = at.iter().filter(|i| **i + 1 == count).count();
        let expanded = variadic && on_last != 1;
        let (names, values): (&[Name], Args) = match (self.t.owners.get(&id), &group.receiver) {
            (Some(owner), Some(receiver)) if !group.extension => (
                self.vars(*owner),
                self.view(receiver, *owner)
                    .unwrap_or_else(|| self.close(*owner, &[])),
            ),
            _ => (&[], none()),
        };
        let raw = at
            .iter()
            .map(|i| {
                let ty = subst(&sign[*i], names, &values);
                if expanded && *i + 1 == count {
                    self.element(&ty)
                } else {
                    ty
                }
            })
            .collect::<Vec<_>>();
        Some(Fit {
            id,
            asks: raw.clone(),
            raw,
            expanded,
            omitted,
            names: decl.vars.clone(),
            values: Vec::new(),
        })
    }

    /// Candidates of `group` that take `given`. `deep`: look into the lambdas.
    fn applicable(&self, ids: &[Id], group: &Group, given: &[Given<'_>], deep: bool) -> Vec<Fit> {
        let mut out = Vec::new();
        let on_class = matches!(group.receiver, Some(Ty::Class(..)));
        for id in ids {
            let decl = self.function(*id);
            if on_class && decl.flags & (flag::STATIC | flag::CONSTRUCTOR) == 0 {
                continue;
            }
            let Some(fit) = self.placed(*id, group, given) else {
                continue;
            };
            let mut tries = vec![fit];
            // `params` given one value: the array itself, or its only element.
            if decl.params.last().is_some_and(|p| p.variadic) && !tries[0].expanded {
                let last = decl.params.len() - 1;
                let mut other = tries[0].clone();
                other.expanded = true;
                for (i, g) in given.iter().enumerate() {
                    let at = match g.name {
                        Some(name) => decl.params.iter().position(|p| p.name == *name),
                        None => Some(i),
                    };
                    if at == Some(last) {
                        other.raw[i] = self.element(&other.raw[i]);
                    }
                }
                tries.push(other);
            }
            for mut fit in tries {
                let upto = if deep { usize::MAX } else { 0 };
                let values = self.infer(&fit, given, &group.args, upto);
                // Nothing says what `T` is, and nothing is unclear: not this one.
                if deep
                    && values.iter().any(Option::is_none)
                    && given.iter().all(|g| self.clear(&g.ty))
                {
                    continue;
                }
                let values = filled(values);
                fit.asks = fit
                    .raw
                    .iter()
                    .map(|t| subst(t, &fit.names, &values))
                    .collect();
                let fits = fit
                    .asks
                    .iter()
                    .zip(given)
                    .all(|(want, g)| self.takes(want, g, deep));
                if fits && self.bounded(&fit.names, &values) {
                    fit.values = values;
                    out.push(fit);
                    break;
                }
            }
        }
        out
    }

    fn clear(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Unknown(_) | Ty::Lib(_) | Ty::LibObj(_) | Ty::Group(_) => false,
            Ty::Lambda(f) => self.clear(&self.returned(*f)),
            Ty::Obj(id, args) => {
                let line = self.line(*id);
                line.outside.is_empty() && !line.unknown && args.iter().all(|t| self.clear(t))
            }
            Ty::Array(of) => self.clear(of),
            Ty::Tuple(parts) => parts.iter().all(|p| self.clear(&p.1)),
            Ty::Listed(parts) => parts.iter().all(|p| self.clear(p)),
            _ => true,
        }
    }

    fn takes(&self, want: &Ty, given: &Given<'_>, deep: bool) -> bool {
        if given.number
            && self
                .system(want)
                .is_some_and(|n| number(n).is_some() && n != "Char")
        {
            return true;
        }
        if self.converts(&given.ty, want) == Ok::No {
            return false;
        }
        if let (true, Ty::Lambda(f)) = (deep, &given.ty) {
            if let Some((_, ret)) = self.delegate(want) {
                let gives = self.returned(*f);
                return match (&gives, &ret) {
                    (Ty::Void, Ty::Void) => true,
                    (Ty::Void, _) => self.function(*f).flags & flag::ASYNC != 0,
                    (_, Ty::Void | Ty::Unknown(_)) => true,
                    _ => self.converts(&gives, &ret) != Ok::No,
                };
            }
        }
        true
    }

    /// Is type `a` a better place than `b` for this argument? `None`: cannot tell.
    fn better(&self, given: &Given<'_>, a: &Ty, b: &Ty) -> Option<std::cmp::Ordering> {
        use std::cmp::Ordering::*;
        if same(a, b) {
            return Some(Equal);
        }
        if let Ty::Lambda(f) = &given.ty {
            let (Some((pa, ra)), Some((pb, rb))) = (self.delegate(a), self.delegate(b)) else {
                // A delegate of its own before `Delegate`.
                return match (self.delegate(a), self.delegate(b)) {
                    (Some(_), None) => Some(Greater),
                    (None, Some(_)) => Some(Less),
                    _ => None,
                };
            };
            if pa.len() != pb.len() || !pa.iter().zip(&pb).all(|(a, b)| same(a, b)) {
                return None;
            }
            return match (&ra, &rb) {
                (Ty::Void, Ty::Void) => Some(Equal),
                (Ty::Void, _) => Some(Less),
                (_, Ty::Void) => Some(Greater),
                _ => {
                    let gives = Given {
                        name: None,
                        ty: self.returned(*f),
                        number: false,
                    };
                    self.better(&gives, &ra, &rb)
                }
            };
        }
        if matches!(given.ty, Ty::Unknown(_)) {
            return None;
        }
        if same(&given.ty, a) {
            return Some(Greater);
        }
        if same(&given.ty, b) {
            return Some(Less);
        }
        if vague(a) && vague(b) {
            return None;
        }
        // `[1, 2]` goes to a span rather than to an array.
        if let Ty::Listed(_) = given.ty {
            let span = |t: &Ty| matches!(self.system(t), Some("ReadOnlySpan" | "Span"));
            if span(a) != span(b) && !self.nullable(a) && !self.nullable(b) {
                return Some(if span(a) { Greater } else { Less });
            }
        }
        let (down, up) = (self.converts(a, b), self.converts(b, a));
        match (down, up) {
            (Ok::Yes, Ok::No | Ok::Maybe) => Some(Greater),
            (Ok::No | Ok::Maybe, Ok::Yes) => Some(Less),
            _ => {
                // Spans before the rest, signed numbers before unsigned ones.
                let read = |t: &Ty| self.system(t) == Some("ReadOnlySpan");
                let write = |t: &Ty| self.system(t) == Some("Span");
                if read(a) && write(b) || write(a) && read(b) {
                    return Some(if read(a) { Greater } else { Less });
                }
                let span = |t: &Ty| matches!(self.system(t), Some("ReadOnlySpan" | "Span"));
                let sign = |t: &Ty| self.system(t).and_then(number).map(|n| n.1);
                match (span(a), span(b), sign(a), sign(b)) {
                    (true, false, ..) => Some(Greater),
                    (false, true, ..) => Some(Less),
                    (_, _, Some(true), Some(false)) => Some(Greater),
                    (_, _, Some(false), Some(true)) => Some(Less),
                    _ => Some(Equal),
                }
            }
        }
    }

    /// Does candidate `a` beat `b`?
    fn beats(&self, u: u32, a: &Fit, b: &Fit, given: &[Given<'_>]) -> bool {
        use std::cmp::Ordering::*;
        let mut wins = false;
        for ((x, y), g) in a.asks.iter().zip(&b.asks).zip(given) {
            match self.better(g, x, y) {
                None | Some(Less) => return false,
                Some(Greater) => wins = true,
                Some(Equal) => {}
            }
        }
        if wins {
            return true;
        }
        let rank = |f: &Fit| (!f.names.is_empty(), f.expanded, f.omitted);
        match rank(a).cmp(&rank(b)) {
            Less => return true,
            Greater => return false,
            Equal => {}
        }
        // `params ReadOnlySpan<T>` before `params T[]`.
        let last = |f: &Fit| {
            f.expanded
                .then(|| self.signature(f.id).last().cloned())
                .flatten()
        };
        if let (Some(x), Some(y)) = (last(a), last(b)) {
            let array = |t: &Ty| matches!(t, Ty::Array(_));
            if array(&x) != array(&y) {
                return array(&y);
            }
        }
        let mut tighter = false;
        for (x, y) in a.raw.iter().zip(&b.raw) {
            match precise(x, y) {
                Less => return false,
                Greater => tighter = true,
                Equal => {}
            }
        }
        if tighter {
            return true;
        }
        // Declared twice: for two frameworks, or by two projects.
        let (x, y) = (self.signature(a.id), self.signature(b.id));
        let twins = x.len() == y.len()
            && x.iter()
                .zip(y.iter())
                .all(|(x, y)| same(x, y) || !self.function(a.id).vars.is_empty());
        if !twins {
            return false;
        }
        let unit = |f: &Fit| &self.units[f.id.unit as usize];
        if unit(a).library && unit(b).library {
            return a.id < b.id;
        }
        let near = |f: &Fit| shared(&self.units[u as usize].path, &unit(f).path);
        unit(b).library && !unit(a).library || near(a) > near(b)
    }

    /// Does each argument fit for sure?
    fn certain(&self, fit: &Fit, given: &[Given<'_>]) -> bool {
        fit.asks
            .iter()
            .zip(&fit.raw)
            .zip(given)
            .all(|((want, raw), g)| {
                matches!(raw, Ty::Var(_)) || g.number || self.converts(&g.ty, want) == Ok::Yes
            })
    }

    /// The best of those that remain, now that the others are gone.
    fn best_known(&self, u: u32, fits: Vec<Fit>, given: &[Given<'_>]) -> Vec<Fit> {
        let best = (0..fits.len()).find(|i| {
            (0..fits.len()).all(|j| *i == j || self.beats(u, &fits[*i], &fits[j], given))
        });
        match best {
            Some(i) => vec![fits[i].clone()],
            None => fits,
        }
    }

    fn best(&self, u: u32, fits: Vec<Fit>, given: &[Given<'_>]) -> Vec<Fit> {
        if fits.len() < 2 {
            return fits;
        }
        if let Some(i) = (0..fits.len())
            .find(|i| (0..fits.len()).all(|j| *i == j || self.beats(u, &fits[*i], &fits[j], given)))
        {
            // Not over one that fits for sure, when this one may not fit.
            let doubt = |f: &Fit| {
                f.asks.iter().zip(given).any(|(want, g)| {
                    !matches!(g.ty, Ty::Unknown(_) | Ty::Lambda(_) | Ty::Group(_))
                        && !vague(want)
                        && self.converts(&g.ty, want) == Ok::Maybe
                })
            };
            if !doubt(&fits[i]) || fits.iter().all(doubt) {
                return vec![fits[i].clone()];
            }
            return fits
                .iter()
                .enumerate()
                .filter(|(j, f)| *j == i || !doubt(f))
                .map(|(_, f)| f.clone())
                .collect();
        }
        let beaten = |f: &Fit| {
            fits.iter()
                .any(|other| other.id != f.id && self.beats(u, other, f, given))
        };
        let mut left: Vec<Fit> = fits.iter().filter(|f| !beaten(f)).cloned().collect();
        if left.is_empty() {
            return fits;
        }
        // An argument of unknown type (`Resources.Text`): a string rather than a
        // class of the framework that the repository never names.
        for (i, g) in given.iter().enumerate() {
            let string = |f: &Fit| self.system(&f.asks[i]) == Some("String");
            if left.len() < 2 || !matches!(g.ty, Ty::Unknown(_)) || !left.iter().any(string) {
                continue;
            }
            left.retain(|f| match &f.asks[i] {
                Ty::Obj(id, _) => {
                    let class = self.class(*id);
                    let known = self.units[id.unit as usize].library
                        && !matches!(class.op, Op::Interface | Op::Alias)
                        && !self.t.written.contains(&class.name);
                    string(f) || !known || matches!(&*class.path, "System.Object" | "System.Char")
                }
                _ => true,
            });
        }
        if left.len() == 1 {
            left
        } else {
            self.best_known(u, left, given)
        }
    }

    fn given<'e>(&self, u: u32, group: &Group, args: &'e [Arg]) -> Vec<Given<'e>> {
        let receiver = group.receiver.iter().filter(|_| group.extension);
        receiver
            .map(|ty| Given {
                name: None,
                ty: ty.clone(),
                number: false,
            })
            .chain(args.iter().map(|a| Given {
                name: a.name.as_ref(),
                ty: match &a.value {
                    // The call decides, not the argument.
                    Ex::Want(..) => Ty::Unknown(Why::Expression),
                    ex => self.value(u, ex),
                },
                number: a.value == Ex::Lit(Op::Int),
            }))
            .collect()
    }

    /// The methods that remain for call `site`, before (`rough`) or after its
    /// lambdas have been read.
    fn choose(&self, u: u32, site: u32, deep: bool) -> Rc<Vec<Fit>> {
        let memo = if deep { &self.sure } else { &self.rough };
        if let Some(found) = memo.borrow().get(&(u, site)) {
            return found.clone().unwrap_or_default();
        }
        memo.borrow_mut().insert((u, site), None);
        let out = Rc::new(self.chosen(u, site, deep));
        memo.borrow_mut().insert((u, site), Some(Rc::clone(&out)));
        out
    }

    fn chosen(&self, u: u32, site: u32, deep: bool) -> Vec<Fit> {
        let call = &self.units[u as usize].calls[site as usize];
        let callee = self.callee(u, site);
        let Some(group) = self.group(u, call, &callee) else {
            return Vec::new();
        };
        let given = self.given(u, &group, &call.args);
        let (group, over) = self.originals(group);
        let mut at = 0;
        while at < group.ids.len() {
            // The nearest class with a method that fits has the last word.
            let owner = self.t.owners.get(&group.ids[at]);
            let end = if group.extension {
                group.ids.len()
            } else {
                group.ids[at..]
                    .iter()
                    .position(|i| self.t.owners.get(i) != owner)
                    .map_or(group.ids.len(), |n| at + n)
            };
            let fits = self.applicable(&group.ids[at..end], &group, &given, deep);
            if !fits.is_empty() {
                let first = |f: &Fit| self.function(f.id).priority;
                let sure = fits.iter().filter(|f| self.certain(f, &given));
                let least = sure.map(first).max().unwrap_or(i8::MIN);
                let fits: Vec<Fit> = fits.into_iter().filter(|f| first(f) >= least).collect();
                if fits.iter().any(|f| first(f) != first(&fits[0])) {
                    // One goes first if it fits, which nothing tells.
                    return fits;
                }
                let rough = !deep && given.iter().any(|g| matches!(g.ty, Ty::Lambda(_)));
                let mut fits = if rough {
                    fits
                } else {
                    self.best(u, fits, &given)
                };
                for fit in &mut fits {
                    if let Some((_, by)) = over.iter().find(|(of, _)| *of == fit.id) {
                        fit.id = *by;
                        fit.names = self.function(*by).vars.clone();
                    }
                }
                return fits;
            }
            at = end;
        }
        if !group.extension && !call.new {
            if let Some(receiver @ (Ty::Obj(..) | Ty::Var(_))) = &group.receiver {
                if let Some(Ty::Group(more)) = self.extended(u, receiver, &group.name) {
                    let more = Group {
                        args: group.args.clone(),
                        ..(*more).clone()
                    };
                    let given = self.given(u, &more, &call.args);
                    let fits = self.applicable(&more.ids, &more, &given, deep);
                    if !fits.is_empty() {
                        return self.best(u, fits, &given);
                    }
                }
            }
        }
        // Our idea of the conversions is not complete: the count may be enough.
        let mut fits: Vec<Fit> = Vec::new();
        for id in &group.ids {
            if let Some(mut fit) = self.placed(*id, &group, &given) {
                fit.values = filled(self.infer(&fit, &given, &group.args, 0));
                let hidden = fits.iter().any(|f| {
                    let (a, b) = (self.signature(f.id), self.signature(*id));
                    a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| same(a, b))
                });
                if !hidden {
                    if let Some((_, by)) = over.iter().find(|(of, _)| of == id) {
                        fit.id = *by;
                        fit.names = self.function(*by).vars.clone();
                    }
                    fits.push(fit);
                }
            }
        }
        fits
    }

    /// An `override` is no candidate: the method it replaces is, where that one
    /// was declared, and gives way to the nearest override once chosen.
    fn originals(&self, mut group: Group) -> (Group, Vec<(Id, Id)>) {
        let mut over: Vec<(Id, Id)> = Vec::new();
        if group.extension || !group.ids.iter().any(|i| self.function(*i).overrides) {
            return (group, over);
        }
        let ids = group.ids.clone();
        group.ids.retain(|id| {
            let decl = self.function(*id);
            if !decl.overrides {
                return true;
            }
            let own = self.signature(*id);
            let at = ids.iter().position(|i| i == id).unwrap_or(0);
            let original = ids[at..].iter().find(|other| {
                let theirs = self.signature(**other);
                let there = self.function(**other);
                if there.overrides
                    || there.vars.len() != decl.vars.len()
                    || own.len() != theirs.len()
                {
                    return false;
                }
                let (Some(class), Some(base)) = (self.t.owners.get(id), self.t.owners.get(other))
                else {
                    return false;
                };
                let of = Ty::Obj(*class, self.close(*class, &[]));
                let args = self.view(&of, *base).unwrap_or_else(none);
                let vars: Vec<Ty> = decl.vars.iter().cloned().map(Ty::Var).collect();
                own.iter().zip(theirs.iter()).all(|(a, b)| {
                    same(
                        a,
                        &subst(&subst(b, self.vars(*base), &args), &there.vars, &vars),
                    )
                })
            });
            match original {
                Some(of) => {
                    if !over.iter().any(|(o, _)| o == of) {
                        over.push((*of, *id));
                    }
                    false
                }
                None => true,
            }
        });
        (group, over)
    }

    /// The methods or constructors behind what a call names.
    fn group(&self, u: u32, call: &CallSite, callee: &Ty) -> Option<Group> {
        match callee {
            Ty::Group(group) => Some((**group).clone()),
            Ty::Class(id, args) | Ty::Obj(id, args)
                if call.new || matches!(call.callee, Ex::This(_) | Ex::Super(_)) =>
            {
                let ids = self.t.makers.get(id)?;
                let here = call.caller.map(|f| Id { unit: u, item: f });
                let itself = matches!(call.callee, Ex::This(_));
                Some(Group {
                    name: "".into(),
                    ids: ids
                        .iter()
                        .copied()
                        .filter(|i| !itself || Some(*i) != here)
                        .collect(),
                    receiver: Some(Ty::Obj(*id, args.clone())),
                    extension: false,
                    args: Vec::new(),
                })
            }
            _ => None,
        }
    }

    fn callee(&self, u: u32, site: u32) -> Ty {
        self.once(&self.callees, (u, site), || {
            let call = &self.units[u as usize].calls[site as usize];
            self.called(u, &call.callee, call.new)
        })
    }

    fn called(&self, u: u32, ex: &Ex, new: bool) -> Ty {
        match ex {
            Ex::Member(of, name) if !new => {
                let of = self.value(u, of);
                self.member(u, &of, name, true)
            }
            Ex::Within(c, name, false) if !new => self.name(u, *c, name, false, true),
            Ex::Given(what, args) if !new => {
                let args: Vec<Ty> = args.iter().map(|a| self.value(u, a)).collect();
                match self.called(u, what, false) {
                    Ty::Group(group) => Ty::Group(
                        Group {
                            args,
                            ..(*group).clone()
                        }
                        .into(),
                    ),
                    other => other,
                }
            }
            _ => self.value(u, ex),
        }
    }

    /// Types that the methods which remain ask for argument `at`.
    fn wanted(&self, u: u32, site: u32, at: u16) -> Vec<Ty> {
        // `f(a ? new() : new())`: the argument asks for itself.
        if !self.asked.borrow_mut().insert((u, site, at)) {
            return vec![];
        }
        let types = self.asks(u, site, at);
        self.asked.borrow_mut().remove(&(u, site, at));
        types
    }

    fn asks(&self, u: u32, site: u32, at: u16) -> Vec<Ty> {
        let call = &self.units[u as usize].calls[site as usize];
        let callee = self.callee(u, site);
        let Some(group) = self.group(u, call, &callee) else {
            return match (&callee, self.delegate(&callee)) {
                (_, Some((params, _))) => params.get(at as usize).cloned().into_iter().collect(),
                (Ty::Lib(_) | Ty::LibObj(_), _) => vec![Ty::Unknown(Why::LibraryResult)],
                _ => vec![],
            };
        };
        let fits = self.choose(u, site, false);
        let extension = fits
            .first()
            .is_some_and(|f| f.raw.len() == call.args.len() + 1);
        let group = Group { extension, ..group };
        let given = self.given(u, &group, &call.args);
        let i = at as usize + usize::from(extension);
        fits.iter()
            .filter_map(|fit| {
                let want = fit.raw.get(i)?;
                let values = filled(self.infer(fit, &given, &group.args, i));
                Some(subst(want, &fit.names, &values))
            })
            .collect()
    }

    fn result(&self, fit: &Fit, group: &Group) -> Ty {
        let mut ty = self.returned(fit.id);
        if let (Some(owner), Some(receiver)) = (self.t.owners.get(&fit.id), &group.receiver) {
            let vars = self.vars(*owner);
            if !group.extension && !vars.is_empty() {
                if let Some(args) = self.view(receiver, *owner) {
                    ty = subst(&ty, vars, &args);
                }
            }
        }
        subst(&ty, &fit.names, &fit.values)
    }

    fn site(&self, u: u32, site: u32) -> Ty {
        self.once(&self.sites, (u, site), || {
            let call = &self.units[u as usize].calls[site as usize];
            let callee = self.callee(u, site);
            match &callee {
                _ if call.new => self.instance(callee),
                Ty::Group(group) => {
                    let fits = self.choose(u, site, true);
                    let mut out: Option<Ty> = None;
                    for fit in fits.iter() {
                        let ty = self.result(fit, group);
                        match &out {
                            Some(seen) if !same(seen, &ty) => return Ty::Unknown(Why::Mixed),
                            _ => out = Some(ty),
                        }
                    }
                    out.unwrap_or(Ty::Unknown(Why::Expression))
                }
                Ty::Obj(..) => match self.delegate(&callee) {
                    Some((_, ret)) => ret,
                    None => Ty::Unknown(Why::Value),
                },
                Ty::Lib(_) | Ty::LibObj(_) => Ty::Unknown(Why::LibraryResult),
                Ty::Unknown(why) => Ty::Unknown(*why),
                _ => Ty::Unknown(Why::Value),
            }
        })
    }

    // Values.

    fn instance(&self, class: Ty) -> Ty {
        match class {
            Ty::Class(id, args) => Ty::Obj(id, self.close(id, &args)),
            Ty::Lib(name) => Ty::LibObj(name),
            other => other,
        }
    }

    fn element(&self, of: &Ty) -> Ty {
        match of {
            Ty::Array(of) => (**of).clone(),
            Ty::Obj(id, _) => {
                for name in [
                    "System.Collections.Generic.IEnumerable`1",
                    "System.Collections.Generic.IAsyncEnumerable`1",
                ] {
                    if let Ty::Obj(list, _) = self.known(name, &[]) {
                        if let Some(args) = self.view(of, list) {
                            return args[0].clone();
                        }
                    }
                }
                for name in ["GetEnumerator", "GetAsyncEnumerator"] {
                    if let Some(Ty::Group(group)) = self.find(of, name, true) {
                        let ty = self.plain(&group);
                        if let Some(ty) = self.find(&ty, "Current", false) {
                            return ty;
                        }
                    }
                }
                let line = self.line(*id);
                Ty::Unknown(if line.outside.is_empty() {
                    Why::Expression
                } else {
                    Why::LibraryResult
                })
            }
            Ty::Var(var) => match self.bounds(var).first() {
                Some(bound) => self.element(bound),
                None => Ty::Unknown(Why::Parameter),
            },
            Ty::Lib(_) | Ty::LibObj(_) => Ty::Unknown(Why::LibraryResult),
            Ty::Unknown(why) => Ty::Unknown(*why),
            _ => Ty::Unknown(Why::Expression),
        }
    }

    /// Result of the first method of `group`, called without argument.
    fn plain(&self, group: &Group) -> Ty {
        let id = group
            .ids
            .iter()
            .find(|i| self.function(**i).params.is_empty())
            .or(group.ids.first());
        let Some(id) = id else {
            return Ty::Unknown(Why::Expression);
        };
        let fit = Fit {
            id: *id,
            asks: Vec::new(),
            raw: Vec::new(),
            expanded: false,
            omitted: 0,
            names: Vec::new(),
            values: Vec::new(),
        };
        self.result(&fit, group)
    }

    fn indexed(&self, u: u32, of: &Ty) -> Ty {
        match of {
            Ty::Array(of) => (**of).clone(),
            Ty::Obj(..) => match self.find(of, "this[]", false) {
                Some(ty) => ty,
                None if self.nullable(of) => match of {
                    Ty::Obj(_, args) => self.indexed(u, &args[0]),
                    _ => Ty::Unknown(Why::Expression),
                },
                None => {
                    let found = self.member(u, of, &"this[]".into(), false);
                    match found {
                        Ty::Lib(_) => Ty::Unknown(Why::LibraryResult),
                        Ty::Unknown(why) => Ty::Unknown(why),
                        _ => Ty::Unknown(Why::Expression),
                    }
                }
            },
            Ty::Var(var) => match self.bounds(var).first() {
                Some(bound) => self.indexed(u, bound),
                None => Ty::Unknown(Why::Parameter),
            },
            Ty::Lib(_) | Ty::LibObj(_) => Ty::Unknown(Why::LibraryResult),
            Ty::Unknown(why) => Ty::Unknown(*why),
            _ => Ty::Unknown(Why::Expression),
        }
    }

    /// Part `i` of `var (a, b) = x`.
    fn part(&self, of: &Ty, i: usize) -> Ty {
        let missing = Ty::Unknown(Why::Expression);
        match of {
            Ty::Tuple(parts) => parts.get(i).map_or(missing, |p| p.1.clone()),
            Ty::Obj(id, args) => {
                if &*self.class(*id).path == "System.Collections.Generic.KeyValuePair" {
                    return args.get(i).cloned().unwrap_or(missing);
                }
                if let Some(Ty::Group(group)) = self.find(of, "Deconstruct", true) {
                    if let [one] = group.ids.as_slice() {
                        let ty = self.signature(*one).get(i).cloned().unwrap_or(missing);
                        return subst(&ty, self.vars(*id), args);
                    }
                }
                if self.class(*id).op == Op::Record {
                    let maker = self.t.makers.get(id).and_then(|m| m.first());
                    let ty = maker.and_then(|m| self.signature(*m).get(i).cloned());
                    return ty.map_or(missing, |t| subst(&t, self.vars(*id), args));
                }
                missing
            }
            Ty::Unknown(why) => Ty::Unknown(*why),
            Ty::LibObj(_) => Ty::Unknown(Why::LibraryResult),
            _ => missing,
        }
    }

    fn awaited(&self, u: u32, of: &Ty) -> Ty {
        match of {
            Ty::Obj(..) => match self.member(u, of, &"GetAwaiter".into(), true) {
                Ty::Group(group) => {
                    let waiter = if group.extension {
                        let decl = &group.ids[0];
                        self.returned(*decl)
                    } else {
                        self.plain(&group)
                    };
                    match self.find(&waiter, "GetResult", true) {
                        Some(Ty::Group(group)) => self.plain(&group),
                        _ => Ty::Unknown(Why::Expression),
                    }
                }
                Ty::Lib(_) => Ty::Unknown(Why::LibraryResult),
                Ty::Unknown(why) => Ty::Unknown(why),
                _ => Ty::Unknown(Why::Expression),
            },
            Ty::Lib(_) | Ty::LibObj(_) => Ty::Unknown(Why::LibraryResult),
            Ty::Unknown(why) => Ty::Unknown(*why),
            _ => Ty::Unknown(Why::Expression),
        }
    }

    /// The one type that takes all of `parts`.
    fn common(&self, parts: Vec<Ty>) -> Ty {
        let null = parts.contains(&Ty::Null);
        let real: Vec<&Ty> = parts
            .iter()
            .filter(|t| !matches!(t, Ty::Null | Ty::Never))
            .collect();
        let Some(first) = real.first() else {
            return if null { Ty::Null } else { Ty::Never };
        };
        let known: Vec<&&Ty> = real.iter().filter(|t| !vague(t)).collect();
        let found = known.iter().find(|to| {
            real.iter()
                .all(|from| same(from, to) || self.converts(from, to) == Ok::Yes)
        });
        let ty = match found {
            Some(ty) => (***ty).clone(),
            None if real.len() == 1 => (*first).clone(),
            None => {
                return match real.iter().find(|t| matches!(t, Ty::Unknown(_))) {
                    Some(ty) => (*ty).clone(),
                    None => Ty::Unknown(Why::Mixed),
                }
            }
        };
        match &ty {
            Ty::Obj(id, _) if null && self.class(*id).value && !self.nullable(&ty) => {
                self.known("System.Nullable`1", &[ty])
            }
            Ty::Tuple(_) if null => self.known("System.Nullable`1", &[ty]),
            Ty::Var(var) if null && self.copied(var) => self.known("System.Nullable`1", &[ty]),
            _ => ty,
        }
    }

    fn operation(&self, op: Op, left: Ty, right: Ty) -> Ty {
        if op == Op::Nullish {
            let left = match &left {
                Ty::Obj(_, args) if self.nullable(&left) => args[0].clone(),
                _ => left,
            };
            return match (&left, &right) {
                (Ty::Unknown(_), Ty::Never | Ty::Null) => left,
                _ => self.common(vec![left, right]),
            };
        }
        let (a, b) = (self.system(&left), self.system(&right));
        if op == Op::Add && (a == Some("String") || b == Some("String")) {
            return self.native("String");
        }
        if let (Some(x), Some(y)) = (a.and_then(number), b.and_then(number)) {
            if matches!(op, Op::Shl | Op::Shr | Op::UShr) {
                return if x.0 < 3 { self.native("Int32") } else { left };
            }
            let wide = if x.0 >= y.0 { (x, left) } else { (y, right) };
            return if wide.0 .0 < 3 {
                self.native("Int32")
            } else {
                wide.1
            };
        }
        let sign = match op {
            Op::Add => "operator +",
            Op::Sub => "operator -",
            Op::Mul => "operator *",
            Op::Div => "operator /",
            Op::Mod => "operator %",
            Op::BitAnd => "operator &",
            Op::BitOr => "operator |",
            Op::BitXor => "operator ^",
            _ => "",
        };
        for side in [&left, &right] {
            let Some(Ty::Group(group)) = self.find(side, sign, true) else {
                continue;
            };
            let mut found: Vec<Ty> = Vec::new();
            for id in &group.ids {
                let sign = self.signature(*id);
                let [x, y] = sign.as_slice() else { continue };
                if self.converts(&left, x) != Ok::No && self.converts(&right, y) != Ok::No {
                    let ty = self.returned(*id);
                    if !found.contains(&ty) {
                        found.push(ty);
                    }
                }
            }
            if let [one] = found.as_slice() {
                return one.clone();
            }
        }
        match (&left, &right) {
            (Ty::Unknown(_), _) => left,
            (_, Ty::Unknown(_)) if a.and_then(number).is_some() => right,
            _ => left,
        }
    }

    fn value(&self, u: u32, ex: &Ex) -> Ty {
        if self.depth.get() >= MAX_DEPTH {
            return Ty::Unknown(Why::Deep);
        }
        self.depth.set(self.depth.get() + 1);
        let ty = stacker::maybe_grow(128 * 1024, 2 * 1024 * 1024, || self.evaluate(u, ex));
        self.depth.set(self.depth.get() - 1);
        ty
    }

    fn evaluate(&self, u: u32, ex: &Ex) -> Ty {
        let id = |item: u32| Id { unit: u, item };
        match ex {
            Ex::Within(c, name, true) => {
                let nested = self.name(u, *c, name, true, false);
                if let Ty::Unknown(_) | Ty::Lib(_) = nested {
                    if let Some(ty) = self.type_named(u, name) {
                        return ty;
                    }
                }
                nested
            }
            Ex::Within(c, name, false) => self.name(u, *c, name, false, false),
            Ex::Lit(op) => match op {
                Op::Null => Ty::Null,
                Op::Void => Ty::Void,
                Op::None => Ty::Never,
                Op::Str => self.native("String"),
                Op::Char => self.native("Char"),
                Op::Int => self.native("Int32"),
                Op::Float => self.native("Double"),
                Op::Bool => self.native("Boolean"),
                Op::Bytes => self.known("System.ReadOnlySpan`1", &[self.native("Byte")]),
                _ => Ty::Unknown(Why::Expression),
            },
            Ex::This(f) => match self.t.owners.get(&id(*f)) {
                Some(class) => Ty::Obj(*class, self.close(*class, &[])),
                None => Ty::Unknown(Why::Expression),
            },
            Ex::Super(f) => {
                let Some(class) = self.t.owners.get(&id(*f)) else {
                    return Ty::Unknown(Why::Expression);
                };
                let line = self.line(*class);
                match (line.outside.as_slice(), line.unknown) {
                    ([], false) => {}
                    // The base class comes before what is out of reach.
                    _ if line.sure > 1 => {}
                    ([one], false) => return Ty::LibObj(one.clone()),
                    _ => return Ty::Unknown(Why::Mixed),
                }
                match line.classes.get(1) {
                    Some((base, args)) => Ty::Obj(*base, args.clone()),
                    None => Ty::LibObj("System.Object".into()),
                }
            }
            Ex::Param(f, i) => self.parameter(id(*f), *i),
            Ex::Function(f) => {
                if self.function(id(*f)).flags & flag::LAMBDA != 0 {
                    return Ty::Lambda(id(*f));
                }
                Ty::Group(
                    Group {
                        name: self.function(id(*f)).name.clone(),
                        ids: vec![id(*f)],
                        receiver: None,
                        extension: false,
                        args: Vec::new(),
                    }
                    .into(),
                )
            }
            Ex::Class(c) => {
                let class = self.t.whole(id(*c));
                Ty::Class(class, self.close(class, &[]))
            }
            // `global::Name`
            Ex::Import(name, None) => match self.t.types.get(name).and_then(|t| self.nearest(t, u))
            {
                Some(class) => Ty::Class(class, none()),
                None => Ty::Space(name.clone()),
            },
            // A class of the framework, by its full name.
            Ex::Import(space, Some(name)) => {
                match self
                    .t
                    .types
                    .get(format!("{space}.{name}").as_str())
                    .and_then(|t| self.framework(t))
                {
                    Some(class) => Ty::Class(class, none()),
                    None => {
                        let bare = name.split('`').next().unwrap_or(name);
                        Ty::Lib(format!("{space}.{bare}").into())
                    }
                }
            }
            Ex::Member(of, name) => {
                let base = self.value(u, of);
                let found = self.member(u, &base, name, false);
                // `Color Color`: the property hides the type it is named after.
                if let (Ty::Unknown(Why::Member), Ex::Within(c, n, false)) = (&found, &**of) {
                    let class = self.value(u, &Ex::Within(*c, n.clone(), true));
                    if matches!(class, Ty::Class(..)) {
                        return self.member(u, &class, name, false);
                    }
                }
                found
            }
            Ex::Site(site) => self.site(u, *site),
            Ex::Want(site, at) => {
                let types = self.wanted(u, *site, *at);
                match types.split_first() {
                    Some((first, rest)) if rest.iter().all(|t| same(t, first)) => first.clone(),
                    Some(_) => Ty::Unknown(Why::Mixed),
                    None => Ty::Unknown(Why::Expression),
                }
            }
            Ex::Given(of, args) => {
                let args = args.iter().map(|a| self.value(u, a));
                match self.value(u, of) {
                    Ty::Class(id, outer) => {
                        let count = self.vars(id).len();
                        let args: Vec<Ty> = outer.iter().cloned().chain(args).collect();
                        Ty::Class(id, args[args.len().saturating_sub(count)..].into())
                    }
                    Ty::Group(group) => Ty::Group(
                        Group {
                            args: args.collect(),
                            ..(*group).clone()
                        }
                        .into(),
                    ),
                    other => other,
                }
            }
            Ex::Inst(of, _) => {
                let class = self.value(u, of);
                self.instance(class)
            }
            Ex::Var(name) => Ty::Var(name.clone()),
            Ex::Index(of, at) => {
                let of = self.value(u, of);
                match at {
                    Some(i) => self.part(&of, *i as usize),
                    None => self.indexed(u, &of),
                }
            }
            Ex::Elem(of) => {
                let of = self.value(u, of);
                self.element(&of)
            }
            Ex::Await(of) => {
                let of = self.value(u, of);
                self.awaited(u, &of)
            }
            // `a?.b`: `a` is not null.
            Ex::Unwrap(of) => match self.value(u, of) {
                Ty::Obj(id, args) if self.nullable(&Ty::Obj(id, args.clone())) => args[0].clone(),
                other => other,
            },
            Ex::Seq(Op::SetOf, parts) => {
                Ty::Listed(parts.iter().map(|p| self.value(u, p)).collect())
            }
            Ex::Seq(op, parts) => {
                let of = self.common(parts.iter().map(|p| self.value(u, p)).collect());
                match op {
                    Op::Generator => self.known("System.Collections.Generic.IEnumerable`1", &[of]),
                    _ => Ty::Array(of.into()),
                }
            }
            Ex::Record(parts) => Ty::Tuple(
                parts
                    .iter()
                    .map(|(n, p)| (n.clone(), self.value(u, p)))
                    .collect(),
            ),
            Ex::Or(parts) => self.common(parts.iter().map(|p| self.value(u, p)).collect()),
            Ex::Op(op, left, right) => {
                let (a, b) = (self.value(u, left), self.value(u, right));
                // `1 + n`: the constant takes the type of `n`.
                let small = |t: &Ty| self.system(t).and_then(number).is_some_and(|n| n.0 < 3);
                match (&**left, &**right) {
                    _ if matches!(op, Op::Shl | Op::Shr | Op::UShr) => self.operation(*op, a, b),
                    (Ex::Lit(Op::Int), _) if self.system(&b) == Some("UInt32") => {
                        self.operation(*op, b.clone(), b)
                    }
                    (_, Ex::Lit(Op::Int)) if self.system(&a) == Some("UInt32") => {
                        self.operation(*op, a.clone(), a)
                    }
                    _ => match (self.system(&a), self.system(&b)) {
                        (Some("UInt32"), Some("Int32")) | (Some("Int32"), Some("UInt32")) => {
                            let int = if self.system(&a) == Some("Int32") {
                                left
                            } else {
                                right
                            };
                            // `int.MaxValue / 1000u`: a constant takes the type of the other.
                            match &**int {
                                Ex::Member(_, n) if n.starts_with(char::is_uppercase) => {
                                    Ty::Unknown(Why::Expression)
                                }
                                _ => self.native("Int64"),
                            }
                        }
                        (Some("UInt32"), _) if small(&b) => a,
                        (_, Some("UInt32")) if small(&a) => b,
                        _ => self.operation(*op, a, b),
                    },
                }
            }
            _ => Ty::Unknown(Why::Expression),
        }
    }

    // Answers.

    fn answer(&self, p: &Project, u: u32, site: u32) -> Answer {
        let call = &self.units[u as usize].calls[site as usize];
        let callee = self.callee(u, site);
        let chosen = |none: Target| {
            let mut ids: Vec<Id> = Vec::new();
            for fit in self.choose(u, site, true).iter() {
                if !ids.contains(&fit.id) {
                    ids.push(fit.id);
                }
            }
            match ids.as_slice() {
                [] => none,
                [one] => Target::Function(*one),
                many => Target::OneOf(many.iter().map(|i| Target::Function(*i)).collect()),
            }
        };
        let delegated = matches!(call.callee, Ex::This(_) | Ex::Super(_));
        let target = match &callee {
            Ty::Class(id, _) | Ty::Obj(id, _) if call.new || delegated => {
                let bare = |i: &Id| self.function(*i).params.is_empty();
                let makers = self.t.makers.get(id);
                // A structure can always be made of nothing.
                if self.class(*id).value
                    && call.args.is_empty()
                    && !makers.is_some_and(|m| m.iter().any(bare))
                {
                    Target::Class(*id)
                } else if makers.is_some() && self.class(*id).op != Op::Alias {
                    chosen(Target::Class(*id))
                } else {
                    Target::Class(*id)
                }
            }
            Ty::Array(_) if call.new => match self.native("Array") {
                Ty::Obj(id, _) => Target::Class(id),
                _ => Target::Library("System.Array".into()),
            },
            Ty::Lib(name) => Target::Library(name.clone()),
            Ty::LibObj(name) if call.new || delegated => Target::Library(name.clone()),
            Ty::Group(_) => chosen(Target::Unknown(Why::Expression)),
            Ty::Unknown(why) => Target::Unknown(*why),
            _ => Target::Unknown(Why::Value),
        };
        let likely = match (&target, &call.callee) {
            (Target::Unknown(_), Ex::Member(_, name)) => p.only_named(name),
            _ => None,
        };
        Answer {
            likely,
            ..Answer::from(target)
        }
    }
}

fn class_id(ty: &Ty) -> Id {
    match ty {
        Ty::Obj(id, _) => *id,
        _ => Id {
            unit: u32::MAX,
            item: u32::MAX,
        },
    }
}

fn filled(values: Vec<Option<Ty>>) -> Vec<Ty> {
    values
        .into_iter()
        .map(|v| v.unwrap_or(Ty::Unknown(Why::Parameter)))
        .collect()
}
