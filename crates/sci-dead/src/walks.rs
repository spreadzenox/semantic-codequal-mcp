//! Programs that go through their own names: `globals()`, `dir(cases)`,
//! `Cases.instance_methods`, then `name.startswith("test_")`. What such a walk
//! can reach is named by nobody and may well run: nothing is said of it.
use crate::text;
use crate::Text;
use sci_uast::Lang;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct Walks {
    /// By file, the place that goes through its names.
    files: HashMap<String, String>,
    /// By name of a class.
    owners: HashMap<String, String>,
    /// How the names that a walk keeps begin.
    begun: Vec<(Lang, String, String)>,
    /// Files that go through all that a module offers: `Object.values(schema)`.
    offers: HashMap<String, String>,
    /// `attributes("_get_", "_details")`: how names begin and end.
    held: HashMap<(String, String), String>,
}

/// What one text goes through.
#[derive(Default)]
struct Found {
    own: Option<usize>,
    /// It goes through what a module offers, taken whole.
    offers: Option<usize>,
    /// Modules by the end of their path, by their whole path after a `/`, or folders with a `/` at the end.
    modules: Vec<(String, usize)>,
    owners: Vec<(String, usize)>,
    begun: Vec<String>,
}

impl Walks {
    pub fn new(texts: &[Text]) -> Self {
        let mut out = Self::default();
        // The files of Python by the last word of their module.
        let mut by_stem: HashMap<&str, Vec<(&str, &str)>> = HashMap::new();
        for t in texts {
            let Some(module) = t.path.strip_suffix(".py") else { continue };
            let module = module.strip_suffix("/__init__").unwrap_or(module);
            by_stem.entry(text::file_name(module)).or_default().push((module, &t.path));
        }
        let found = sci_engine::parallel(texts, |t| sci_langs::lang_of(&t.path, &t.text).map(|lang| (lang, walk(lang, &t.path, &t.text))));
        for (t, found) in texts.iter().zip(found) {
            let Some((lang, found)) = found else { continue };
            let place = |at: usize| format!("{}:{}", t.path, t.text[..at].bytes().filter(|b| *b == b'\n').count() + 1);
            if let Some(at) = found.own {
                out.files.entry(t.path.clone()).or_insert_with(|| place(at));
            }
            if let Some(at) = found.offers {
                out.offers.insert(t.path.clone(), place(at));
            }
            for (module, at) in found.modules {
                let paths: Vec<&str> = match module.strip_suffix('/') {
                    Some(folder) => texts.iter().map(|o| o.path.as_str()).filter(|p| p.ends_with(".py") && p.strip_prefix(folder).is_some_and(|r| r.starts_with('/'))).collect(),
                    None => {
                        let whole = module.strip_prefix('/');
                        let is = |m: &str| whole.map_or_else(|| m == module || m.ends_with(&format!("/{module}")), |w| w == m);
                        by_stem.get(text::file_name(&module)).into_iter().flatten().filter(|(m, _)| is(m)).map(|(_, p)| *p).collect()
                    }
                };
                for path in paths {
                    out.files.entry(path.to_owned()).or_insert_with(|| place(at));
                }
            }
            for (owner, at) in found.owners {
                out.owners.entry(owner).or_insert_with(|| place(at));
            }
            out.begun.extend(found.begun.into_iter().map(|b| (lang.family(), b, t.path.clone())));
        }
        for t in texts.iter().filter(|t| t.path.ends_with(".py") || t.path.ends_with(".php") || t.path.ends_with(".rb") || t.path.ends_with(".js")) {
            for (pair, line) in pairs(&t.text) {
                out.held.entry(pair).or_insert_with(|| format!("{}:{line}", t.path));
            }
        }
        out
    }

    pub fn of_file(&self, path: &str) -> Option<String> {
        self.files.get(path).map(|place| format!("{place} goes through all the names around it"))
    }

    /// Where this file goes through all that a module offers.
    pub fn offered(&self, path: &str) -> Option<&str> {
        self.offers.get(path).map(String::as_str)
    }

