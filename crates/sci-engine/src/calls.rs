//! Who calls a function, and what it calls.
use crate::files::{self, below};
use crate::installed::Installed;
use crate::{library, Engine, State};
use sci_resolve::unit::{callee_at, Ex, FnDecl, Owner, Unit, WEAK};
pub use sci_resolve::{Id, Target};
use sci_resolve::{Answer, Packages, Project};
use sci_uast::{flag, Kind, Lang, NodeId, Role, Tree};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

/// Every call of the project with where it goes.
pub struct Calls {
    pub project: Project,
    pub answers: Vec<Vec<Answer>>,
    /// Call sites `(unit, call)` that reach each function or class.
    reach: HashMap<Key, Vec<Site>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key {
    Function(Id),
    Class(Id),
}

#[derive(Clone, Copy)]
struct Site {
    unit: u32,
    call: u32,
    sure: Sure,
}

/// How well a call is known to reach a function.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sure {
    Exact,
    /// One of several, or the only one of that name.
    Likely,
}

pub struct Caller {
    pub path: String,
    /// The function that calls; empty for the top of a file.
    pub name: String,
    /// Byte where the call starts.
    pub at: u32,
    pub sure: Sure,
}

/// A call by a name, that reaches nothing known.
pub struct Loose {
    pub path: String,
    pub name: String,
    pub at: u32,
}

/// A function or a class with those who call it.
pub struct Called {
    pub path: String,
    pub name: String,
    pub at: u32,
    /// Where it is written, left out when its name is searched for elsewhere.
    pub span: (u32, u32),
    pub callers: Vec<Caller>,
    /// A weak C definition that a strong one of this name replaces.
    pub weak: bool,
    /// The strong definition that replaces this weak one, when there is one.
    pub replaces: Option<(String, u32)>,
    /// Calls through a method this one implements or overrides, by that
    /// method: any of them may land here.
    pub through: Vec<Through>,
    /// Full names of what it calls, once each; functions only.
    pub calls: Vec<String>,
    /// The macro that made it, when its owner is a metavariable of the macro.
    pub made_by: Option<String>,
    /// Definitions of this name in branches of one build, itself included.
    pub variants: usize,
}

/// Calls made through one method, that may land on the one asked about.
pub struct Through {
    pub name: String,
    pub callers: Vec<Caller>,
}

/// Where the expressions of a page outside its scripts write this name: they are
/// not read, and may well call it.
fn in_page(path: &str, source: &str, name: &str) -> Vec<Loose> {
    let text = sci_langs::page::expressions(path, source);
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    let alone = |at: usize| !text[..at].ends_with(word) && !text[at + name.len()..].starts_with(word);
    let found = text.match_indices(name).filter(|(at, _)| alone(*at));
    found.map(|(at, _)| Loose { path: path.to_owned(), name: "(page)".into(), at: at as u32 }).collect()
}

impl Engine {
    /// The languages that have a function or a class of that name: whoever calls
    /// it is written in one of them.
    pub fn languages_of(&self, state: &State, name: &str, path: Option<&str>) -> BTreeSet<Lang> {
        let (name, found) = (plain(name), RefCell::new(BTreeSet::new()));
        let segments: Vec<&str> = name.split(['.', '/', ':', '#', '\\']).filter(|s| !s.is_empty()).collect();
        let (head, method) = name.rsplit_once('.').unwrap_or(("", name.as_str()));
        let made_here = |unit: &Unit| !head.is_empty() && unit.functions.iter().any(|f| f.flags & flag::MACRO != 0 && last(&f.path) == method);
        self.units_that(state, |unit| {
            let words = front_words(unit);
            let here = unit.functions.iter().enumerate().any(|(i, f)| hit(&f.path, &segments, &words) || via_holder(unit, i, &name) || exported_as(unit, i, false, &segments, &words) || explicit_hit(f, &segments, &words)) || made_here(unit)
                || unit.classes.iter().enumerate().filter(|(_, c)| !c.name.is_empty()).any(|(i, c)| hit(&c.path, &segments, &words) || exported_as(unit, i, true, &segments, &words));
            if path.is_none_or(|p| below(&unit.path, p)) && here {
                found.borrow_mut().insert(unit.lang.family());
            }
            false
        });
        found.into_inner()
    }

