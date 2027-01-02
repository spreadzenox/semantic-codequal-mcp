//! Which file a function that several files share belongs to: one they already
//! depend on, one made to be shared, or a new one beside them.
use crate::heads::Take;
use crate::project::{directory, Meaning, Project};
use sci_engine::pair::Text;
use sci_meaning::Meaning as Sense;
use sci_resolve::unit::Ex;
use sci_uast::{Kind, Lang, NodeId, Role};
use std::collections::{HashMap, HashSet};

/// What each file takes from each other one, by name; `*` is all of it.
#[derive(Default)]
pub struct Links {
    takes: HashMap<String, HashMap<String, HashSet<String>>>,
    users: HashMap<String, HashSet<String>>,
}

impl Links {
    pub fn of(project: &Project) -> Self {
        let mut out = Self::default();
        for path in &project.paths {
            let Some(unit) = project.unit(path) else { continue };
            let mut add = |module: &str, what: &str| {
                // `from package import module` names a file.
                let inner = format!("{module}.{what}").replace("..", ".");
                let file = (unit.lang == Lang::Python).then(|| project.file_of(path, &inner)).flatten().map(|f| (f, "*"));
                if let Some((file, what)) = file.or_else(|| project.file_of(path, module).map(|f| (f, what))).filter(|(f, _)| f != path) {
                    out.takes.entry(path.clone()).or_default().entry(file.to_owned()).or_default().insert(what.to_owned());
                    out.users.entry(file.to_owned()).or_default().insert(path.clone());
                }
            };
            for (_, ex) in &unit.exports {
                if let Ex::Import(module, what) = ex {
                    add(module, what.as_deref().unwrap_or("*"));
                }
            }
            for module in &unit.stars {
                add(module, "*");
            }
        }
        out
    }

    fn takes(&self, from: &str, file: &str, but: &str) -> bool {
        self.takes.get(from).and_then(|t| t.get(file)).is_some_and(|names| names.iter().any(|n| n != but))
    }

    /// The names `from` takes from `file`.
    fn gives(&self, from: &str, file: &str) -> impl Iterator<Item = &str> {
        self.takes.get(from).and_then(|t| t.get(file)).into_iter().flatten().map(String::as_str)
    }

    /// The files it takes something from.
    pub fn from(&self, path: &str) -> impl Iterator<Item = &str> {
        self.takes.get(path).into_iter().flat_map(|t| t.keys()).map(String::as_str)
    }

    /// Files that take `name` from `file`.
    pub fn users(&self, file: &str, name: &str) -> Vec<&str> {
        let all = self.users.get(file).into_iter().flatten();
        let mut out: Vec<&str> = all.filter(|u| self.takes[*u][file].contains(name)).map(String::as_str).collect();
        out.sort_unstable();
        out
    }
}

/// Words that say a file is there to be shared.
const SHARED: &[&str] = &[
    "util", "utils", "utility", "utilities", "common", "shared", "helper", "helpers", "lib", "base", "core", "components", "tools", "misc",
    "support", "internal", "format", "text", "strings", "dates", "paths", "types", "compat", "functions", "primitives", "ui", "hooks",
];

/// Folders of what is run beside the program.
const ASIDE: &[&str] = &["script", "scripts", "example", "examples", "bench", "benches", "benchmark", "benchmarks", "demo", "demos", "spike", "spikes", "experiments", "e2e"];

fn aside(path: &str) -> bool {
    directory(path).split('/').any(|d| ASIDE.contains(&d.to_lowercase().as_str()))
}

/// Those that say so whatever other words the name has.
const MEETING: &[&str] = &["util", "utils", "utility", "utilities", "common", "shared", "helper", "helpers", "misc"];

/// Does the file do something when another one loads it? A program is no place for what others take.
pub fn acts(text: &Text) -> bool {
    let tree = &text.tree;
    let name = text.path.rsplit('/').next().unwrap_or("");
    let guarded = |id: NodeId| tree.child(id, Role::Cond).is_some_and(|c| ["__name__", "require.main", "import.meta"].iter().any(|w| crate::view::slice(text, c).contains(w)));
    let calls = |id: NodeId| tree.node(id).kind == Kind::Call && !crate::view::slice(text, id).starts_with("require");
    text.source.starts_with("#!") && !tree.tops().into_iter().any(guarded) || !name.contains('.')
        || tree.children(0).any(|id| calls(id) || matches!(tree.node(id).kind, Kind::Loop | Kind::Try) && !guarded(id))
}

/// A file that may hold the function, and how well it would suit.
#[derive(Clone, Debug)]
pub struct Choice {
    pub path: String,
    pub score: f32,
    pub facts: [f32; FACTS],
}

pub const FACTS: usize = 10;
/// Learned on 1,029 functions that 25 public projects already share
/// (`examples/place.rs`, bench/v5/repair/place_fit.py): what each fact below is
/// worth. On four others the right file came first for 560 of 858.
const WEIGHTS: [f32; FACTS] = [2.04, 0.73, 1.48, 3.24, -0.13, 2.03, 2.32, -0.57, 0.98, 0.19];