    pub fn reaches(&self, lang: Lang, path: &str, owner: Option<&str>, name: &str) -> Option<String> {
        if let Some(why) = self.of_file(path) {
            return Some(why);
        }
        if let Some(place) = owner.and_then(|o| self.owners.get(o)) {
            return Some(format!("{place} goes through what {} holds", owner.unwrap_or("")));
        }
        for (at, _) in name.match_indices('_').filter(|_| !self.held.is_empty()) {
            let ends = name[at..].match_indices('_').skip(1).map(|(i, _)| at + i).find_map(|end| self.held.get(&(name[..=at].to_owned(), name[end..].to_owned())));
            if let Some(place) = ends {
                return Some(format!("{place} writes how this name begins and how it ends"));
            }
        }
        let (_, begun, place) = self.begun.iter().find(|(l, b, _)| *l == lang.family() && name.starts_with(b.as_str()))?;
        Some(format!("{place} goes through the names that begin with `{begun}`"))
    }
}

fn walk(lang: Lang, path: &str, source: &str) -> Found {
    let mut out = Found::default();
    match lang {
        Lang::Python => python(path, source, &mut out),
        Lang::Ruby => owned(source, &["instance_methods", "public_methods", "private_methods", "singleton_methods", "public_instance_methods", "private_instance_methods", "constants"], ".", &mut out),
        Lang::Php => owned(source, &["getMethods", "getConstants", "getReflectionConstants"], "ReflectionClass(", &mut out),
        Lang::CSharp => owned(source, &["GetMethods", "GetMembers", "GetProperties", "GetFields"], "typeof(", &mut out),
        Lang::Java | Lang::Kotlin => owned(source, &["getDeclaredMethods", "getMethods", "getDeclaredFields", "getFields", "declaredMemberProperties", "memberProperties", "declaredMethods", "declaredMemberFunctions", "memberFunctions"], ".class", &mut out),
        Lang::Go => owned(source, &["NumMethod", "MethodByName"], "TypeOf(", &mut out),
        Lang::JavaScript | Lang::TypeScript => script(source, &mut out),
        _ => {}
    }
    if out.own.is_some() || !out.modules.is_empty() || !out.owners.is_empty() || lang == Lang::Php && source.contains("get_class_methods(") {
        out.begun = begins(source);
    }
    out
}

fn commented(source: &str, at: usize) -> bool {
    let line = source[source[..at].rfind('\n').map_or(0, |n| n + 1)..].trim_start();
    ["#", "//", "*", "/*"].iter().any(|m| line.starts_with(m))
}

/// Is this place inside a function? By the lines above that stand more to the left.
fn within(source: &str, at: usize) -> bool {
    let depth = |l: &str| l.len() - l.trim_start().len();
    let start = source[..at].rfind('\n').map_or(0, |n| n + 1);
    let mut edge = depth(source[start..].lines().next().unwrap_or(""));
    for line in source[..start].lines().rev().filter(|l| !l.trim().is_empty()) {
        if edge == 0 {
            break;
        }
        if depth(line) < edge {
            edge = depth(line);
            if ["def ", "async def "].iter().any(|d| line.trim_start().starts_with(d)) {
                return true;
            }
        }
    }
    false
}