    pub fn calls(&self, state: &State) -> Calls {
        self.graph(self.units(state))
    }

    /// The calls written in the languages of the family of `lang`, and in
    /// the languages that bridge to it or from it: the others need neither
    /// their files nor their libraries in memory.
    pub fn calls_in(&self, state: &State, lang: Lang) -> Calls {
        let family = lang.family();
        self.graph(self.units_that(state, |u| {
            u.manifest
                || u.lang.family() == family
                || partner(u.lang, lang)
                || partner(lang, u.lang)
                || family == Lang::Java && (partner(u.lang, Lang::Kotlin) || partner(Lang::Kotlin, u.lang))
                || family == Lang::C && (partner(u.lang, Lang::Cpp) || partner(Lang::Cpp, u.lang))
        }))
    }

    /// The calls written in `inside`, besides manifests: a caller that has read
    /// those files in full does not need the calls of the rest, however many they are.
    pub fn calls_among(&self, state: &State, inside: &HashSet<&str>) -> Calls {
        self.graph(self.units_that(state, |u| u.manifest || inside.contains(&*u.path)))
    }

    fn graph(&self, units: Vec<Unit>) -> Calls {
        let shipped = self.packs.is_none().then(library::shipped);
        let packs = self.packs.as_ref().or(shipped.as_ref()).map_or(&[][..], Vec::as_slice);
        let near = Installed::of(self.root(), &self.sites, &units);
        let libraries = library::of(packs, &units, &self.libraries, &|lang, name| near.has(lang, name));
        let mut project = Project::new(units.into_iter().chain(libraries).collect());
        let mut answers = project.resolve_with(&Packages {
            open: &|path| near.open(path),
            real: &|home| near.real(home),
            parse: &|path, text| sci_langs::read(path, text),
            classes: &|asked, known| near.classes(asked, known),
        });
        // A call in a language that bridges to another, Kotlin/Native or a
        // bridging header: the library name it got may be a definition of
        // the project in the bridged language, when its own has none.
        let mut bodies: HashMap<String, Vec<Id>> = HashMap::new();
        let mut spoken: HashSet<(Lang, String)> = HashSet::new();
        for (u, unit) in project.units.iter().enumerate() {
            if unit.library || unit.manifest {
                continue;
            }
            for (i, f) in unit.functions.iter().enumerate() {
                if f.name.is_empty() {
                    continue;
                }
                spoken.insert((unit.lang, f.name.to_string()));
                if f.flags & flag::DECLARATION == 0 {
                    bodies.entry(f.name.to_string()).or_default().push(Id { unit: u as u32, item: i as u32 });
                }
            }
            for c in &unit.classes {
                if !c.name.is_empty() {
                    spoken.insert((unit.lang, c.name.to_string()));
                }
            }
        }
        for (u, list) in answers.iter_mut().enumerate() {
            let from = project.units[u].lang;
            if project.units[u].library || project.units[u].manifest {
                continue;
            }
            for (call, answer) in list.iter_mut().enumerate() {
                if answer.likely.is_some() || matches!(answer.target, Target::Function(_) | Target::Class(_) | Target::OneOf(_)) {
                    continue;
                }
                let Some(bare) = project.call_name(u as u32, call) else { continue };
                if let Target::Library(lib) = &answer.target {
                    if last(lib) != bare {
                        continue;
                    }
                }
                if spoken.contains(&(from, bare.clone())) {
                    continue;
                }
                let Some(cands) = bodies.get(&bare) else { continue };
                let cands: Vec<Target> = cands
                    .iter()
                    .copied()
                    .filter(|id| partner(from, project.units[id.unit as usize].lang))
                    .map(Target::Function)
                    .collect();
                if !cands.is_empty() {
                    answer.target = Target::OneOf(cands);
                }
            }
        }
        // One name in branches of one build: a call reaches whichever is
        // compiled, so it is told, unsure, of each of them.
        let mut variants: HashMap<Id, Vec<Id>> = HashMap::new();
        {
            let mut by_path: HashMap<&str, Vec<Id>> = HashMap::new();
            for (u, unit) in project.units.iter().enumerate() {
                if unit.library || unit.manifest {
                    continue;
                }
                for (i, f) in unit.functions.iter().enumerate().filter(|(_, f)| f.variant && f.flags & flag::DECLARATION == 0) {
                    by_path.entry(&*f.path).or_default().push(Id { unit: u as u32, item: i as u32 });
                }
            }
            for ones in by_path.into_values().filter(|ones| ones.len() > 1) {
                for id in &ones {
                    variants.insert(*id, ones.clone());
                }
            }
        }
        if !variants.is_empty() {
            for (u, list) in answers.iter_mut().enumerate() {
                if project.units[u].library || project.units[u].manifest {
                    continue;
                }
                for answer in list.iter_mut() {
                    let ones = match (&answer.target, answer.likely) {
                        (Target::Function(id), _) => variants.get(id).cloned(),
                        (_, Some(id)) => variants.get(&id).cloned(),
                        _ => None,
                    };
                    if let Some(ones) = ones {
                        answer.target = Target::OneOf(ones.iter().map(|id| Target::Function(*id)).collect());
                        answer.likely = None;
                    }
                }
            }
        }
        let mut reach: HashMap<Key, Vec<Site>> = HashMap::new();
        let ours = |unit: &usize| !project.units[*unit].library;
        for (unit, list) in answers.iter().enumerate().filter(|(unit, _)| ours(unit)) {
            for (call, answer) in list.iter().enumerate() {
                let mut add = |key, sure| {
                    let site = Site {
                        unit: unit as u32,
                        call: call as u32,
                        sure,
                    };
                    reach.entry(key).or_default().push(site);
                };
                let exact = if answer.observed {
                    Sure::Likely
                } else {
                    Sure::Exact
                };
                match &answer.target {
                    Target::Function(id) => add(Key::Function(*id), exact),
                    Target::Class(id) => add(Key::Class(*id), exact),
                    Target::OneOf(many) => {
                        for one in many {
                            match one {
                                Target::Function(id) => add(Key::Function(*id), Sure::Likely),
                                Target::Class(id) => add(Key::Class(*id), Sure::Likely),
                                _ => {}
                            }
                        }
                    }
                    Target::Unknown(_) => {
                        if let Some(id) = answer.likely {
                            add(Key::Function(id), Sure::Likely);
                        }
                    }
                    Target::Library(_) => {}
                }
            }
        }
        Calls {
            project,
            answers,
            reach,
        }
    }
}

