//! The public functions of one package, by the names its users write.
//!
//! The files are read by the same adapters as the project. A declaration is
//! public when a module that users may name shows it, under the shortest of the
//! names it has there; what stays inside the package is left out.
use sci_find::terms::{self, Terms};
use sci_meaning::Meaning;
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, Tree};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// A function of a library, as its users see it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// As it is written once imported: `pairwise`, `Path.read_text`.
    pub name: String,
    /// What to import, include or require: `itertools`, `path/filepath`, `<string.h>`.
    pub from: String,
    pub signature: String,
    /// First lines of its documentation.
    pub about: String,
    /// How people ask for it, where that is known, and its place among those
    /// that answer: read, never shown.
    pub asked: Vec<(u8, String)>,
    pub file: String,
    pub line: u32,
    /// How many packages of a thousand call it: sixteen times its logarithm, 0
    /// when none was seen.
    pub uses: u8,
    /// Shown by a module above the one that defines it.
    pub raised: bool,
    /// What its body does; nothing for a declaration.
    pub does: Terms,
    pub does_meaning: Option<Vec<u8>>,
}

impl Entry {
    /// Its own name, without its class.
    pub fn last(&self) -> &str {
        last(&self.name)
    }

    /// `encodeURIComponent?: ((str: string) => string)`: a function its user
    /// gives, not one to call.
    pub fn is_option(&self) -> bool {
        self.name.contains('.') && self.signature.strip_prefix(self.last()).is_some_and(|rest| rest.starts_with("?:"))
    }

    /// What is said of it: the text a sentence is compared with.
    pub fn said(&self) -> String {
        let mut out = format!("{} {} {}\n{}\n", self.from, self.name, self.signature, self.about);
        self.asked.iter().for_each(|a| out.extend([&a.1, "; "]));
        out
    }
}

pub fn last(name: &str) -> &str {
    name.rsplit(['.', ':', '/', '#']).next().unwrap_or(name)
}

/// `path/filepath` and `Join` as the call graph writes it: `path.filepath.Join`.
pub fn full(e: &Entry) -> String {
    let from = e.from.trim_matches(['<', '>']).trim_start_matches("node:");
    let whole = if from.is_empty() || matches!(from, "lib" | "dom" | "php") || from.ends_with(".h") || e.name.starts_with(&format!("{from}.")) { e.name.clone() } else { format!("{from}.{}", e.name) };
    whole.replace("::", ".").replace(['/', '\\'], ".")
}

/// The name as a person writes it in the language: `std::path::Path::is_dir`,
/// `std::sort (<algorithm>)`, `path/filepath.Join`.
pub fn written(e: &Entry) -> String {
    let colons = |name: &str| name.replace('.', "::");
    match e.from.as_str() {
        "std" => format!("std::{}", colons(&e.name)),
        from if from.starts_with('<') && !from.ends_with(".h>") => format!("std::{} ({from})", colons(&e.name)),
        from if from.contains('/') && !from.starts_with(['<', '@']) && e.file.is_empty() => format!("{from}.{}", e.name),
        _ if e.file.ends_with(".rs") => colons(&full(e)),
        _ => full(e),
    }
}

/// One file of a package, by its path from the place its modules are named from.
pub struct Source<'a> {
    pub path: &'a str,
    pub text: &'a str,
}

/// How the modules of a package are named and entered.
pub struct Shape {
    pub lang: Lang,
    /// Go: the path of the module. C: nothing. Others: the name of the package.
    pub name: String,
    /// Where its users come in: path without ending -> name of the module.
    /// Empty: every module that is not private can be named.
    pub doors: Vec<(String, String)>,
}

#[derive(Clone)]
struct Decl {
    file: Rc<str>,
    /// Class it belongs to, or itself.
    top: String,
    name: String,
    signature: String,
    about: String,
    line: u32,
    hidden: bool,
    does: Terms,
    does_meaning: Option<Vec<u8>>,
}

#[derive(Default)]
struct Module {
    decls: Vec<Decl>,
    /// `(module, name or "*", as)`: what it shows of others.
    shows: Vec<(String, String, String)>,
    /// Python, elsewhere than in `__init__`: what it imports is for its own
    /// use, unless `__all__` says otherwise.
    discreet: bool,
    /// `pub mod`: `(module, as)`.
    holds: Vec<(String, String)>,
    /// `__all__`, or the names a script exports apart from their declaration.
    only: Option<HashSet<String>>,
    /// Other names of its own declarations.
    also: Vec<(String, String)>,
    /// `declare module "../index"`: the module it adds to.
    adds_to: Option<String>,
    /// `declare const _: LoDashStatic`: what an interface is used as.
    typed: Vec<(String, String)>,
    /// PHP: the namespace of the file.
    space: String,
}