fn python(path: &str, source: &str, out: &mut Found) {
    let mut asked: Vec<(&str, usize, bool)> = Vec::new();
    for (at, word) in text::words(source) {
        let rest = &source[at + word.len()..];
        if word == "__dict__" && !commented(source, at) {
            let before = source[..at].trim_end_matches('.');
            let from = before.rfind(|c: char| !text::is_word(c) && c != '.').map_or(0, |n| n + 1);
            asked.push((&before[from..], at, true));
        }
        if !matches!(word, "globals" | "locals" | "vars" | "dir" | "getmembers" | "getattr") || commented(source, at) {
            continue;
        }
        let Some(inside) = rest.strip_prefix('(').filter(|_| word == "getmembers" || !source[..at].ends_with('.') && !source[..at].trim_end().ends_with("def")) else { continue };
        let first = inside[..inside.find([',', ')']).unwrap_or(0)].trim();
        let fixed = |r: &str| r.trim_start().starts_with(['"', '\'']);
        match word {
            // `globals()["_cache"] = …` says its name, that the text of the project then holds.
            "globals" if !inside.strip_prefix(")[").is_some_and(fixed) => out.own = out.own.or(Some(at)),
            "locals" | "vars" | "dir" if first.is_empty() && !within(source, at) => out.own = out.own.or(Some(at)),
            "vars" | "dir" | "getmembers" => asked.push((first, at, true)),
            "getattr" if inside.split_once(',').is_some_and(|(_, second)| !fixed(second)) => asked.push((first, at, false)),
            _ => {}
        }
    }
    let loads = ["import_module(", "__import__(", "spec_from_file_location", "iter_modules(", "walk_packages("].iter().any(|m| source.contains(m));
    for (first, at, all) in asked {
        let last = first.rsplit('.').next().unwrap_or(first);
        if first.starts_with("sys.modules") {
            if first.contains("__name__") || source[at..].lines().next().is_some_and(|l| l.contains("__name__")) {
                out.own = out.own.or(Some(at));
            }
        } else if matches!(first, "self.__class__" | "type(self" | "cls" | "__class__") || first == "self" && all && !source[at..].starts_with("vars") && !source[at..].starts_with("__dict__") {
            out.own = out.own.or(Some(at));
        } else if last.is_empty() || !last.chars().all(text::is_word) {
        } else if let Some(module) = imported(path, source, first) {
            if last.starts_with(char::is_uppercase) {
                out.owners.push((text::file_name(&module).to_owned(), at));
            }
            out.modules.push((module, at));
        } else if last.starts_with(char::is_uppercase) {
            out.owners.push((last.to_owned(), at));
        } else if all && loads && !text::folder(path).is_empty() {
            out.modules.push((format!("{}/", text::folder(path)), at));
        }
    }
    // `from cases import *`, then `globals()`.
    if let Some(at) = out.own {
        for line in source.lines().filter(|l| l.trim_end().ends_with("import *")) {
            if let Some(module) = line.trim_start().strip_prefix("from ").and_then(|l| l.split(" import").next()) {
                out.modules.push((stands(path, module.trim(), ""), at));
            }
        }
    }
}

/// Where a module written in this file stands, as the end of its path.
fn stands(path: &str, module: &str, name: &str) -> String {
    let bare = module.trim_start_matches('.');
    let mut out = String::new();
    if bare.len() < module.len() {
        let mut folder = text::folder(path);
        for _ in 1..module.len() - bare.len() {
            folder = text::folder(folder);
        }
        out = format!("/{folder}");
    }
    for part in bare.split('.').chain(name.split('.')).filter(|p| !p.is_empty()) {
        if !out.is_empty() {
            out.push('/');
        }
        out.push_str(part);
    }
    out.replace("//", "/")
}

/// What this name of the file was imported as.
fn imported(path: &str, source: &str, name: &str) -> Option<String> {
    let first = name.split('.').next()?;
    for line in source.lines().map(str::trim) {
        let (module, given) = match (line.strip_prefix("from "), line.strip_prefix("import ")) {
            (Some(rest), _) => rest.split_once(" import ").unwrap_or(("", "")),
            (None, Some(rest)) => ("", rest),
            _ => continue,
        };
        for given in given.split(',').map(|g| g.trim_matches([' ', '(', ')', '\\'])) {
            let (real, local) = given.split_once(" as ").unwrap_or((given, given));
            if local == first {
                return Some(stands(path, module, &format!("{real}{}", &name[first.len()..])));
            }
            if module.is_empty() && local.split('.').next() == Some(first) {
                return Some(stands(path, "", name));
            }
        }
    }
    None
}

/// Calls that list the members of a class: of the one written `mark` before
/// them, or of those of this file.
fn owned(source: &str, calls: &[&str], mark: &str, out: &mut Found) {
    for (at, word) in text::words(source) {
        if !calls.contains(&word) || commented(source, at) || word == "constants" && !source[..at].ends_with('.') {
            continue;
        }
        let line = &source[source[..at].rfind('\n').map_or(0, |n| n + 1)..at];
        let name = match mark {
            "." => line.strip_suffix('.').and_then(|l| text::words(l).last().filter(|(i, w)| l.len() == i + w.len())).map(|w| w.1),
            ".class" => line.rsplit_once("::class").or(line.rsplit_once(".class")).and_then(|(l, _)| text::words(l).last()).map(|w| w.1),
            _ => line.rsplit_once(mark).and_then(|(_, r)| text::words(r.split([')', ',', ':', '{']).next().unwrap_or("")).last()).map(|w| w.1),
        };
        match name.filter(|n| n.starts_with(char::is_uppercase)) {
            Some(name) => out.owners.push((name.to_owned(), at)),
            None => out.own = out.own.or(Some(at)),
        }
    }
}