/// The files that `users` could all take a function from, the best first.
/// `code`: the function; `name`: its name, which nobody is said to take yet;
/// `copied`: each of them holds a copy, that says nothing of where it belongs.
pub fn rank(project: &Project, users: &[&str], code: &str, name: &str, copied: bool) -> Vec<Choice> {
    // The same is asked several times in a row, and all files are looked at each time.
    let asked = format!("{}\n{name}\n{copied}\n{code}", users.join("\n"));
    if let Some((_, known)) = project.ranked.borrow().as_ref().filter(|r| r.0 == asked) {
        return known.clone();
    }
    let new = ranked(project, users, code, name, copied);
    project.ranked.replace(Some((asked, new.clone())));
    new
}

fn ranked(project: &Project, users: &[&str], code: &str, name: &str, copied: bool) -> Vec<Choice> {
    let links = project.links();
    let Some(lang) = project.unit(users[0]).map(|u| u.lang.family()) else { return Vec::new() };
    let tests = users.iter().all(|u| sci_dup::is_test(u));
    let dirs: Vec<&str> = users.iter().map(|u| directory(u)).collect();
    let common = dirs.iter().skip(1).fold(dirs[0].to_owned(), |a, b| shared_start(&a, b));
    let about = Sense::of(code).query();
    let own = crate::extract::parts(name);
    let said: HashSet<&str> = crate::project::words(code).collect();
    let mut out = Vec::new();
    for path in &project.paths {
        let Some(unit) = project.unit(path).filter(|u| u.lang.family() == lang && !u.manifest) else { continue };
        let taken = users.iter().filter(|u| links.takes(u, path, name)).count();
        let user = users.contains(&path.as_str());
        let stem = stem(path);
        let words = crate::extract::parts(stem);
        let made = words.iter().any(|w| SHARED.contains(&w.as_str())) || directory(path).rsplit('/').next().is_some_and(|d| SHARED.contains(&d));
        let near = directory(path) == common;
        if taken == 0 && !user && !near && !made || sci_dup::is_test(path) && !tests || stem == "__main__" {
            continue;
        }
        if users.iter().any(|u| *u != path && !links.takes(u, path, name) && project.loads(path, u)) {
            continue;
        }
        let far = distance(directory(path), &common);
        let fans = links.users.get(path).map_or(0, |u| u.iter().filter(|u| links.takes(u, path, name)).count());
        let text = project.text(path);
        if taken < users.iter().filter(|u| *u != path).count() && text.as_ref().as_ref().is_some_and(acts) {
            continue;
        }
        let like = text.as_ref().as_ref().map_or(0.0, |t| alike(project, &about, t, name, copied && user));
        let named = own.iter().filter(|w| words.contains(w)).count().min(1);
        let functions = unit.functions.iter().filter(|f| &*f.name != name).count();
        let facts = [
            taken as f32 / users.len() as f32,
            f32::from(u8::from(made)),
            1.0 / (1.0 + far as f32),
            like,
            (1.0 + fans as f32).ln(),
            f32::from(u8::from(user)),
            named as f32,
            f32::from(u8::from(functions > 0)),
            // What it calls comes from there.
            f32::from(u8::from(users.iter().any(|u| links.gives(u, path).any(|n| n != name && said.contains(n))))),
            (1.0 + functions as f32).ln(),
        ];
        let score = facts.iter().zip(WEIGHTS).map(|(f, w)| f * w).sum();
        out.push(Choice { path: path.clone(), score, facts });
    }
    out.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.path.cmp(&b.path)));
    out
}

/// How close the code is to what the file declares that is closest to it, but
/// for the function itself: `but`, or what holds the copy when `copied`.
fn alike(project: &Project, about: &sci_meaning::Query, text: &Text, but: &str, copied: bool) -> f32 {
    let tree = &text.tree;
    let named = |c: &NodeId| tree.name(*c) == but || tree.with_role(*c, Role::Target).any(|t| tree.name(t) == but);
    let all = project.senses(text);
    let hidden = copied && !all.iter().any(|(c, _)| named(c));
    let mut close: Vec<f32> = all.iter().filter(|(c, _)| !named(c)).map(|(_, sense)| about.alike(sense)).collect();
    close.sort_by(|a, b| b.total_cmp(a));
    close.get(usize::from(hidden)).copied().unwrap_or(0.0).max(0.0)
}

pub fn stem(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.split('.').next().unwrap_or(file)
}

fn shared_start(a: &str, b: &str) -> String {
    a.split('/').zip(b.split('/')).take_while(|(x, y)| x == y).map(|p| p.0).collect::<Vec<_>>().join("/")
}