/// Functions of one package kept at most: more is generated code.
const MOST: usize = 12_000;
const ABOUT: usize = 320;

pub fn read(shape: &Shape, sources: &[Source]) -> Vec<Entry> {
    let mut modules: HashMap<String, Module> = HashMap::new();
    let paths: HashSet<&str> = sources.iter().map(|s| s.path).collect();
    for source in sources {
        // What a declaration file says of a source file is said better there.
        if source.path.ends_with(".py") && paths.contains(format!("{}i", source.path).as_str()) {
            let Some(tree) = sci_langs::read(source.path, source.text) else { continue };
            document(&mut modules, &key(shape.lang, source.path), &tree, source.text);
            continue;
        }
        let Some(tree) = sci_langs::read(source.path, source.text) else { continue };
        let key = key(shape.lang, source.path);
        let module = modules.entry(key.clone()).or_default();
        let known = module.decls.len();
        if known == 0 {
            module.discreet = tree.lang == Lang::Python && !source.path.contains("__init__.");
        }
        let mut reader = Reader::new(&tree, source.text, &key, source.path, module);
        reader.block(0, "", false);
        // Said by the implementation read before: `x.py`, then `x.pyi`.
        merge(&mut module.decls, known);
    }
    settle(&mut modules);
    publish(shape, &modules)
}

/// Declarations added to another module go there, and interfaces take the name
/// of the constant that has them: `_.chunk`.
fn settle(modules: &mut HashMap<String, Module>) {
    let mut keys: Vec<String> = modules.keys().filter(|k| modules[*k].adds_to.is_some()).cloned().collect();
    keys.sort();
    for key in keys {
        let module = modules.get_mut(&key).expect("just listed");
        let (to, mut decls) = (module.adds_to.take().unwrap_or_default(), std::mem::take(&mut module.decls));
        modules.entry(to).or_default().decls.append(&mut decls);
    }
    for module in modules.values_mut() {
        for (ty, name) in &module.typed {
            for d in &mut module.decls {
                let own = last(ty);
                let rest = d.name.strip_prefix(own).or_else(|| Some(d.name.split_once(&format!(".{own}."))?.1)).map(|r| r.trim_start_matches('.').to_owned());
                if let Some(rest) = rest.filter(|r| !r.is_empty() && (d.top == own || d.name.contains(&format!(".{own}.")))) {
                    d.name = format!("{name}.{rest}");
                    d.top.clone_from(name);
                    d.hidden = false;
                }
            }
        }
    }
}

/// Declarations from `known` on take the text of an earlier one of that name.
fn merge(decls: &mut Vec<Decl>, known: usize) {
    if known == 0 {
        return;
    }
    let mut new = decls.split_off(known);
    for d in &mut new {
        if let Some(old) = decls.iter_mut().find(|o| o.name == d.name) {
            if d.about.is_empty() {
                d.about = std::mem::take(&mut old.about);
            }
            if d.does.is_empty() {
                d.does = std::mem::take(&mut old.does);
                d.does_meaning = old.does_meaning.take();
            }
        }
    }
    let named: HashSet<String> = new.iter().map(|d| d.name.clone()).collect();
    decls.retain(|d| !named.contains(&d.name));
    decls.extend(new);
}

/// Documentation of a source file whose declarations are in another.
fn document(modules: &mut HashMap<String, Module>, key: &str, tree: &Tree, text: &str) {
    let mut module = Module::default();
    Reader::new(tree, text, key, "", &mut module).block(0, "", false);
    let into = modules.entry(key.to_owned()).or_default();
    let known: HashMap<&str, usize> = module.decls.iter().enumerate().map(|(i, d)| (d.name.as_str(), i)).collect();
    if into.decls.is_empty() {
        into.decls = module.decls;
        return;
    }
    for d in &mut into.decls {
        if let Some(i) = known.get(d.name.as_str()) {
            let from = &module.decls[*i];
            d.file.clone_from(&from.file);
            d.line = from.line;
            if d.about.is_empty() {
                d.about.clone_from(&from.about);
            }
            if d.does.is_empty() {
                d.does.clone_from(&from.does);
                d.does_meaning.clone_from(&from.does_meaning);
            }
        }
    }
}