/// `window[name]()`, `Object.getOwnPropertyNames(Object.getPrototypeOf(this))`.
fn script(source: &str, out: &mut Found) {
    out.offers = whole(source);
    for mark in ["window[", "globalThis[", "getOwnPropertyNames(", "Reflect.ownKeys("] {
        for (at, _) in source.match_indices(mark).filter(|(at, _)| !commented(source, *at)) {
            let rest = &source[at + mark.len()..];
            if mark.ends_with('[') {
                // A name written there is found as text; one that is only kept there is no call.
                if !rest.starts_with(['"', '\'']) {
                    out.own = out.own.or(Some(at));
                }
            } else if let Some(name) = rest.split(['.', ')']).next().filter(|n| n.starts_with(char::is_uppercase) && *n != "Object") {
                out.owners.push((name.to_owned(), at));
            } else if rest.contains("getPrototypeOf(this") || rest.starts_with("this") {
                out.own = out.own.or(Some(at));
            }
        }
    }
}

/// `import * as schema from "./schema"`, then `Object.values(schema)` or `for (const k in schema)`.
/// `{ ...schema }` is how a test puts a fake in the place of one name.
fn whole(source: &str) -> Option<usize> {
    let word = |s: &'_ str| s.split(|c: char| !text::is_word(c) && c != '$').next().unwrap_or("").to_owned();
    let taken = source.match_indices("* as ").map(|(at, m)| word(&source[at + m.len()..]));
    let loaded = [" = require(", " = await import("].iter().flat_map(|m| source.match_indices(m)).filter_map(|(at, _)| text::words(&source[source[..at].rfind('\n').map_or(0, |n| n + 1)..at]).last().map(|w| w.1.to_owned()));
    let names: HashSet<String> = taken.chain(loaded).filter(|n| !n.is_empty()).collect();
    let marks = ["Object.values(", "Object.keys(", "Object.entries(", "Object.getOwnPropertyNames(", "Reflect.ownKeys(", " in "];
    let found = |mark: &'_ str| source.match_indices(mark).find(|(at, m)| {
        let rest = &source[at + m.len()..];
        let name = word(rest);
        names.contains(&name) && !rest[name.len()..].starts_with(['.', '[', '(']) && (*m != " in " || rest[name.len()..].starts_with(')')) && !commented(source, *at) && !fakes(rest)
    });
    if names.is_empty() { None } else { marks.iter().filter_map(|m| found(m)).map(|f| f.0).min() }
}

/// `for (const f of Object.values(api)) f.mockReset()`: it puts fakes back in order, and asks for none of them.
fn fakes(after: &str) -> bool {
    after.lines().take(2).any(|l| ["mock", "Mock", "spyOn", "stub"].iter().any(|w| l.contains(w)))
}

/// Two texts of one line that a name can be made between.
fn pairs(source: &str) -> Vec<((String, String), usize)> {
    let mut out = Vec::new();
    for (line, text) in source.lines().enumerate().filter(|(_, l)| l.len() < 400 && (l.contains("_\"") || l.contains("_'"))) {
        let written: Vec<&str> = text.split(['"', '\'']).skip(1).step_by(2).filter(|w| w.len() > 3 && w.chars().all(text::is_word)).collect();
        for pair in written.windows(2).filter(|p| p[0].ends_with('_') && p[1].starts_with('_')) {
            out.push(((pair[0].to_owned(), pair[1].to_owned()), line + 1));
        }
    }
    out
}