/// Folders to go through from one to the other.
fn distance(a: &str, b: &str) -> usize {
    let of = |p: &str| p.split('/').filter(|s| !s.is_empty()).count();
    of(a) + of(b) - 2 * of(&shared_start(a, b))
}

/// Where a shared function goes.
pub struct Home {
    pub path: String,
    /// The file is made for it: what it starts with.
    pub fresh: Option<String>,
    /// What the function needs that the file has not.
    pub takes: Vec<Take>,
    pub score: f32,
    /// The module of a new file of Python.
    pub module: String,
    /// What the code needs of the file it was in, and that goes with it.
    pub carried: Vec<String>,
}

/// Under this a new file suits better than any that is there: the best one was
/// right less than one time in three.
const LEAST: f32 = 5.0;
/// What a file that all of them already use may score less than one of them:
/// as often right, and nobody then takes a function from the page next to it.
const MARGIN: f32 = 0.6;
/// Such a file suits better than a new one from here on.
const NEUTRAL: f32 = 3.2;

/// What a file may make each new user of it load, itself not counted.
const LOAD: usize = 2;

/// Is the file one that all of them use already, or the one of their folder where
/// functions are shared? Any other is a choice that who knows the project makes.
pub fn settled(project: &Project, home: &str, users: &[&str], name: Option<&str>) -> bool {
    let links = project.links();
    let text = project.text(home);
    let Some(text) = text.as_ref() else { return false };
    let new = name.unwrap_or("");
    // Where nothing is imported by name, what the file declares and they use says it.
    let own: HashSet<&str> = if shares(text.tree.lang) { HashSet::new() } else {
        text.tree.tops().into_iter().map(|id| text.tree.name(id)).filter(|n| n.len() > 3 && *n != new).collect()
    };
    let uses = |user: &&str| links.takes(user, home, new) || !own.is_empty() && (*project.text(user)).as_ref().is_some_and(|t| {
        let theirs: HashSet<&str> = t.tree.tops().into_iter().map(|id| t.tree.name(id)).collect();
        crate::project::words(&t.source).any(|w| own.contains(w) && !theirs.contains(w))
    });
    if users.iter().all(uses) {
        return true;
    }
    // `list_functions.py` is about functions; `date_utils.py` and `format.py` are there to be shared.
    let words = crate::extract::parts(stem(home));
    let made = words.iter().any(|w| MEETING.contains(&w.as_str())) || words.iter().all(|w| SHARED.contains(&w.as_str()));
    let functions = project.unit(home).map_or(0, |u| u.functions.iter().filter(|f| *f.name != *new).count());
    made && functions > 0 && !users.contains(&home) && users.iter().all(|u| directory(u) == directory(home))
}

/// Would one of them load files and packages that it has no use for?
pub fn heavy(project: &Project, home: &str, users: &[&str]) -> bool {
    users.iter().any(|u| *u != home && !project.loads(u, home) && project.burden(home, u) > LOAD)
}

/// Would `user` start to depend on a file that is not there to be shared?
pub fn couples(project: &Project, home: &str, user: &str) -> bool {
    let words = crate::extract::parts(stem(home));
    let made = words.iter().any(|w| SHARED.contains(&w.as_str())) || directory(home).rsplit('/').next().is_some_and(|d| SHARED.contains(&d));
    !made && !project.loads(user, home)
}

/// Work that a file does or does not do: asking a server is not drawing a page.
const TRADES: [&[&str]; 2] = [
    &["fetch(", "XMLHttpRequest", "axios", "requests.", "urllib", "httpx.", "http.request", "https.request"],
    &["document.", "createElement", "querySelector", "classList"],
];

/// Does the code do work that nothing else in the file does?
pub fn strange(project: &Project, home: &str, code: &str) -> bool {
    let text = project.text(home);
    let Some(text) = text.as_ref() else { return false };
    let rest = text.source.replace(code.trim(), "");
    TRADES.iter().any(|t| t.iter().any(|w| code.contains(w)) && !t.iter().any(|w| rest.contains(w)))
}

/// A file that suits clearly better than the one that has the function.
pub fn better(project: &Project, home: &str, users: &[&str], code: &str, name: &str) -> Option<String> {
    let all = rank(project, users, code, name, true);
    let own = all.iter().find(|c| c.path == home).map_or(0.0, |c| c.score);
    all.into_iter().next().filter(|c| c.path != home && c.score > own + MARGIN).map(|c| c.path)
}