const CONSTRUCTORS: [&str; 4] = ["__init__", "constructor", "initialize", "__construct"];

fn plain(name: &str) -> String {
    name.replace("::", ".").replace("->", ".").replace('#', ".")
}

/// `Factory.create` said of `demo.Factory.Companion.create`: a companion, or
/// an object nested in a class, is reached by the class around it.
fn via_holder(unit: &Unit, item: usize, name: &str) -> bool {
    let Some((head, last)) = name.rsplit_once('.') else { return false };
    if head.is_empty() || last.is_empty() {
        return false;
    }
    let f = &unit.functions[item];
    let Some(holder) = f.path.strip_suffix(last).and_then(|p| p.strip_suffix('.')) else { return false };
    let owner = match &f.owner {
        Owner::Class(owner) => *owner,
        _ => return false,
    };
    let Some(class) = unit.classes.get(owner as usize) else { return false };
    if &*class.path != holder {
        return false;
    }
    let Some(outer) = class.outer.and_then(|o| unit.classes.get(o as usize)) else { return false };
    answers_to(&outer.path, head)
        && (&*class.name == "Companion" || unit.jvm.as_ref().is_some_and(|j| j.classes.get(owner as usize).is_some_and(|c| c.single)))
}

/// Whether `ex` is item `item` of `unit`: a function, or a class when `class` is set.
fn reaches(ex: &Ex, unit: &Unit, item: usize, class: bool) -> bool {
    match ex {
        Ex::Function(f) if !class => *f as usize == item,
        Ex::Class(c) if class => *c as usize == item,
        Ex::Name(name) => {
            let path = if class { unit.classes.get(item).map_or("", |c| &*c.path) } else { unit.functions.get(item).map_or("", |f| &*f.path) };
            !path.is_empty() && last(path) == last(name)
        }
        Ex::Or(parts) => parts.iter().any(|p| reaches(p, unit, item, class)),
        _ => false,
    }
}