/// `name.startswith("test_")`, `HasPrefix(name, "Test")`.
fn begins(source: &str) -> Vec<String> {
    let mut out: HashSet<String> = HashSet::new();
    for mark in ["startswith(", "startsWith(", "start_with?(", "StartsWith(", "HasPrefix(", "str_starts_with(", "strpos("] {
        for (at, _) in source.match_indices(mark) {
            let inside = &source[at + mark.len()..];
            let inside = &inside[..inside.find([')', '\n']).unwrap_or(inside.len())];
            for word in inside.split(['"', '\'']).skip(1).step_by(2) {
                if (word.len() > 3 || word.ends_with('_') && word.len() > 2) && word.chars().all(text::is_word) {
                    out.insert(word.to_owned());
                }
            }
        }
    }
    let mut out: Vec<_> = out.into_iter().collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn python(source: &str) -> Found {
        walk(Lang::Python, "tools/run.py", source)
    }

    #[test]
    fn a_walk_over_names_of_python() {
        let found = python("TESTS = [v for k, v in list(globals().items()) if k.startswith(\"test_\")]\n");
        assert!(found.own.is_some());
        assert_eq!(found.begun, ["test_"]);
        assert!(python("def f():\n    globals()['_cache'] = 1\n    return '%(a)s' % locals()\n").own.is_none());
        assert!(python("if __name__ == '__main__':\n    for n in dir():\n        run(n)\n").own.is_some());
        assert!(python("for n in dir(sys.modules[__name__]):\n    run(n)\n").own.is_some());
        let names = |s: &str| python(s).modules.into_iter().map(|m| m.0).collect::<Vec<_>>();
        assert_eq!(names("import shop.cases as c\nfor n, f in inspect.getmembers(c):\n    f()\n"), ["shop/cases"]);
        assert_eq!(names("from .. import cases\nvars(cases)\n"), ["/cases"]);
        assert_eq!(names("from .shop import cases\nvars(cases.paid)\n"), ["/tools/shop/cases/paid"]);
        assert_eq!(names("from shop import cases\ngetattr(cases, name)()\ngetattr(cases, 'one')()\n"), ["shop/cases"]);
        assert_eq!(names("m = importlib.import_module(name)\nfor n in dir(m):\n    pass\n"), ["tools/"]);
        assert!(names("args = parse()\nprint(vars(args))\n").is_empty());
        assert_eq!(names("from cases import *\nrun(globals())\n"), ["cases"]);
    }

    #[test]
    fn a_name_between_two_texts() {
        let pair = |a: &str, b: &str| ((a.to_owned(), b.to_owned()), 1);
        assert_eq!(pairs("self.attributes(\"_get_\", '_details', True)\n"), [pair("_get_", "_details")]);
        let mut walks = Walks::default();
        walks.held.insert(("_get_".into(), "_details".into()), "a.py:1".into());
        assert!(walks.reaches(Lang::Python, "b.py", None, "_get_all_the_details").is_some());
        assert!(walks.reaches(Lang::Python, "b.py", None, "_get_the_rest").is_none());
    }

    #[test]
    fn a_walk_over_the_methods_of_a_class() {
        let owners = |lang, s: &str| walk(lang, "a", s).owners.into_iter().map(|m| m.0).collect::<Vec<_>>();
        assert_eq!(owners(Lang::Ruby, "Shop::Cases.instance_methods(false).each { |m| run(m) }\n"), ["Cases"]);
        assert_eq!(owners(Lang::CSharp, "foreach (var m in typeof(Cases).GetMethods()) {}\n"), ["Cases"]);
        assert_eq!(owners(Lang::Php, "foreach ((new ReflectionClass(Cases::class))->getMethods() as $m) {}\n"), ["Cases"]);
        assert_eq!(owners(Lang::Java, "for (Method m : Cases.class.getDeclaredMethods()) {}\n"), ["Cases"]);
        assert!(walk(Lang::Ruby, "a", "methods = self.public_methods\n").own.is_some());
        assert!(walk(Lang::JavaScript, "a", "window[name](1);\n").own.is_some());
        assert!(walk(Lang::JavaScript, "a", "window['name'] = 1;\n").own.is_none());
        let whole = |s: &str| walk(Lang::TypeScript, "a", s).offers.is_some();
        assert!(whole("import * as schema from './schema';\nfor (const t of Object.values(schema)) run(t);\n") && whole("const all = require('./all');\nfor (const k in all) run(k);\n") && !whole("import * as a from './a';\nmock(() => ({ ...a }));\n"));
        assert!(!whole("import * as api from './api';\nfor (const f of Object.values(api)) if (vi.isMockFunction(f)) f.mockReset();\n"));
        assert!(!whole("import * as schema from './schema';\nrun(schema.cart, Object.values(schema.rows));\n") && !whole("const all = [];\nObject.keys(all);\n"));
    }
}