/// The files that suit, in the order to try them.
fn suited(project: &Project, users: &[&str], code: &str, name: &str) -> Vec<Choice> {
    let mut all = rank(project, users, code, name, true);
    // A page or a component gives its tags, not a function that others need: what
    // reloads it while one works on it asks the same.
    let tags = code.contains("/>") || code.contains("</");
    let page = |c: &Choice| c.facts[0] == 0.0 && (c.path.ends_with(".jsx") || c.path.ends_with(".tsx"));
    if !tags {
        all.retain(|c| !page(c));
    }
    // A date does not make its users load a page, or a whole analysis.
    all.retain(|c| c.facts[0] >= 1.0 || !heavy(project, &c.path, users));
    all.retain(|c| !strange(project, &c.path, code));
    // What only tests use stays among them.
    if users.iter().all(|u| sci_dup::is_test(u)) {
        all.retain(|c| sci_dup::is_test(&c.path));
    }
    // Nor does the program take what only scripts around it use.
    if users.iter().all(|u| aside(u)) {
        all.retain(|c| aside(&c.path));
    }
    let neutral = |c: &Choice| c.facts[0] >= 1.0 && c.facts[5] == 0.0;
    let best = all.first().map_or(0.0, |c| c.score);
    let first_is_page = all.first().is_some_and(|c| c.facts[5] > 0.0 && c.facts[0] < 1.0);
    let least = if best < LEAST { NEUTRAL } else { best - MARGIN };
    let shared = all.iter().position(|c| neutral(c) && c.score >= least).filter(|_| best < LEAST || first_is_page);
    let shared = shared.map(|i| all.remove(i));
    all.retain(|c| c.score >= LEAST || c.score >= NEUTRAL && settled(project, &c.path, &others(users, &c.path), Some(name)));
    all.splice(0..0, shared);
    all.sort_by_key(|c| !settled(project, &c.path, &others(users, &c.path), Some(name)));
    all
}

fn others<'a>(users: &[&'a str], home: &str) -> Vec<&'a str> {
    users.iter().copied().filter(|u| *u != home).collect()
}

/// One of them holds this function and nothing else: the file is there for it.
fn alone<'a>(project: &Project, users: &[&'a Text], name: &str) -> Option<&'a str> {
    let only = |t: &&&Text| {
        let mut held = t.tree.children(0).filter(|c| t.tree.node(*c).kind != Kind::Import);
        held.next().is_some() && held.next().is_none() && project.unit(&t.path).is_some_and(|u| u.functions.len() == 1 && *u.functions[0].name == *name)
    };
    users.iter().find(only).map(|t| t.path.as_str())
}

/// Whether files of this language can take a function from one another here.
pub fn shares(lang: Lang) -> bool {
    matches!(lang, Lang::Python | Lang::JavaScript | Lang::TypeScript)
}

/// What only languages people speak have in common is no business of the rest.
fn tongue<'a>(paths: &[&'a str]) -> Option<&'a str> {
    let one = directory(paths.first()?);
    let last = one.rsplit('/').next().unwrap_or(one).to_lowercase();
    (paths.iter().all(|p| directory(p) == one) && matches!(last.as_str(), "locale" | "locales" | "i18n" | "l10n" | "lang" | "langs" | "languages" | "translations")).then_some(one)
}

/// Files told to who has to choose one.
const TOLD: usize = 4;

/// May what `users` need be in this file, that somebody chose? Whether it suits is theirs to say.
fn allowed(project: &Project, path: &str, users: &[&str], name: &str) -> Result<(), String> {
    let links = project.links();
    let text = project.text(path);
    let text = text.as_ref().as_ref().ok_or_else(|| format!("{path} cannot be read"))?;
    let far = |u: &&&str| **u != path && !links.takes(u, path, name);
    if users.iter().filter(far).any(|u| project.loads(path, u)) {
        return Err(format!("{path} and the files that would call it would import each other"));
    }
    if users.iter().any(|u| far(&u)) && acts(text) {
        return Err(format!("{path} does something when another file loads it"));
    }
    if sci_dup::is_test(path) && !users.iter().all(|u| sci_dup::is_test(u)) {
        return Err(format!("{path} is a file of tests"));
    }
    Ok(())
}