/// The path of a file without what its language leaves out of an import.
pub fn key(lang: Lang, path: &str) -> String {
    let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = file.split_once('.').map_or(file, |s| s.0);
    let whole = || if dir.is_empty() { stem.to_owned() } else { format!("{dir}/{stem}") };
    match lang.family() {
        Lang::Go => dir.to_owned(),
        Lang::Python if stem == "__init__" => dir.to_owned(),
        Lang::Rust if stem == "mod" => dir.to_owned(),
        Lang::TypeScript => bare(path).to_owned(),
        Lang::C => path.to_owned(),
        _ => whole(),
    }
}

pub fn bare(path: &str) -> &str {
    let ends = [".d.ts", ".d.mts", ".d.cts", ".ts", ".tsx", ".mts", ".cts", ".js", ".mjs", ".cjs", ".jsx"];
    ends.iter().find_map(|e| path.strip_suffix(e)).unwrap_or(path)
}

struct Reader<'a> {
    tree: &'a Tree,
    text: &'a str,
    key: &'a str,
    path: &'a str,
    out: &'a mut Module,
    /// Where each line starts.
    lines: Vec<u32>,
    /// `declare module "fs" { … }`: all of it is shown, `export` or not.
    ambient: bool,
}

impl<'a> Reader<'a> {
    fn new(tree: &'a Tree, text: &'a str, key: &'a str, path: &'a str, out: &'a mut Module) -> Self {
        let lines = std::iter::once(0).chain(text.bytes().enumerate().filter(|b| b.1 == b'\n').map(|b| b.0 as u32 + 1)).collect();
        // A file of declarations shows them all, unless it lists what it shows.
        let ambient = path.contains(".d.") && !["export {", "export =", "export default"].iter().any(|e| text.contains(e));
        Self { tree, text, key, path, out, lines, ambient }
    }

    /// Everything declared below `at`, inside `class`.
    fn block(&mut self, at: NodeId, class: &str, hidden: bool) {
        let tree = self.tree;
        for n in tree.children(at) {
            let node = tree.node(n);
            let hidden = hidden || self.hidden(n);
            let name = tree.name(n);
            let inside = |name: &str| if class.is_empty() { name.to_owned() } else { format!("{class}.{name}") };
            match node.kind {
                Kind::Function => self.function(n, n, &inside(name), hidden),
                Kind::Class => {
                    let named = match node.op {
                        // `impl Trait for T`: said by the trait.
                        Op::Impl if tree.child(n, Role::Base).is_some() => continue,
                        Op::Impl => last(name.split(['<', '[']).next().unwrap_or("")).to_owned(),
                        Op::Namespace if tree.lang == Lang::Php => {
                            self.out.space = name.replace('.', "\\");
                            String::new()
                        }
                        Op::Namespace if name.starts_with('.') => {
                            self.out.adds_to = Some(self.reach(name));
                            String::new()
                        }
                        // `declare module "fs"`: where it is, not what it is in.
                        Op::Namespace if class.is_empty() && tree.lang.family() == Lang::TypeScript && self.head(n).contains(['"', '\'']) => String::new(),
                        _ if name.is_empty() => class.to_owned(),
                        _ => inside(name),
                    };
                    if tree.lang == Lang::Python {
                        self.made(n, &named, hidden);
                    }
                    let around = std::mem::replace(&mut self.ambient, node.op == Op::Namespace && tree.lang.family() == Lang::TypeScript && self.path.contains(".d."));
                    self.block_of(n, &named, hidden);
                    self.ambient = around;
                    if tree.lang == Lang::Rust && node.op == Op::Namespace {
                        // A module written in place: named like one of its own file.
                        continue;
                    }
                    if tree.children(n).all(|c| tree.node(c).role != Role::Body) && class.is_empty() && node.op != Op::Impl {
                        self.block(n, &named, hidden);
                    }
                }
                Kind::If | Kind::Block | Kind::Module => self.branches(n, class, hidden),
                Kind::Import => self.import(n),
                Kind::Let | Kind::Assign => self.binding(n, class, hidden),
                Kind::Decorator | Kind::Type | Kind::Name | Kind::Literal => {}
                // `export { a as b }`
                _ if tree.lang.family() != Lang::TypeScript => {}
                _ => {
                    for e in tree.children(n).filter(|e| tree.node(*e).kind == Kind::Entry) {
                        if let Some(value) = tree.child(e, Role::Value) {
                            self.out.also.push((tree.name(value).to_owned(), tree.name(e).to_owned()));
                        }
                    }
                }
            }
        }
    }

    fn block_of(&mut self, n: NodeId, class: &str, hidden: bool) {
        for body in self.tree.with_role(n, Role::Body).collect::<Vec<_>>() {
            self.block(body, class, hidden);
        }
    }