/// Whether `ex`, exported whole, holds item `item` under the field `asked`.
fn exported_field(ex: &Ex, unit: &Unit, item: usize, class: bool, asked: &str) -> bool {
    match ex {
        Ex::Or(parts) => parts.iter().any(|p| exported_field(p, unit, item, class, asked)),
        Ex::Inst(what, _) => match &**what {
            Ex::Class(c) => unit.classes.get(*c as usize).is_some_and(|d| d.fields.iter().any(|(field, held)| &**field == asked && reaches(held, unit, item, class))),
            _ => false,
        },
        Ex::Record(fields) => fields.iter().any(|(field, held)| &**field == asked && reaches(held, unit, item, class)),
        _ => false,
    }
}

/// Whether `unit` exports item `item` under the name asked: `endpointCount: _countEndpoints`, `exports.endpointCount = _countEndpoints`, `export { _count as count }`.
/// What stands in front of it is the file, or its folder: `Cart.total` is not what `shop.py` exports as `total`.
fn exported_as(unit: &Unit, item: usize, class: bool, segments: &[&str], words: &HashSet<&str>) -> bool {
    let Some((last, front)) = segments.split_last() else { return false };
    let last = *last;
    if last == "default" || !front.is_empty() && !agrees(front, words) {
        return false;
    }
    let full = segments.join(".");
    unit.exports.iter().any(|(name, ex)| {
        if &**name == last || &**name == full.as_str() {
            reaches(ex, unit, item, class)
        } else if &**name == "=" {
            exported_field(ex, unit, item, class, last)
        } else {
            false
        }
    })
}

/// `ExplicitGreeter.Greet` answers to `void IGreeter.Greet()` in it: the
/// interface stands between the class and the method in its path.
fn explicit_hit(f: &FnDecl, segments: &[&str], words: &HashSet<&str>) -> bool {
    if !f.name.contains('.') {
        return false;
    }
    let short = f.name.rsplit('.').next().unwrap_or(&f.name);
    let Some(head) = f.path.strip_suffix(&*f.name) else { return false };
    hit(&format!("{head}{short}"), segments, words)
}

/// `a.b.c` answers to `c`, `b.c` and `a.b.c`.
fn answers_to(path: &str, name: &str) -> bool {
    path.strip_suffix(name)
        .is_some_and(|rest| rest.is_empty() || rest.ends_with(['.', ':', '#', '\\', '/']))
}

/// Words a name in front of the short one may agree with: the module, the folders and the file.
fn front_words(unit: &Unit) -> HashSet<&str> {
    let mut words: HashSet<&str> = unit.module.split(['.', '/', ':', '#', '\\']).filter(|s| !s.is_empty()).collect();
    let mut parts: Vec<&str> = unit.path.split('/').collect();
    if let Some(file) = parts.pop() {
        words.insert(file.split('.').next().unwrap_or(file));
    }
    words.extend(parts.into_iter().filter(|s| !s.is_empty()));
    words
}

fn agrees(front: &[&str], words: &HashSet<&str>) -> bool {
    front.iter().any(|w| *w == "crate" || words.contains(w))
}