/// The file for code of `from` that all `users` will call. `needs`: the names
/// it takes from outside of itself.
pub fn choose(project: &Project, users: &[&Text], from: &Text, needs: &HashSet<String>, code: &str, name: &str) -> Result<Home, String> {
    let paths: Vec<&str> = users.iter().map(|t| t.path.as_str()).collect();
    let said = project.chosen.borrow().as_ref().and_then(|c| c.home.clone());
    let there = said.as_deref().filter(|p| project.text(p).is_some());
    if let Some(path) = there {
        allowed(project, path, &paths, name)?;
    }
    let (wants, own) = wanted(project, from, needs)?;
    if let Some(path) = alone(project, users, name).filter(|p| said.as_deref().is_none_or(|s| s == *p)).filter(|p| users.iter().all(|u| u.path == **p || named(project, project.text(p).as_ref().as_ref().unwrap_or(u), u).is_ok())) {
        return Ok(Home { path: path.to_owned(), fresh: None, takes: Vec::new(), score: LEAST, module: String::new(), carried: Vec::new() });
    }
    // What it needs of its own file goes with it, but to a file that has the same.
    let carried = if own.is_empty() { None } else { crate::carry::needed(project, from, &own) };
    let with = match &carried {
        Some((_, more)) => {
            let mut with = wants.clone();
            with.extend(wanted(project, from, more)?.0.into_iter().filter(|w| !wants.contains(w)));
            Some(with)
        }
        None => None,
    };
    let tongue = tongue(&paths);
    // It speaks of nothing of the project: it goes where such things are, not where pages of one kind are read.
    let general = own.is_empty() && wants.iter().all(|w| project.unit(&w.2).is_none());
    let subject = crate::extract::parts(name);
    let odd = |c: &Choice| general && !crate::extract::parts(stem(&c.path)).iter().any(|w| SHARED.contains(&w.as_str()) || subject.contains(w) || matches!(w.as_str(), "index" | "init"));
    let list = match (&said, there) {
        (Some(_), Some(path)) => vec![Choice { path: path.to_owned(), score: LEAST, facts: [0.0; FACTS] }],
        (Some(_), None) => Vec::new(),
        _ => suited(project, &paths, code, name).into_iter().filter(|c| tongue.is_none_or(|d| directory(&c.path) == d)).take(6).collect(),
    };
    // `free`: somebody chooses it, whatever sci thinks of it.
    let fits = |choice: &Choice, free: bool| -> Option<Home> {
        let has = own.is_empty() || paths.contains(&choice.path.as_str());
        if !has && with.is_none() || !free && odd(choice) {
            return None;
        }
        let text = project.text(&choice.path);
        let text = (*text).as_ref()?;
        // Its parameters have no type, and a file of TypeScript asks for them; JavaScript cannot read those of the other.
        if (text.tree.lang == Lang::TypeScript) != (from.tree.lang == Lang::TypeScript) {
            return None;
        }
        let reached = |u: &&&Text| u.path == choice.path || named(project, text, u).is_ok();
        if !users.iter().all(|u| reached(&u)) || crate::project::words(&text.source).any(|w| w == name) && !paths.contains(&choice.path.as_str()) {
            return None;
        }
        let carried = carried.as_ref().filter(|_| !has).map_or(Vec::new(), |c| c.0.clone());
        if crate::project::words(&text.source).any(|w| carried.iter().any(|c| c == w)) {
            return None;
        }
        let takes = needed(project, from, text, if has { &wants } else { with.as_ref().unwrap_or(&wants) })?;
        if !free && (takes.iter().any(|t| foreign(text, t)) || apart(text, &paths, code, name)) {
            return None;
        }
        Some(Home { path: choice.path.clone(), fresh: None, takes, score: choice.score, module: String::new(), carried })
    };
    if let Some(home) = list.iter().find_map(|c| fits(c, said.is_some())) {
        return Ok(home);
    }
    if let Some(path) = there {
        return Err(format!("{path} has not what it needs, or cannot be imported by all of them"));
    }
    // No new file can be there: what is there may do, for who chooses.
    if said.is_none() && beside(project, users, from, code, name).is_err() {
        if let Some(home) = next(project, users, from, code, name).into_iter().find_map(|path| fits(&Choice { path, score: 0.0, facts: [0.0; FACTS] }, true)) {
            return Ok(home);
        }
    }
    made(project, users, from, code, name, wants, &own, with, carried, said.as_deref())
}

/// The files to choose from, `home` first: those that come next, and a new one.
pub fn homes(project: &Project, users: &[&Text], from: &Text, code: &str, name: &str, home: &str) -> Vec<String> {
    let mut all = vec![home.to_owned()];
    all.extend(next(project, users, from, code, name).into_iter().filter(|p| p != home));
    all.truncate(TOLD - 1);
    all.extend(beside(project, users, from, code, name).ok().map(|b| b.0).filter(|p| p != home));
    all
}

/// Files that suit less than sci asks for: who chooses may know better.
fn next(project: &Project, users: &[&Text], from: &Text, code: &str, name: &str) -> Vec<String> {
    let paths: Vec<&str> = users.iter().map(|t| t.path.as_str()).collect();
    let only = |f: &dyn Fn(&str) -> bool, path: &str| !paths.iter().all(|u| f(u)) || f(path);
    rank(project, &paths, code, name, true).into_iter().take_while(|c| c.score >= NEUTRAL).filter(|choice| {
        let text = project.text(&choice.path);
        let Some(text) = text.as_ref() else { return false };
        let free = paths.contains(&choice.path.as_str()) || !crate::project::words(&text.source).any(|w| w == name);
        free && (text.tree.lang == Lang::TypeScript) == (from.tree.lang == Lang::TypeScript)
            && only(&sci_dup::is_test, &choice.path) && only(&aside, &choice.path) && allowed(project, &choice.path, &paths, name).is_ok()
            && users.iter().all(|u| u.path == choice.path || named(project, text, u).is_ok())
    }).take(TOLD).map(|c| c.path).collect()
}