    fn branches(&mut self, n: NodeId, class: &str, hidden: bool) {
        if self.tree.node(n).kind != Kind::If {
            return self.block(n, class, hidden);
        }
        for role in [Role::Then, Role::Else] {
            for b in self.tree.with_role(n, role).collect::<Vec<_>>() {
                if self.tree.node(b).kind == Kind::If {
                    self.branches(b, class, hidden);
                } else {
                    self.block(b, class, hidden);
                }
            }
        }
    }

    /// Private to its file or its class, or said to be for the package alone.
    fn hidden(&self, n: NodeId) -> bool {
        let node = self.tree.node(n);
        if node.is(flag::PRIVATE) && !self.ambient {
            return true;
        }
        if !matches!(node.kind, Kind::Function | Kind::Class) {
            return false;
        }
        let head: String = self.head(n).chars().take(160).collect();
        match self.tree.lang.family() {
            Lang::Rust => head.contains("pub(") || head.contains("doc(hidden)"),
            Lang::CSharp => !head.contains("public ") && head.contains("internal "),
            Lang::Php | Lang::TypeScript => head.split_whitespace().take(4).any(|w| w == "protected"),
            _ => false,
        }
    }

    /// The source of a declaration, up to its body.
    fn head(&self, n: NodeId) -> &str {
        let node = self.tree.node(n);
        let end = self.tree.child(n, Role::Body).map_or(node.end, |b| self.tree.node(b).start);
        self.text.get(node.start as usize..end.max(node.start) as usize).unwrap_or("")
    }

    fn function(&mut self, n: NodeId, whole: NodeId, name: &str, hidden: bool) {
        let tree = self.tree;
        let own = last(name);
        let special = own.starts_with("__") && own.ends_with("__") || own.starts_with("operator") && !own[8..].starts_with(char::is_alphanumeric);
        let made = matches!(own, "constructor" | "initialize" | "__construct");
        let outside = tree.node(n).is(flag::LAMBDA) && n == whole;
        // `func (t T) m`, `fn T::m`: the class is in the name.
        if name.is_empty() || name.ends_with('.') || special || made || outside || self.out.decls.len() >= MOST {
            return;
        }
        let inner = name.rsplit('.').skip(1).any(|p| matches!(p, "detail" | "details" | "internal" | "impl" | "private") || p.ends_with("_internal") || p.ends_with("_detail"));
        let private = inner || !own.starts_with(|c: char| c.is_alphabetic() || c == '_') || own.starts_with('_') && tree.lang.family() != Lang::C || own.starts_with("__");
        let lower = |s: &str| s.starts_with(|c: char| c.is_lowercase() || c == '_');
        let hidden = hidden || private || tree.lang == Lang::Go && self.key != "builtin" && name.split('.').any(lower);
        let head = self.head(whole);
        // `#define ZEXPORT`: a word, not a function.
        let word = head.starts_with('#') && tree.lang.family() == Lang::C && !head.contains(&format!("{own}("));
        let about = self.about(n, whole);
        let first = self.text[tree.node(n).start as usize..].lines().next().unwrap_or("");
        if word || first.contains(":nodoc:") || ["@internal", "@private", "@api private", ":nodoc:", "@hidden"].iter().any(|m| about.contains(m)) {
            return;
        }
        let body = tree.child(n, Role::Body).filter(|b| tree.node(*b).size > 3);
        let code = || {
            let node = tree.node(n);
            self.text.get(node.start as usize..node.end as usize).unwrap_or("")
        };
        self.out.decls.push(Decl {
            file: self.path.into(),
            top: name.split('.').next().unwrap_or(name).to_owned(),
            signature: signature(head, tree.lang),
            line: self.lines.partition_point(|l| *l <= tree.node(n).start) as u32,
            does: body.map_or_else(Terms::new, |_| terms::of(tree, n, name, self.text)),
            does_meaning: body.map(|_| Meaning::of(code()).0.to_vec()),
            name: name.to_owned(),
            about,
            hidden,
        });
    }

    /// A class of Python is called like a function: `Counter(words)`.
    fn made(&mut self, n: NodeId, name: &str, hidden: bool) {
        let tree = self.tree;
        let own = last(name);
        let about = self.about(n, n);
        let methods = tree.with_role(n, Role::Body).flat_map(|b| tree.children(b)).filter(|c| tree.node(*c).kind == Kind::Function);
        let how = methods.into_iter().find(|m| matches!(tree.name(*m), "__init__" | "__new__"));
        if own.starts_with('_') || ["Error", "Exception", "Warning"].iter().any(|e| own.ends_with(e)) || about.is_empty() && how.is_none() || self.out.decls.len() >= MOST {
            return;
        }
        let asks = how.map_or_else(String::new, |m| signature(self.head(m), tree.lang));
        let asks = asks.split_once('(').map_or(")", |a| a.1).trim_start_matches("self").trim_start_matches("cls").trim_start_matches([',', ' ']);
        self.out.decls.push(Decl {
            file: self.path.into(),
            top: name.split('.').next().unwrap_or(name).to_owned(),
            signature: format!("{own}({}", asks.trim_end_matches(" -> None")),
            line: self.lines.partition_point(|l| *l <= tree.node(n).start) as u32,
            does: Terms::new(),
            does_meaning: None,
            name: name.to_owned(),
            about,
            hidden,
        });
    }