/// `sub.Widget.Double` answers to `Widget.Double` here, when `sub` is this file's folder, module or name:
/// what is in front is not part of the name, and the rest is the whole path of this one.
fn hit(path: &str, segments: &[&str], words: &HashSet<&str>) -> bool {
    answers_to(path, &segments.join(".")) || (1..segments.len()).any(|k| agrees(&segments[..k], words) && path == segments[k..].join("."))
}

fn last(name: &str) -> &str {
    name.rsplit(['.', ':', '#', '\\', '/', '>']).next().unwrap_or(name)
}

/// Languages that bridge to each other, for a call no resolver reached:
/// Kotlin/Native, a bridging header.
fn partner(from: Lang, to: Lang) -> bool {
    matches!(
        (from, to),
        (Lang::Swift, Lang::Kotlin)
            | (Lang::Kotlin, Lang::Swift)
            | (Lang::Java, Lang::Kotlin)
            | (Lang::Kotlin, Lang::Java)
            | (Lang::Swift, Lang::Cpp)
            | (Lang::Cpp, Lang::Swift)
            | (Lang::C, Lang::Cpp)
            | (Lang::C, Lang::Swift)
            | (Lang::C, Lang::Rust)
            | (Lang::C, Lang::Python)
    )
}

/// The last name of what a call calls.
fn called(tree: &Tree, id: NodeId) -> Option<&str> {
    let callee = tree.child(id, Role::Callee).filter(|_| matches!(tree.node(id).kind, Kind::Call | Kind::Decorator))?;
    matches!(tree.node(callee).kind, Kind::Name | Kind::Member | Kind::Type).then(|| last(tree.name(callee)))
}

/// Whether what looks like a library may be a folder or a file of the project, `homes` those that hold
/// the name asked about: the project may be installed under a name of its own, `shop.lib.text`.
fn own_module(full: &str, ours: &HashSet<&str>, homes: &HashSet<&str>) -> bool {
    let mut inner = full.split(['.', '/', ':', '\\']).skip(1).peekable();
    while let Some(part) = inner.next().filter(|_| inner.peek().is_some()) {
        if homes.contains(part) {
            return true;
        }
    }
    let mut parts = full.split(['.', '/', ':', '\\']);
    match parts.next().unwrap_or("") {
        "" | "@" | "~" | "#" => true,
        scope if scope.starts_with('@') => parts.next().is_some_and(|name| ours.contains(name)),
        head => ours.contains(head),
    }
}