/// A new file for it: `path`, or one near those that call it.
#[allow(clippy::too_many_arguments)]
fn made(project: &Project, users: &[&Text], from: &Text, code: &str, name: &str, mut wants: Vec<Want>, own: &[String], with: Option<Vec<Want>>, carried: Option<(Vec<String>, HashSet<String>)>, path: Option<&str>) -> Result<Home, String> {
    if !own.is_empty() {
        wants = with.ok_or("it needs what only its file has")?;
    }
    let (path, unit) = match path {
        Some(path) => fresh(project, users, from, path, true)?,
        None => beside(project, users, from, code, name)?,
    };
    if users.iter().all(|u| sci_dup::is_test(&u.path)) && !sci_dup::is_test(&path) {
        return Err("no file of tests can hold it".into());
    }
    for u in users {
        fresh_name(project, &path, &unit, from, u)?;
    }
    let mut takes = Vec::new();
    for (n, module, file, what) in &wants {
        // It would come back to one of those that call it.
        if !typed(from, n) && users.iter().any(|u| project.unit(file).is_some() && project.loads(file, &u.path)) {
            return Err("the files would import each other".into());
        }
        takes.push(Take { module: moved(project, from, &path, module, file), name: what.clone(), alias: Some(n.clone()).filter(|a| a != what), typed: typed(from, n) });
    }
    if takes.iter().any(|t| t.name == "default") {
        return Err("a default export has no name".into());
    }
    let head = if from.tree.lang == Lang::Python && from.source.contains("from __future__ import annotations") {
        "from __future__ import annotations\n"
    } else {
        ""
    };
    Ok(Home { path, fresh: Some(head.into()), takes, score: LEAST, module: unit, carried: carried.map_or(Vec::new(), |c| c.0) })
}

/// A framework that nothing in the file uses: tables of a database do not
/// answer with errors of a web server.
fn foreign(home: &Text, take: &Take) -> bool {
    let root = |m: &str| {
        let depth = if m.starts_with('@') { 2 } else { 1 };
        m.split(if home.tree.lang == Lang::Python { '.' } else { '/' }).take(depth).collect::<Vec<_>>().join("/")
    };
    let module = take.module.as_str();
    let built = module.starts_with("node:") || BUILT.contains(&root(module).as_str()) || home.tree.lang == Lang::Python && crate::heads::standard(module);
    let uses = |c: NodeId| home.tree.node(c).kind == Kind::Import && crate::view::slice(home, c).contains(root(module).as_str());
    !module.starts_with(['.', '/', '~', '#']) && !module.starts_with("@/") && !built && !home.tree.children(0).any(uses)
}

/// Modules of Node, written without `node:`.
const BUILT: [&str; 12] = ["fs", "path", "os", "url", "util", "crypto", "child_process", "assert", "events", "stream", "http", "https"];

/// A constant of some scripts, and a file of the program outside of their
/// folder that says nothing of it.
fn apart(home: &Text, users: &[&str], code: &str, name: &str) -> bool {
    let mut all = users.iter().map(|u| directory(u));
    let first = all.next().unwrap_or("").to_owned();
    let common = all.fold(first, |a, b| shared_start(&a, b));
    let own = code.trim_start().trim_start_matches("export ").trim_start_matches("const ").starts_with(name);
    let constant = own && !["=>", "function", "lambda"].iter().any(|w| code.contains(w));
    let said: HashSet<String> = crate::project::words(&home.source).flat_map(crate::extract::parts).collect();
    let words = crate::extract::parts(name);
    constant && !common.is_empty() && !home.path.starts_with(&format!("{common}/")) && !words.iter().all(|w| said.contains(w))
}

/// A name, the module it comes from as it is written, its file and its name there.
type Want = (String, String, String, String);

/// Does the file take it as a type only?
fn typed(from: &Text, name: &str) -> bool {
    from.tree.lang == Lang::TypeScript && from.tree.children(0).filter(|c| from.tree.node(*c).kind == Kind::Import).map(|c| crate::view::slice(from, c)).any(|i| {
        let said = |i: &str| crate::project::words(i).any(|w| w == name);
        i.starts_with("import type ") && said(i) || i.starts_with("import") && i.split(['{', ',', '}']).any(|p| p.trim().starts_with("type ") && said(p))
    })
}

/// What these names of `from` are: taken from elsewhere, or its own.
fn wanted(project: &Project, from: &Text, needs: &HashSet<String>) -> Result<(Vec<Want>, Vec<String>), String> {
    let mut needs: Vec<&String> = needs.iter().collect();
    needs.sort_unstable();
    let (mut wants, mut own) = (Vec::new(), Vec::new());
    for n in needs {
        match project.meaning(&from.path, n) {
            Meaning::Outside => {}
            Meaning::Unknown => return Err(format!("what `{n}` stands for is not known")),
            Meaning::Of(file, _) if file == from.path => own.push(n.clone()),
            Meaning::Of(file, what) => {
                let written = project.unit(&from.path).and_then(|u| u.exports.iter().rev().find(|(e, _)| **e == **n));
                let Some((_, Ex::Import(module, _))) = written else { return Err(format!("what `{n}` stands for is not known")) };
                wants.push((n.clone(), module.to_string(), file, what));
            }
        }
    }
    Ok((wants, own))
}