    /// `const f = …`, `exports.f = …`, `__all__ = …`.
    fn binding(&mut self, n: NodeId, class: &str, hidden: bool) {
        let tree = self.tree;
        let Some(target) = tree.child(n, Role::Target) else { return };
        let value = tree.child(n, Role::Value);
        let mut name = tree.name(target).to_owned();
        if name == "__all__" {
            if let Some(value) = value {
                let list = self.out.only.get_or_insert_with(HashSet::new);
                let texts = tree.subtree(value).filter(|c| tree.node(*c).kind == Kind::Literal);
                list.extend(texts.map(|c| tree.name(c).trim_matches(['"', '\'']).to_owned()));
            }
            return;
        }
        let mut hidden = hidden;
        if tree.lang.family() == Lang::TypeScript {
            if tree.node(target).kind == Kind::Member {
                let whole = path(tree, target);
                let shown = whole.strip_prefix("module.").unwrap_or(&whole);
                match shown.strip_prefix("exports") {
                    Some("") => name = String::new(),
                    Some(rest) => name = rest.trim_start_matches('.').to_owned(),
                    None => match whole.split_once(".prototype.") {
                        Some((class, method)) => name = format!("{class}.{method}"),
                        None => return,
                    },
                }
                hidden = false;
                if let Some(v) = value.filter(|v| tree.node(*v).kind == Kind::Name) {
                    let as_ = if name.is_empty() { "default" } else { &name };
                    self.out.also.push((tree.name(v).to_owned(), as_.to_owned()));
                    return;
                }
                if name.is_empty() {
                    // `module.exports = { a, b() {} }`
                    if let Some(v) = value {
                        self.shown(v);
                    }
                    return;
                }
            }
            if name == "default" {
                if let Some(v) = value.filter(|v| tree.node(*v).kind == Kind::Name) {
                    self.out.also.push((tree.name(v).to_owned(), name));
                    return;
                }
            }
        }
        if name.is_empty() {
            return;
        }
        let name = if class.is_empty() { name } else { format!("{class}.{name}") };
        if let Some(v) = value.filter(|v| tree.node(*v).kind == Kind::Function) {
            return self.function(v, n, &name, hidden);
        }
        let Some(ty) = tree.child(n, Role::Type) else {
            // `alias = helper`
            if let Some(v) = value.filter(|v| tree.node(*v).kind == Kind::Name && class.is_empty() && tree.lang == Lang::Python) {
                self.out.also.push((tree.name(v).to_owned(), name));
            }
            return;
        };
        let written = tree.name(ty);
        if written.contains("=>") && !written.starts_with('{') {
            self.function(n, n, &name, hidden);
        } else if tree.children(ty).any(|c| tree.node(c).kind == Kind::Class) {
            for c in tree.children(ty).filter(|c| tree.node(*c).kind == Kind::Class).collect::<Vec<_>>() {
                self.block_of(c, &name, hidden);
            }
        } else if class.is_empty() && !written.is_empty() && tree.lang.family() == Lang::TypeScript {
            self.out.typed.push((written.to_owned(), name));
        }
    }

    /// The entries of `module.exports = { … }`.
    fn shown(&mut self, map: NodeId) {
        let tree = self.tree;
        for e in tree.children(map).filter(|e| tree.node(*e).kind == Kind::Entry) {
            let Some(value) = tree.child(e, Role::Value) else { continue };
            let name = tree.name(e).trim_matches(['"', '\'']);
            match tree.node(value).kind {
                Kind::Function => self.function(value, e, name, false),
                Kind::Name => self.out.also.push((tree.name(value).to_owned(), name.to_owned())),
                _ => {}
            }
        }
        if tree.node(map).kind == Kind::Function && !tree.name(map).is_empty() {
            self.function(map, map, tree.name(map), false);
        }
    }