impl Calls {
    /// Functions and classes of that name, in `path` alone when it is given.
    pub fn of(&self, name: &str, path: Option<&str>) -> Vec<Called> {
        let name = plain(name);
        let segments: Vec<&str> = name.split(['.', '/', ':', '#', '\\']).filter(|s| !s.is_empty()).collect();
        // Bodies by full name, with their parameter count: a declaration of one is the same function.
        let mut bodies: HashMap<&str, Vec<usize>> = HashMap::new();
        // Definitions of one name in branches of one build, by full name.
        let mut variant_count: HashMap<&str, usize> = HashMap::new();
        for unit in self.project.units.iter().filter(|u| !u.library) {
            for f in unit.functions.iter().filter(|f| f.flags & flag::DECLARATION == 0) {
                bodies.entry(&*f.path).or_default().push(f.params.len());
                if f.variant {
                    *variant_count.entry(&*f.path).or_default() += 1;
                }
            }
        }
        // A method made by a macro (`impl $Name { fn m }`) answers to the type
        // the macro was called with, where the project declares such a type
        // and no real definition of the name stands.
        let (head, method) = name.rsplit_once('.').unwrap_or(("", name.as_str()));
        let mut heads: HashSet<&str> = HashSet::new();
        let mut real = false;
        for unit in self.project.units.iter().filter(|u| !u.library) {
            for c in &unit.classes {
                if !c.name.is_empty() {
                    heads.insert(c.name.rsplit(['.', ':']).next().unwrap_or(&*c.name));
                }
            }
            if path.is_none_or(|p| below(&unit.path, p)) {
                let words = front_words(unit);
                real |= unit.functions.iter().any(|f| f.flags & flag::MACRO == 0 && hit(&f.path, &segments, &words));
            }
        }
        let (asked, known) = (!head.is_empty() && !real, heads.contains(head));
        let mut out = Vec::new();
        let mut types: HashSet<usize> = HashSet::new();
        for (u, unit) in self.project.units.iter().enumerate() {
            if unit.library || path.is_some_and(|p| !below(&unit.path, p)) {
                continue;
            }
            let id = |item: usize| Id {
                unit: u as u32,
                item: item as u32,
            };
            let words = front_words(unit);
            for (i, f) in unit.functions.iter().enumerate() {
                // A declaration in a header is the definition it announces, where the project holds it.
                if matches!(unit.lang, Lang::C | Lang::Cpp) && f.flags & flag::DECLARATION != 0 && !f.name.is_empty() && hit(&f.path, &segments, &words) {
                    let fits = bodies.get(&*f.path).is_some_and(|defs| (unit.lang == Lang::C && defs.len() == 1) || defs.iter().any(|count| *count == f.params.len()));
                    if fits {
                        continue;
                    }
                }
                // A closure goes by the name of the function around it.
                let made = asked && f.flags & flag::MACRO != 0 && last(&f.path) == method && (known || {
                    // The type itself may stand only in what the macro was given.
                    let maker = f.path.split('.').next().unwrap_or("");
                    self.project.units.iter().any(|u| !u.library && u.gives_macro(maker, last(head)))
                });
                if !f.name.is_empty() && (hit(&f.path, &segments, &words) || via_holder(unit, i, &name) || exported_as(unit, i, false, &segments, &words) || explicit_hit(f, &segments, &words) || made) {
                    // A constructor named after its class is the class entry,
                    // not a second definition under one more name. A method of
                    // that name (`Error.Error`) is a method, not a constructor.
                    // Written outside its class (`Foo::Foo`) it has no owner
                    // there; its path names the class it builds.
                    let ctor = f.flags & flag::CONSTRUCTOR != 0
                        && (self.project.owners.get(&id(i)).is_some_and(|owner| {
                            let class = self.project.class(*owner);
                            &*f.name == &*class.name
                                && hit(&class.path, &segments, &words)
                                && f.path.rsplit_once('.').is_some_and(|(head, last)| head == &*class.path && last == &*class.name)
                        }) || unit.classes.iter().any(|class| {
                            &*f.name == &*class.name
                                && hit(&class.path, &segments, &words)
                                && f.path.rsplit_once('.').is_some_and(|(head, last)| head == &*class.path && last == &*class.name)
                        }));
                    if ctor {
                        continue;
                    }
                    let mut calls: Vec<String> = unit
                        .calls
                        .iter()
                        .zip(&self.answers[u])
                        .filter(|(site, _)| site.caller == Some(i as u32))
                        .filter(|(_, a)| !matches!(a.target, Target::Unknown(_)))
                        .map(|(_, a)| self.project.name(&a.target))
                        .collect();
                    calls.sort_unstable();
                    calls.dedup();
                    let direct = self.callers(Key::Function(id(i)));
                    // Calls through a method this one implements or overrides
                    // may land here, never surely: the receiver decides.
                    let mut through: Vec<Through> = Vec::new();
                    for via in self.project.supers(id(i)) {
                        let mut mine: Vec<Caller> = self
                            .callers(Key::Function(via))
                            .into_iter()
                            .filter(|c| !direct.iter().any(|d| d.path == c.path && d.at == c.at && d.name == c.name))
                            .map(|mut c| {
                                c.sure = Sure::Likely;
                                c
                            })
                            .collect();
                        mine.sort_by(|a, b| (&a.path, a.at).cmp(&(&b.path, b.at)));
                        if !mine.is_empty() {
                            through.push(Through { name: self.project.name(&Target::Function(via)), callers: mine });
                        }
                    }
                    through.sort_by(|a, b| a.name.cmp(&b.name));
                    let fallback = made && !answers_to(&f.path, &name);
                    let made_by = fallback.then(|| {
                        f.outer
                            .and_then(|o| unit.functions.get(o as usize))
                            .map_or_else(|| f.path.split('.').next().unwrap_or("").to_owned(), |m| m.name.to_string())
                    });
                    out.push(Called {
                        path: unit.path.to_string(),
                        name: if fallback { name.clone() } else { f.path.to_string() },
                        at: f.span.0,
                        span: f.span,
                        callers: direct,
                        weak: matches!(unit.lang, Lang::C | Lang::Cpp) && f.flags & WEAK != 0,
                        replaces: None,
                        through,
                        calls,
                        made_by,
                        variants: if f.variant { variant_count.get(&*f.path).copied().unwrap_or(0) } else { 0 },
                    });
                }
            }
            for (i, class) in unit.classes.iter().enumerate() {
                // An unnamed class (an object literal, an anonymous class)
                // keeps the path of what holds it, for its methods: it is
                // no definition of that name.
                if !class.name.is_empty() && (hit(&class.path, &segments, &words) || exported_as(unit, i, true, &segments, &words)) {
                    let mut callers = self.callers(Key::Class(id(i)));
                    // Built through its constructor.
                    let own = |j: usize| self.project.owners.get(&id(j)) == Some(&id(i));
                    types.insert(out.len());
                    for (j, f) in unit.functions.iter().enumerate() {
                        let name = &*f.name;
                        let builds = CONSTRUCTORS.contains(&name) || *name == *class.name && f.flags & flag::CONSTRUCTOR != 0;
                        let own_path = f.path.rsplit_once('.').is_some_and(|(head, last)| head == &*class.path && last == &*class.name);
                        if builds && (own(j) || own_path) {
                            callers.extend(self.callers(Key::Function(id(j))));
                        }
                    }
                    callers.sort_by(|a, b| (&a.path, a.at).cmp(&(&b.path, b.at)));
                    let first = unit
                        .functions
                        .iter()
                        .enumerate()
                        .filter(|(j, _)| own(*j))
                        .map(|(_, f)| f.span.0)
                        .min();
                    // Its own line, even when it holds no function of its own.
                    let at = if class.span != (0, 0) { class.span.0 } else { first.unwrap_or(0) };
                    out.push(Called {
                        path: unit.path.to_string(),
                        name: class.path.to_string(),
                        at,
                        span: (at, at),
                        callers,
                        weak: false,
                        replaces: None,
                        through: Vec::new(),
                        calls: Vec::new(),
                        made_by: None,
                        variants: 0,
                    });
                }
            }
        }
        // A weak definition is only the default: name the strong one.
        let mut strong: HashMap<String, (String, u32)> = HashMap::new();
        for entry in &out {
            if !entry.weak {
                strong.entry(last(&entry.name).to_string()).or_insert((entry.path.clone(), entry.at));
            }
        }
        for entry in &mut out {
            if entry.weak {
                entry.replaces = strong.get(last(&entry.name)).cloned();
            }
        }
        // The type first, then the functions of that name.
        let (mut first, mut rest) = (Vec::new(), Vec::new());
        for (i, entry) in out.into_iter().enumerate() {
            if types.contains(&i) { first.push(entry) } else { rest.push(entry) }
        }
        first.into_iter().chain(rest).collect()
    }