/// How a file that is there is named by one that will call it.
pub fn named(project: &Project, home: &Text, user: &Text) -> Result<String, String> {
    crate::import::direction(home, user)?;
    // Files of one module see each other without an import.
    if home.tree.lang == Lang::Swift && crate::swift::one_module(project, home, user) {
        return Ok(String::new());
    }
    if home.tree.lang == Lang::Python {
        crate::import::python_module(project, home, user)
    } else {
        crate::import::single(home)?;
        crate::import::script_module(project, home, user)
    }
}

/// The same for the new file `path`, that has the module of `unit` but for its last part.
pub fn fresh_name(project: &Project, path: &str, unit: &str, from: &Text, user: &Text) -> Result<String, String> {
    if user.tree.lang == Lang::Python {
        let own = project.unit(&user.path).ok_or("its module has no name")?;
        if !unit.contains('.') && crate::import::by_path(project, user) {
            return Err("it is loaded by its path: the files beside it are not found".into());
        }
        crate::import::found(project, user, unit, path)?;
        return Ok(crate::import::python_name(user, unit, &own.module));
    }
    crate::import::script_name(project, path, Some(from), user)
}

/// What `home` must import to have the same names, or nothing when one of them is something else there.
fn needed(project: &Project, from: &Text, home: &Text, wants: &[Want]) -> Option<Vec<Take>> {
    let mut out = Vec::new();
    if from.path == home.path {
        return Some(out);
    }
    for (n, module, file, what) in wants {
        match project.meaning(&home.path, n) {
            // There it is a type, here a value.
            Meaning::Of(..) if typed(home, n) && !typed(from, n) => return None,
            Meaning::Of(f, w) if f == *file && (w == *what || *file == home.path) => {}
            _ if *file == home.path && what == n => {}
            Meaning::Outside if *file != home.path && what != "default" => {
                if !typed(from, n) && project.unit(file).is_some() && project.loads(file, &home.path) {
                    return None;
                }
                out.push(Take { module: moved(project, from, &home.path, module, file), name: what.clone(), alias: Some(n.clone()).filter(|a| a != what), typed: typed(from, n) });
            }
            _ => return None,
        }
    }
    Some(out)
}

/// A module that `from` names, as the file at `path` would.
fn moved(project: &Project, from: &Text, path: &str, module: &str, file: &str) -> String {
    if !module.starts_with('.') || directory(&from.path) == directory(path) {
        return module.to_owned();
    }
    if from.tree.lang == Lang::Python {
        return project.unit(file).map_or(module.to_owned(), |u| u.module.to_string());
    }
    let end = [".js", ".ts", ".mjs", ".jsx", ".tsx"].into_iter().find(|e| module.ends_with(e));
    let stem = file.rsplit_once('.').map_or(file, |f| f.0);
    format!("{}{}", crate::import::relative(directory(path), stem), end.unwrap_or(""))
}

/// A new file near its users, and its module when it is one of Python.
fn beside(project: &Project, users: &[&Text], from: &Text, code: &str, name: &str) -> Result<(String, String), String> {
    let lang = from.tree.lang;
    let dirs: Vec<&str> = users.iter().map(|u| directory(&u.path)).collect();
    let common = dirs.iter().skip(1).fold(dirs[0].to_owned(), |a, b| shared_start(&a, b));
    let family = |p: &str| project.unit(p).is_some_and(|u| u.lang.family() == lang.family()) && !sci_dup::is_test(p);
    let mut held: Vec<&str> = project.paths.iter().filter(|p| family(p)).map(|p| directory(p)).collect();
    held.sort_unstable();
    held.dedup();
    let one = dirs.iter().all(|d| *d == dirs[0]);
    let made = |d: &&&str| {
        let last = d.rsplit('/').next().unwrap_or(d).to_lowercase();
        SHARED.contains(&last.as_str()) && !matches!(last.as_str(), "components" | "ui" | "hooks" | "types" | "base" | "core" | "internal")
    };
    let within = |d: &&&str| common.is_empty() || d.starts_with(&common) || common.starts_with(&shared_start(d, &common)) && !shared_start(d, &common).is_empty();
    let near = held.iter().filter(made).filter(within).min_by_key(|d| (distance(d, &common), d.len()));
    let paths: Vec<&str> = users.iter().map(|u| u.path.as_str()).collect();
    let dir = match near.filter(|d| !one || distance(d, &common) < 2).filter(|_| tongue(&paths).is_none()) {
        Some(d) => *d,
        // Scripts that each have their folder: beside these folders.
        None if held.contains(&common.as_str()) || lang != Lang::Python && !common.is_empty() && dirs.iter().all(|d| distance(d, &common) == 1) => common.as_str(),
        None => return Err("no folder is common to these files".into()),
    };
    let siblings: Vec<&str> = project.paths.iter().filter(|p| directory(p) == dir && family(p)).map(|p| stem(p)).collect();
    let words = crate::extract::parts(name);
    let file = if lang == Lang::Python {
        words.join("_")
    } else {
        let count = |t: &dyn Fn(&str) -> bool| siblings.iter().filter(|s| t(s)).count();
        let (kebab, snake) = (count(&|s| s.contains('-')), count(&|s| s.contains('_')));
        let camel = count(&|s| s.starts_with(char::is_lowercase) && s.contains(char::is_uppercase));
        if kebab > camel && kebab >= snake {
            words.join("-")
        } else if snake > camel {
            words.join("_")
        } else {
            name.to_owned()
        }
    };
    // A file with tags keeps its ending: the reader of its text goes by it.
    let markup = code.contains("/>") || code.contains("</");
    // A script without an ending: its first line says the language, and a module has one.
    let end = from.path.rsplit('/').next().and_then(|n| n.rsplit_once('.')).map_or(if lang == Lang::Python { "py" } else { "js" }, |e| e.1);
    let end = match end {
        "jsx" if !markup => "js",
        "tsx" if !markup => "ts",
        e => e,
    };
    fresh(project, users, from, format!("{dir}/{file}.{end}").trim_start_matches('/'), false)
}