    fn import(&mut self, n: NodeId) {
        let tree = self.tree;
        let module = self.reach(tree.name(n));
        let hidden = tree.node(n).is(flag::PRIVATE);
        for name in tree.children(n).filter(|c| tree.node(*c).kind == Kind::ImportName) {
            let own = tree.name(name);
            let alias = tree.child(name, Role::Target).map_or(own, |t| tree.name(t));
            if tree.lang == Lang::Rust && tree.name(n) == "self" {
                if !hidden && self.public(name) {
                    self.out.holds.push((slash(self.key, own, self.path), own.to_owned()));
                }
                continue;
            }
            // What a file only uses is not what it shows.
            let shown = match tree.lang.family() {
                Lang::Rust => !hidden && self.public(name),
                Lang::TypeScript => self.line_of(n).trim_start().starts_with("export") || tree.node(n).is(flag::DEFAULT),
                Lang::Python => true,
                _ => false,
            };
            if shown {
                self.out.shows.push((module.clone(), own.to_owned(), alias.to_owned()));
            }
        }
    }

    /// Below a `pub use` or a `pub mod`: the statement starts after the last `;`.
    fn public(&self, n: NodeId) -> bool {
        let start = self.tree.node(n).start as usize;
        let from = self.text[..start].rfind(';').map_or(0, |i| i + 1);
        let before = &self.text[from..start];
        before.contains("pub use") || before.contains("pub mod")
    }

    fn line_of(&self, n: NodeId) -> &str {
        let start = self.tree.node(n).start as usize;
        let from = self.text[..start].rfind('\n').map_or(0, |i| i + 1);
        &self.text[from..self.tree.node(n).end as usize]
    }

    /// The module written `name` in this file, as a key when it is of the package.
    fn reach(&self, name: &str) -> String {
        let dir = self.path.rsplit_once('/').map_or("", |d| d.0);
        match self.tree.lang.family() {
            Lang::Python => {
                let dots = name.len() - name.trim_start_matches('.').len();
                let rest = name[dots..].replace('.', "/");
                if dots == 0 {
                    return rest;
                }
                let up = (1..dots).fold(dir, |d, _| d.rsplit_once('/').map_or("", |x| x.0));
                join(up, &rest)
            }
            Lang::TypeScript if name.starts_with('.') => bare(&join(dir, name)).to_owned(),
            Lang::Rust => {
                let own = self.key;
                let mut parts = name.split('.').peekable();
                let mut at = own.to_owned();
                match parts.peek() {
                    Some(&"crate") => {
                        parts.next();
                        at = "src/lib".into();
                    }
                    Some(&"self") => {
                        parts.next();
                    }
                    _ => {}
                }
                while parts.peek() == Some(&"super") {
                    parts.next();
                    at = at.rsplit_once('/').map_or("", |x| x.0).to_owned();
                    if at == "src" {
                        at = "src/lib".into();
                    }
                }
                parts.fold(at, |at, p| slash(&at, p, if at_root(&at) { "src/lib.rs" } else { "" }))
            }
            _ => name.to_owned(),
        }
    }

    /// Its documentation: a string at the top of its body, or the comment above it.
    fn about(&self, n: NodeId, whole: NodeId) -> String {
        let tree = self.tree;
        if tree.lang == Lang::Python {
            let first = tree.child(n, Role::Body).and_then(|b| tree.children(b).next());
            let doc = first.filter(|d| tree.node(*d).kind == Kind::Literal && tree.node(*d).op == Op::Str);
            return doc.map_or_else(String::new, |d| tidy(tree.name(d).trim_start_matches(['r', 'u', 'R', 'f', 'b']).trim_matches(['"', '\''])));
        }
        above(self.text, tree.node(whole).start as usize)
    }
}

fn at_root(key: &str) -> bool {
    key == "src/lib"
}

/// The file module `name` of module `at` is read from, as a key.
fn slash(at: &str, name: &str, path: &str) -> String {
    let dir = if at_root(at) || path.ends_with("/lib.rs") { at.rsplit_once('/').map_or("", |x| x.0) } else { at };
    if dir.is_empty() { name.to_owned() } else { format!("{dir}/{name}") }
}