    /// Calls by that name whose target is not known: any function of that name may
    /// be the one. Without them, "nobody calls it" would be said of what is called.
    pub fn loose(&self, root: &Path, name: &str) -> Vec<Loose> {
        let name = plain(name);
        let name = last(&name);
        let units: Vec<usize> = (0..self.project.units.len()).filter(|u| !self.project.units[*u].library && !self.project.units[*u].manifest).collect();
        let ours: HashSet<&str> = units.iter().flat_map(|u| self.project.units[*u].path.split('/')).map(|p| p.split('.').next().unwrap_or(p)).collect();
        let holds = |u: &&usize| self.project.units[**u].functions.iter().map(|f| &*f.path).chain(self.project.units[**u].classes.iter().filter(|c| !c.name.is_empty()).map(|c| &*c.path)).any(|p| last(p) == name);
        let homes: HashSet<&str> = units.iter().filter(holds).map(|u| &*self.project.units[*u].path).map(|p| p.rsplit('/').next().unwrap_or(p).split('.').next().unwrap_or(p)).collect();
        let found = crate::parallel(&units, |u| self.loose_in(*u, root, name, &ours, &homes));
        found.into_iter().flatten().collect()
    }

    fn loose_in(&self, u: usize, root: &Path, name: &str, ours: &HashSet<&str>, homes: &HashSet<&str>) -> Vec<Loose> {
        let unit = &self.project.units[u];
        let source = files::read(&root.join(&*unit.path)).unwrap_or_default();
        let source = String::from_utf8_lossy(&source);
        if !source.contains(name) {
            return Vec::new();
        }
        let mut out = in_page(&unit.path, &source, name);
        let Some(tree) = sci_langs::read(&unit.path, &source) else { return out };
        let mut names = HashSet::from([name]);
        // `from text import slug as s`
        for id in 0..tree.nodes.len() as NodeId {
            if tree.node(id).kind == Kind::ImportName && last(tree.name(id)) == name {
                names.extend(tree.child(id, Role::Target).map(|t| tree.name(t)).filter(|t| !t.is_empty()));
            }
        }
        let sites: HashMap<NodeId, usize> = unit.calls.iter().enumerate().map(|(i, c)| (c.node, i)).collect();
        for id in (0..tree.nodes.len() as NodeId).filter(|id| called(&tree, *id).is_some_and(|n| names.contains(n))) {
            let Some(call) = sites.get(&id) else { continue };
            let answer = &self.answers[u][*call];
            let lost = match &answer.target {
                Target::Unknown(_) => answer.likely.is_none(),
                Target::Library(name) => own_module(name, ours, homes),
                _ => false,
            };
            if lost {
                let caller = unit.calls[*call].caller.map(|f| unit.functions[f as usize].path.to_string());
                out.push(Loose { path: unit.path.to_string(), name: caller.unwrap_or_default(), at: callee_at(&tree, id) });
            }
        }
        out
    }