/// May a new file have this path, and what is its module when it is one of Python? `chosen`: by who gave the name.
fn fresh(project: &Project, users: &[&Text], from: &Text, path: &str, chosen: bool) -> Result<(String, String), String> {
    let (lang, dir, file) = (from.tree.lang, directory(path), stem(path));
    let path = path.to_owned();
    let ending = |p: &str| p.rsplit('/').next().and_then(|n| n.rsplit_once('.')).map(|e| e.1.to_owned());
    let known: &[&str] = match lang {
        Lang::Python => &["py"],
        Lang::TypeScript => &["ts", "tsx", "mts", "cts"],
        _ => &["js", "jsx", "mjs", "cjs"],
    };
    if ending(&path).is_none_or(|e| !known.contains(&e.as_str())) || path.starts_with('/') || path.split('/').any(|p| matches!(p, "" | "." | "..")) {
        return Err(format!("{path} cannot be a new file for it"));
    }
    let paths: Vec<&str> = users.iter().map(|u| u.path.as_str()).collect();
    if project.exists(&path) || project.paths.contains(&path) {
        return Err("a file has its name".into());
    }
    if project.ignored(&path) {
        return Err(format!("git ignores {path}"));
    }
    if sci_dup::is_test(&path) && !users.iter().all(|u| sci_dup::is_test(&u.path)) || file == "conftest" {
        return Err(format!("tests are looked for in a file named {file}"));
    }
    if lang != Lang::Python {
        return Ok((path, String::new()));
    }
    // Python looks in the folder of the program first, and a module takes the place of what
    // the package has under that name.
    let package = project.text(&format!("{dir}/__init__.py").trim_start_matches('/').to_owned());
    let has = (*package).as_ref().is_some_and(|t| crate::project::words(&t.source).any(|w| w == file) || project.unit(&t.path).is_some_and(|u| !u.stars.is_empty()) && project.holding(file).any(|p| directory(p).starts_with(dir) && !paths.contains(&p)));
    if has || crate::heads::standard(file) {
        return Err(format!("`{file}` is already another module or a name of its package"));
    }
    // How a sibling is imported says how it will be.
    let known = project.paths.iter().find_map(|p| project.unit(p).filter(|u| directory(p) == dir && u.lang == lang && stem(p) != "__init__" && u.module.contains('.')));
    if let Some(u) = known {
        let module = format!("{}.{file}", u.module.rsplit_once('.').map_or("", |m| m.0));
        return Ok((path, module));
    }
    // Scripts beside each other find one more by its name alone, unless a package that they take has it.
    let bare = |u: &&Text| directory(&u.path) == dir && project.unit(&u.path).is_some_and(|u| !u.module.contains('.'));
    let taken = || project.paths.iter().filter_map(|p| project.unit(p)).any(|u| u.lang == lang && u.exports.iter().any(|(_, e)| matches!(e, Ex::Import(m, _) if m.split('.').next() == Some(file))));
    let folder = if dir.is_empty() { "this folder" } else { dir };
    if !users.iter().all(bare) {
        return Err(format!("a new file in {folder} cannot be imported by all of them"));
    }
    if !chosen {
        return Err(format!("{folder} is no package: sci makes no new file there by itself"));
    }
    if taken() {
        return Err(format!("`{file}` is already another module"));
    }
    let module = file.to_owned();
    Ok((path, module))
}