fn join(dir: &str, rest: &str) -> String {
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for p in rest.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// `a.b.c` of nested members.
fn path(tree: &Tree, n: NodeId) -> String {
    match tree.child(n, Role::Object) {
        Some(o) => format!("{}.{}", path(tree, o), tree.name(n)),
        None => tree.name(n).to_owned(),
    }
}

/// The comment that ends right above `at`.
pub fn above(text: &str, at: usize) -> String {
    let mut from = text[..at].rfind('\n').map_or(0, |n| n + 1);
    // On the same line: `/// doc\n fn`, or `/* doc */ int f`.
    let mut lines: Vec<&str> = Vec::new();
    while from > 0 && lines.len() < 60 {
        let start = text[..from - 1].rfind('\n').map_or(0, |n| n + 1);
        let line = text[start..from - 1].trim();
        let comment = ["//", "#", "*", "/*", "--"].iter().any(|m| line.starts_with(m)) || line.ends_with("*/");
        let mark = ["#[", "@", "[", "template"].iter().any(|m| line.starts_with(m));
        if mark && lines.len() < 6 && !line.is_empty() {
            from = start;
            continue;
        }
        if !comment || ["include", "define", "endif", "if", "else", "undef", "pragma"].iter().any(|d| line.strip_prefix('#').is_some_and(|l| l.trim_start().starts_with(d))) {
            break;
        }
        lines.push(line);
        from = start;
    }
    lines.reverse();
    let bare: Vec<&str> = lines.iter().map(|l| l.trim_start_matches(['/', '*', '#', '!', '-', '<', ' ']).trim_end_matches(['/', '*', ' '])).collect();
    tidy(&bare.join("\n"))
}

/// The first paragraphs of a documentation, without its lists of parameters.
pub fn tidy(doc: &str) -> String {
    let mut out = String::new();
    for line in doc.lines().map(str::trim) {
        let low = line.to_ascii_lowercase();
        let section = ["@param", "@return", "@throws", "@template", "@example", "@see", "@since", "@var", ":param", "args:", "arguments:", "parameters", "returns:", "returns\n", ">>>", "```", "# examples", "examples", "example:", "@tparam", "\\param", "@typedef", "@yield", "@overload", "=begin", "----"]
            .iter()
            .any(|m| low.starts_with(m));
        if section && !out.is_empty() {
            break;
        }
        let line = line.trim_start_matches("@brief").trim_start_matches("\\brief").trim_start_matches("@description").trim();
        if line.is_empty() || section && !low.starts_with("@return") {
            if out.len() > 120 {
                break;
            }
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        // `<summary>`, `{@link x}`, `<p>`
        let mut inside = false;
        for c in line.chars() {
            match c {
                '<' if line.contains('>') => inside = true,
                '>' if inside => inside = false,
                _ if inside => {}
                _ => out.push(c),
            }
        }
        if out.len() > ABOUT {
            break;
        }
    }
    let mut end = out.len().min(ABOUT);
    while !out.is_char_boundary(end) {
        end -= 1;
    }
    out.truncate(end);
    out
}

/// On one line, without decorators nor attributes.
fn signature(head: &str, lang: Lang) -> String {
    let kept = head.lines().map(str::trim).skip_while(|l| l.starts_with("@") || l.starts_with("#[") || l.is_empty() || l.starts_with("//") || l.starts_with("///"));
    let mark = if matches!(lang, Lang::Ruby | Lang::Python) { " #" } else { " //" };
    let text = kept.map(|l| l.split(mark).next().unwrap_or(l)).collect::<Vec<_>>().join(" ");
    let mut text = text.as_str();
    while let Some(less) = ["=>", "{", " ", ":", ";", "="].iter().find_map(|e| text.strip_suffix(e)) {
        text = less;
    }
    let text = if lang == Lang::Python { text.trim_start_matches("def ") } else { text };
    let mut out = String::new();
    for word in text.split_whitespace() {
        if out.len() + word.len() > 180 {
            out.push('…');
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// One name of a declaration: module, name, and whether it was raised.
struct Shown {
    module: String,
    name: String,
    raised: bool,
}

fn publish<'a>(shape: &Shape, modules: &'a HashMap<String, Module>) -> Vec<Entry> {
    let mut best: HashMap<(&'a str, usize), Shown> = HashMap::new();
    let mut offer = |key: (&'a str, usize), new: Shown| {
        let cost = |s: &Shown| (s.name.matches('.').count() + s.module.matches(['.', '/', ':']).count(), s.module.len() + s.name.len());
        match best.entry(key) {
            std::collections::hash_map::Entry::Vacant(v) => {
                v.insert(new);
            }
            std::collections::hash_map::Entry::Occupied(mut o) => {
                if (cost(&new), &new.module, &new.name) < (cost(o.get()), &o.get().module, &o.get().name) {
                    o.insert(new);
                }
            }
        }
    };
    let mut doors: Vec<(&str, String)> = if shape.doors.is_empty() {
        let private = |k: &str| k.split('/').any(|p| p.starts_with('_') || matches!(p, "tests" | "test" | "testing" | "internal" | "vendor" | "_vendor"));
        modules
            .keys()
            .filter(|k| !private(k))
            .map(|k| {
                let said = match shape.lang.family() {
                    Lang::Python => k.replace('/', "."),
                    Lang::Go if k.is_empty() => shape.name.clone(),
                    Lang::Go => format!("{}/{k}", shape.name).trim_start_matches('/').to_owned(),
                    Lang::C => format!("<{k}>"),
                    Lang::Php if !modules[k.as_str()].space.is_empty() => modules[k.as_str()].space.clone(),
                    _ => shape.name.clone(),
                };
                (k.as_str(), said)
            })
            .collect()
    } else {
        shape.doors.iter().filter_map(|(k, said)| Some((modules.get_key_value(k)?.0.as_str(), said.clone()))).collect()
    };
    doors.sort();
    let mut known = HashMap::new();
    for (key, said) in doors {
        for (module, decl, name) in shown(modules, key, 0, &mut known).iter() {
            offer((module, *decl), Shown { module: said.clone(), name: name.clone(), raised: *module != key });
        }
    }
    let mut out: Vec<Entry> = best
        .into_iter()
        .map(|((key, i), shown)| {
            let module = &modules[key];
            let d = &module.decls[i];
            Entry {
                name: shown.name,
                from: shown.module,
                signature: d.signature.clone(),
                asked: Vec::new(),
                about: d.about.clone(),
                file: d.file.to_string(),
                line: d.line,
                uses: 0,
                raised: shown.raised,
                does: d.does.clone(),
                does_meaning: d.does_meaning.clone(),
            }
        })
        .collect();
    out.sort_by(|a, b| (&a.from, &a.name, a.line).cmp(&(&b.from, &b.name, b.line)));
    // Overloads: the first that says something.
    out.dedup_by(|b, a| {
        let same = a.from == b.from && a.name == b.name;
        if same && a.about.is_empty() {
            std::mem::swap(a, b);
        }
        same
    });
    out.truncate(MOST);
    out
}

/// What a module shows: `(module, declaration, name)`.
type List<'a> = Rc<Vec<(&'a str, usize, String)>>;

/// Each module is worked out once; one that shows itself through others adds
/// nothing the second time.
fn shown<'a>(modules: &'a HashMap<String, Module>, key: &str, depth: usize, known: &mut HashMap<&'a str, List<'a>>) -> List<'a> {
    let found = modules.get_key_value(key).or_else(|| modules.get_key_value(format!("{key}/index").as_str()));
    let Some((key, module)) = found else { return List::default() };
    if let Some(list) = known.get(key.as_str()) {
        return list.clone();
    }
    if depth > 24 {
        return List::default();
    }
    known.insert(key, List::default());
    let allowed = |name: &str| module.only.as_ref().map_or(!name.starts_with('_'), |o| o.contains(name));
    let first = |name: &str| name.split('.').next().unwrap_or("").to_owned();
    let mut out: Vec<(&str, usize, String)> = Vec::new();
    for (i, d) in module.decls.iter().enumerate() {
        if !d.hidden && allowed(&d.top) {
            out.push((key, i, d.name.clone()));
        }
        if !last(&d.name).starts_with('_') {
            let also = module.also.iter().filter(|(from, to)| *from == d.top && allowed(to));
            out.extend(also.map(|(from, to)| (key.as_str(), i, format!("{to}{}", &d.name[from.len()..]))));
        }
    }
    let shows = if module.discreet && module.only.is_none() { &[][..] } else { &module.shows[..] };
    for (from, name, alias) in shows {
        for (m, i, own) in shown(modules, from, depth + 1, known).iter() {
            if name == "*" {
                if module.only.is_none() || allowed(&first(own)) {
                    out.push((m, *i, if alias == "*" { own.clone() } else { format!("{alias}.{own}") }));
                }
            } else if let Some(rest) = own.strip_prefix(name.as_str()).filter(|r| (r.is_empty() || r.starts_with('.')) && allowed(alias)) {
                out.push((m, *i, format!("{alias}{rest}")));
            }
        }
    }
    for (inner, alias) in &module.holds {
        out.extend(shown(modules, inner, depth + 1, known).iter().map(|(m, i, own)| (*m, *i, format!("{alias}.{own}"))));
    }
    out.sort_by(|a, b| (a.0, a.1, a.2.len(), &a.2).cmp(&(b.0, b.1, b.2.len(), &b.2)));
    // The two shortest names of each are enough for those above to choose.
    let mut count = 0;
    let mut before = ("", usize::MAX);
    out.retain(|(m, i, _)| {
        count = if before == (*m, *i) { count + 1 } else { 0 };
        before = (m, *i);
        count < 3
    });
    out.truncate(2 * MOST);
    let out = List::new(out);
    known.insert(key, out.clone());
    out
}
