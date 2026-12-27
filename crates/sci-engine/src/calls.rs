//! Who calls a function, and what it calls.
use crate::installed::Installed;
use crate::{library, Engine, State};
use sci_resolve::unit::Unit;
use sci_resolve::{Answer, Id, Packages, Project, Target};
use sci_uast::Lang;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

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

/// A function or a class with those who call it.
pub struct Called {
    pub path: String,
    pub name: String,
    pub at: u32,
    pub callers: Vec<Caller>,
    /// Full names of what it calls, once each; functions only.
    pub calls: Vec<String>,
}

impl Engine {
    /// The languages that have a function or a class of that name: whoever calls
    /// it is written in one of them.
    pub fn languages_of(&self, state: &State, name: &str, path: Option<&str>) -> BTreeSet<Lang> {
        let (name, found) = (plain(name), RefCell::new(BTreeSet::new()));
        self.units_that(state, |unit| {
            let mut paths = unit.functions.iter().map(|f| &*f.path).chain(unit.classes.iter().map(|c| &*c.path));
            if path.is_none_or(|p| p == &*unit.path) && paths.any(|p| answers_to(p, &name)) {
                found.borrow_mut().insert(unit.lang.family());
            }
            false
        });
        found.into_inner()
    }

    pub fn calls(&self, state: &State) -> Calls {
        self.graph(self.units(state))
    }

    /// The calls written in the languages of the family of `lang`: the others
    /// need neither their files nor their libraries in memory.
    pub fn calls_in(&self, state: &State, lang: Lang) -> Calls {
        self.graph(self.units_that(state, |u| u.manifest || u.lang.family() == lang.family()))
    }

    fn graph(&self, units: Vec<Unit>) -> Calls {
        let shipped = self.packs.is_none().then(library::shipped);
        let packs = self.packs.as_ref().or(shipped.as_ref()).map_or(&[][..], Vec::as_slice);
        let near = Installed::of(self.root(), &self.sites, &units);
        let libraries = library::of(packs, &units, &self.libraries, &|lang, name| near.has(lang, name));
        let mut project = Project::new(units.into_iter().chain(libraries).collect());
        let answers = project.resolve_with(&Packages {
            open: &|path| near.open(path),
            real: &|home| near.real(home),
            parse: &|path, text| sci_langs::read(path, text),
        });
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

/// `a.b.c` answers to `c`, `b.c` and `a.b.c`.
fn answers_to(path: &str, name: &str) -> bool {
    path.strip_suffix(name)
        .is_some_and(|rest| rest.is_empty() || rest.ends_with(['.', ':', '#', '\\', '/']))
}

impl Calls {
    /// Functions and classes of that name, in `path` alone when it is given.
    pub fn of(&self, name: &str, path: Option<&str>) -> Vec<Called> {
        let name = plain(name);
        let mut out = Vec::new();
        for (u, unit) in self.project.units.iter().enumerate() {
            if unit.library || path.is_some_and(|p| p != &*unit.path) {
                continue;
            }
            let id = |item: usize| Id {
                unit: u as u32,
                item: item as u32,
            };
            for (i, f) in unit.functions.iter().enumerate() {
                // A closure goes by the name of the function around it.
                if !f.name.is_empty() && answers_to(&f.path, &name) {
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
                    out.push(Called {
                        path: unit.path.to_string(),
                        name: f.path.to_string(),
                        at: f.span.0,
                        callers: self.callers(Key::Function(id(i))),
                        calls,
                    });
                }
            }
            for (i, class) in unit.classes.iter().enumerate() {
                if answers_to(&class.path, &name) {
                    let mut callers = self.callers(Key::Class(id(i)));
                    // Built through its constructor.
                    let own = |j: usize| self.project.owners.get(&id(j)) == Some(&id(i));
                    for (j, f) in unit.functions.iter().enumerate() {
                        let name = &*f.name;
                        let builds = CONSTRUCTORS.contains(&name) || *name == *class.name;
                        if builds && own(j) {
                            callers.extend(self.callers(Key::Function(id(j))));
                        }
                    }
                    callers.sort_by(|a, b| (&a.path, a.at).cmp(&(&b.path, b.at)));
                    let at = unit
                        .functions
                        .iter()
                        .enumerate()
                        .filter(|(j, _)| own(*j))
                        .map(|(_, f)| f.span.0)
                        .min();
                    out.push(Called {
                        path: unit.path.to_string(),
                        name: class.path.to_string(),
                        at: at.unwrap_or(0),
                        callers,
                        calls: Vec::new(),
                    });
                }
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
                    at: site.span.0,
                    sure: s.sure,
                }
            })
            .collect();
        out.sort_by(|a, b| (a.sure, &a.path, a.at).cmp(&(b.sure, &b.path, b.at)));
        out
    }
}