    /// Path and name of the functions that `name` of `path` calls for sure.
    pub fn callees(&self, path: &str, name: &str) -> Vec<(String, String)> {
        let last = |n: &str| n.rsplit(['.', ':']).next().unwrap_or(n).to_owned();
        let mut out = Vec::new();
        for (unit, answers) in self.project.units.iter().zip(&self.answers) {
            if &*unit.path != path {
                continue;
            }
            for (site, answer) in unit.calls.iter().zip(answers) {
                let from = site.caller.map(|f| &unit.functions[f as usize]);
                if let (Some(f), Target::Function(id)) = (from, &answer.target) {
                    let to = &self.project.units[id.unit as usize];
                    if last(&f.path) == last(name) && !to.library {
                        out.push((to.path.to_string(), last(&self.project.function(*id).path)));
                    }
                }
            }
        }
        out
    }

    fn callers(&self, key: Key) -> Vec<Caller> {
        let sites = self.reach.get(&key).map_or(&[][..], Vec::as_slice);
        let mut out: Vec<Caller> = sites
            .iter()
            .map(|s| {
                let unit = &self.project.units[s.unit as usize];
                let site = &unit.calls[s.call as usize];
                let from = site
                    .caller
                    .map(|f| unit.functions[f as usize].path.to_string());
                Caller {
                    path: unit.path.to_string(),
                    name: from.unwrap_or_default(),
                    at: site.at,
                    sure: s.sure,
                }
            })
            .collect();
        out.sort_by(|a, b| (a.sure, &a.path, a.at).cmp(&(b.sure, &b.path, b.at)));
        out
    }
}
