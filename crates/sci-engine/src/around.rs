//! What two pieces of code read from their own files. The same text does not do
//! the same with `RATE = 0.2` above one and `RATE = 0.07` above the other, nor
//! when each opens what is beside its file.
use crate::pair::Text;
use crate::modules::{self, file_of, from_top, may_be_one};
use crate::{untyped, words};
use sci_dup::record::{for_builds, What};
use sci_dup::diff::Swap;
use sci_dup::Diff;
use sci_run::{ParamKind, Parameter, Verdict};
use sci_uast::{flag, tied, Kind, Lang, NodeId, Op, Role, Tree, NONE};
use std::collections::HashSet;
use std::path::Path;
use std::sync::OnceLock;

#[derive(Default, Debug)]
pub struct Around {
    /// Seen to differ: what is said on each side.
    pub differs: Vec<(String, String)>,
    /// What has to be true for both to do the same.
    pub granted: Vec<String>,
    /// Other files that were read for it.
    pub read: Vec<String>,
}

/// Values followed from one to the next, at most.
const DEEP: usize = 5;
/// Letters of a value told; two that start the same are told by their files.
const TOLD: usize = 40;

/// What a line keeps of each side of a difference.
const LINE: usize = 60;

/// A piece of a file: a function, or statements.
pub type Piece<'a> = (&'a Text, &'a [NodeId]);

/// Files that say where a package starts.
const PACKAGES: [&str; 9] = ["package.json", "pyproject.toml", "setup.py", "Cargo.toml", "go.mod", "composer.json", "Package.swift", "pom.xml", "build.gradle"];

/// Are both files built as one? `root`: the project.
pub(crate) fn one_package(root: &Path, a: &str, b: &str) -> bool {
    let of = |path: &str| {
        let holds = |d: &&Path| PACKAGES.iter().any(|p| root.join(d).join(p).exists());
        Path::new(path).ancestors().skip(1).find(holds).map(Path::to_path_buf)
    };
    of(a) == of(b)
}

pub fn around(root: &Path, a: Piece, b: Piece) -> Around {
    let mut out = Around::default();
    let built = [a, b].map(|(text, nodes)| nodes.iter().flat_map(|n| builds(text, *n)).collect::<Vec<_>>());
    if built[0] != built[1] {
        out.granted = built.concat().into_iter().map(|mark| format!("what `{mark}` leaves out is not needed where the other is")).collect();
        out.granted.sort_unstable();
        out.granted.dedup();
    }
    // Two classes of one file have methods and constants of their own.
    let one_file = a.0.path == b.0.path && a.0.source == b.0.source;
    let class = |(text, nodes): Piece| nodes.first().and_then(|n| holder(text, *n));
    let classes = [class(a), class(b)];
    if one_file && classes[0] == classes[1] {
        return out;
    }
    let mut seen = HashSet::new();
    let mut todo: Vec<(String, Way, usize)> = free(a).intersection(&free(b)).map(|(name, way)| (name.clone(), *way, 0)).collect();
    todo.sort_unstable();
    let mut code = [a, b].map(|(text, nodes)| nodes.iter().map(|n| written(text, *n)).collect::<Vec<_>>());
    let packages = [a, b].map(|p| Package { root, path: &p.0.path, files: OnceLock::new() });
    // Two files of one folder are one package.
    let apart = folder(&a.0.path) != folder(&b.0.path);
    while let Some((name, way, depth)) = todo.pop() {
        if !seen.insert((name.clone(), way)) {
            continue;
        }
        let own = way != Way::Bare;
        let find = |i: usize| {
            let class = classes[i].as_deref().filter(|_| own);
            declared([a, b][i], &name, way).or_else(|| packages[i].code(&name, class).filter(|_| apart || own))
        };
        let (x, y) = match (find(0), find(1)) {
            (Some(x), Some(y)) => (x, y),
            (x, y) => {
                match x.or(y) {
                    // One has it in its file, the other from elsewhere.
                    Some(Said::Value { .. }) if !own && !one_file && depth == 0 => out.granted.push(format!("`{name}` is the same in both files")),
                    // What one imports is there without a word for the other.
                    Some(Said::From(..)) if !own && depth == 0 => out.granted.push(format!("`{name}` is the same in both files")),
                    // Or from the class it extends.
                    Some(Said::Code(_)) if way == Way::Called => out.granted.push(format!("`{name}` does the same in both classes")),
                    _ => {}
                }
                continue;
            }
        };
        // `import Pool = lib.Pool`: whose it is, its file does not say.
        let lent = |said: &Said, (text, _): Piece| matches!(said, Said::Value { node, .. } if text.tree.node(*node).kind == Kind::Member && text.tree.name(*node) == name);
        if let ([true, _] | [_, true], false) = ([lent(&x, a), lent(&y, b)], matches!((&x, &y), (Said::Value { node: m, .. }, Said::Value { node: n, .. }) if plain(a.0, *m) == plain(b.0, *n))) {
            out.granted.push(format!("`{name}` is the same in both files"));
            continue;
        }
        match (x, y) {
            (Said::Code(m), Said::Code(n)) if one_file && m == n => {}
            (Said::From(m), Said::From(n)) if m.name == n.name && m.module == n.module && (one_file || m.file(root, a.0) == n.file(root, b.0)) => {}
            (Said::Value { node: m, .. }, Said::Value { node: n, .. }) if one_file && m == n => {}
            (Said::Code(m), Said::Code(n)) if alike((a.0, &m), (b.0, &n)) => {
                code[0].extend(m.iter().map(|n| written(a.0, *n)));
                code[1].extend(n.iter().map(|m| written(b.0, *m)));
                if depth < DEEP {
                    let mut used: Vec<(String, Way)> = free((a.0, &m)).into_iter().collect();
                    used.sort_unstable();
                    todo.extend(used.into_iter().map(|(n, way)| (n, way, depth + 1)));
                }
            }
            (Said::Value { node: m, state: s }, Said::Value { node: n, state: t }) => {
                let (x, y) = (plain(a.0, m), plain(b.0, n));
                if x != y && !(untyped(a.0, b.0) && untyped::same((a.0, m), (b.0, n))) {
                    out.differs.push(values(&name, (a.0, m), (b.0, n)));
                    continue;
                }
                if (s || t) && !one_file {
                    out.granted.push(format!("the two files may share `{name}`"));
                }
                code[0].push(written(a.0, m));
                code[1].push(written(b.0, n));
                if depth < DEEP {
                    todo.extend(names(&a.0.tree, m, &HashSet::new()).into_iter().map(|n| (n, Way::Bare, depth + 1)));
                }
            }
            (x, y) => {
                let (x, y) = (x.home(root, a.0, &name), y.home(root, b.0, &name));
                out.read.extend([(&x, a), (&y, b)].into_iter().filter_map(|(x, of)| x.file().filter(|p| *p != of.0.path).map(str::to_owned)));
                match x.same(&y, root, a.0.tree.lang, [&a.0.path, &b.0.path]) {
                    // Each has its own, that it may change.
                    Some(true) if x.file() != y.file() && (x.state() || y.state()) => out.granted.push(format!("the two files may share `{name}`")),
                    Some(true) => {}
                    Some(false) => out.differs.push(Home::told(&x, &y, &name)),
                    None => out.granted.push(format!("`{name}` is the same in both files")),
                }
            }
        }
    }
    let tie = |i: usize, text: &Text| code[i].iter().find_map(|c| tied(text.tree.lang, c));
    let ties = [tie(0, a.0), tie(1, b.0)];
    if let Some(tie) = ties.into_iter().flatten().find(|t| !t.holds(&a.0.path, &b.0.path, one_package(root, &a.0.path, &b.0.path))) {
        out.differs.push((format!("`{}` in {}", tie.word, a.0.path), format!("`{}` in {}", tie.word, b.0.path)));
    }
    out.differs.sort_unstable();
    out.granted.sort_unstable();
    out.granted.dedup();
    out
}

impl Around {
    /// The same, said with the rest of what differs.
    pub fn tell(&self, diff: &mut Diff) {
        diff.swaps.extend(self.differs.iter().map(|(a, b)| Swap { what: Some(What::Literal), a: a.clone(), b: b.clone(), times: 1, lines: Vec::new() }));
        diff.granted.clone_from(&self.granted);
    }

    /// What executing both alone could not see.
    pub fn judge(self, verdict: Verdict) -> Verdict {
        let more = self.differs.into_iter().map(|(left, right)| Parameter { left, right, attribute: false, option: false, types: false, kind: ParamKind::Other });
        let mut parameters: Vec<Parameter> = more.collect();
        let mut verdict = match verdict {
            verdict if parameters.is_empty() => verdict,
            Verdict::Same => Verdict::Mergeable { parameters, shared: 0, places: 0, worlds: 0, coverage: Default::default(), assuming: Vec::new() },
            Verdict::Equal { worlds, coverage, assuming } => Verdict::Mergeable { parameters, shared: 0, places: 0, worlds, coverage, assuming },
            Verdict::Mergeable { parameters: known, shared, places, worlds, coverage, assuming } => {
                parameters.splice(0..0, known);
                Verdict::Mergeable { parameters, shared, places, worlds, coverage, assuming }
            }
            other => other,
        };
        if let Verdict::Equal { assuming, .. } | Verdict::Mergeable { assuming, .. } = &mut verdict {
            assuming.extend(self.granted);
        }
        verdict
    }
}

/// The marks of Rust that say in which builds a function is: they are not compared with the code.
fn builds(text: &Text, node: NodeId) -> impl Iterator<Item = &str> {
    let tree = &text.tree;
    let marks = tree.with_role(node, Role::Decorator).filter(move |d| for_builds(tree, *d));
    marks.map(move |d| written(text, d))
}

fn written(text: &Text, node: NodeId) -> &str {
    let n = text.tree.node(node);
    text.source.get(n.start as usize..n.end as usize).unwrap_or("")
}

/// Two names and where they come from; of a long path, the end, or what comes from where they part.
fn homes(a: (&str, &str), b: (&str, &str)) -> (String, String) {
    let of = |(name, path): (&str, &str)| format!("{name} of {path}");
    let mark = |path: &str| if path.contains('/') { '/' } else { '.' };
    let after = |path: &str| if path.contains('/') { ".../" } else { "..." };
    let ends = |path: &'_ str| -> Vec<usize> { path.match_indices(mark(path)).map(|s| s.0 + 1).collect() };
    let end = |(name, path): (&str, &str)| {
        let room = LINE.checked_sub(name.len() + " of .../".len())?;
        let at = ends(path).into_iter().find(|at| path.len() - at <= room)?;
        Some(format!("{name} of {}{}", after(path), &path[at..]))
    };
    let short = |at| if of(at).len() <= LINE { of(at) } else { end(at).unwrap_or_else(|| of(at)) };
    let (x, y) = (short(a), short(b));
    if x != y {
        return (x, y);
    }
    let shared = a.1.bytes().zip(b.1.bytes()).take_while(|(x, y)| x == y).count();
    let from = |(name, path): (&str, &str)| match ends(path).into_iter().rfind(|at| *at <= shared) {
        Some(at) => format!("{name} of {}{}", after(path), &path[at..]),
        None => of((name, path)),
    };
    (from(a), from(b))
}

/// Two values of one name, or their files when they start the same.
fn values(name: &str, a: (&Text, NodeId), b: (&Text, NodeId)) -> (String, String) {
    let told = |(text, node): (&Text, NodeId)| format!("{name} = {}", written(text, node).split_whitespace().collect::<Vec<_>>().join(" "));
    let start = |s: &str| s.chars().take(name.len() + TOLD).collect::<String>();
    let (x, y) = (told(a), told(b));
    if start(&x) == start(&y) { homes((name, &a.0.path), (name, &b.0.path)) } else { (x, y) }
}

/// A value without its layout nor the kind of its quotes.
fn plain(text: &Text, node: NodeId) -> String {
    let quote = |t: &&str| t.replace(['"', '`'], "'");
    words::Stretch::node(text, node).tokens().iter().map(quote).collect::<Vec<_>>().join(" ")
}

/// Names read from around `within`; `locals` are its own.
fn names(tree: &Tree, within: NodeId, locals: &HashSet<&str>) -> Vec<String> {
    // `new Client()` runs it; a type that is only written does nothing.
    let runs = |n: &sci_uast::Node| n.kind == Kind::Name || n.kind == Kind::Type && n.role == Role::Callee;
    let read = |id: &NodeId| runs(tree.node(*id)) && !locals.contains(tree.name(*id));
    tree.subtree(within).filter(read).map(|id| tree.name(id).to_owned()).filter(|n| !["", "_"].contains(&&**n)).collect()
}

/// How a name is said: alone, or through its own class, `self.RATE`, `Self::MAX`, `self.ask()`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Way {
    Bare,
    Own,
    Called,
}

/// The names a piece reads from its file.
fn free((text, nodes): Piece) -> HashSet<(String, Way)> {
    let tree = &text.tree;
    let mut out = HashSet::new();
    for node in nodes {
        let locals = words::locals(tree, *node);
        out.extend(names(tree, *node, &locals).into_iter().map(|n| (n, Way::Bare)));
        let (class, itself) = (holder(text, *node), receiver(text, *node));
        for id in tree.subtree(*node).filter(|id| tree.node(*id).kind == Kind::Member) {
            let own = tree.child(id, Role::Object).is_some_and(|o| {
                let n = tree.node(o);
                n.kind == Kind::This || matches!(n.kind, Kind::Name | Kind::Type) && (["self", "cls", "Self", "static"].contains(&tree.name(o)) || [class.as_deref(), itself].contains(&Some(tree.name(o))))
            });
            if own {
                let way = if tree.node(id).role == Role::Callee { Way::Called } else { Way::Own };
                out.insert((tree.name(id).to_owned(), way));
            }
        }
    }
    out
}

/// The class a node is written in, if any.
fn class_of(text: &Text, node: NodeId) -> Option<NodeId> {
    let up = |n: &NodeId| Some(text.parents[*n as usize]).filter(|p| *p != NONE);
    std::iter::successors(up(&node), up).find(|n| text.tree.node(*n).kind == Kind::Class && text.tree.node(*n).op != Op::Namespace)
}

/// The function a node is written in, or is: the one that no other holds.
fn outermost(text: &Text, node: NodeId) -> Option<NodeId> {
    let up = |n: &NodeId| Some(text.parents[*n as usize]).filter(|p| *p != NONE);
    std::iter::successors(Some(node), up).filter(|n| text.tree.node(*n).kind == Kind::Function).last()
}

/// Whether methods are written outside of their class, with its name before theirs.
fn outside_of_class(lang: Lang) -> bool {
    matches!(lang, Lang::Go | Lang::C | Lang::Cpp)
}

/// The name of the class whose own a node is: `A` in `class A`, `func (a *A) run()` and `void A::run()`.
fn holder(text: &Text, node: NodeId) -> Option<String> {
    if let Some(class) = class_of(text, node) {
        let name = text.tree.name(class);
        return Some(if name.is_empty() { format!("#{class}") } else { name.to_owned() });
    }
    let (owner, _) = outermost(text, node).filter(|_| outside_of_class(text.tree.lang)).and_then(|f| text.tree.name(f).rsplit_once('.'))?;
    owner.rsplit('.').next().map(str::to_owned)
}

/// What a method of Go calls its own object: `a` in `func (a *A) run()`.
fn receiver(text: &Text, node: NodeId) -> Option<&str> {
    let tree = &text.tree;
    let f = outermost(text, node).filter(|f| tree.lang == Lang::Go && tree.name(*f).contains('.'))?;
    tree.child(f, Role::Param).map(|p| tree.name(p)).filter(|n| !n.is_empty() && *n != "_")
}

enum Said {
    /// Its value; `state`: it changes while the program runs.
    Value { node: NodeId, state: bool },
    /// The module it is taken from, as seen from the top, with its name there.
    From(Import),
    /// The functions or the classes of that name in the file.
    Code(Vec<NodeId>),
    /// The same in another file.
    There(Box<Text>, Vec<NodeId>),
}

/// A name taken from a module; no name, `*` or `default` when it stands for the module.
struct Import {
    module: String,
    name: String,
}

impl Import {
    fn file(&self, root: &Path, text: &Text) -> Option<String> {
        file_of(root, text.tree.lang, &text.path, &self.module)
    }

    fn whole(&self) -> bool {
        ["", "*", "default"].contains(&&*self.name)
    }
}

impl Said {
    /// The code it stands for, or where it stops being followed.
    fn home<'a>(self, root: &Path, text: &'a Text, name: &str) -> Home<'a> {
        let mut import = match self {
            Said::Value { node, state } => return Home::Code(Code::Here(text, vec![node]), state),
            Said::Code(nodes) => return Home::Code(Code::Here(text, nodes), false),
            Said::There(text, nodes) => return Home::Code(Code::There(text, nodes), false),
            Said::From(import) => import,
        };
        let lang = text.tree.lang;
        let mut from = text.path.clone();
        for _ in 0..DEEP {
            let Some(path) = file_of(root, lang, &from, &import.module) else {
                return Home::Module { file: None, import, open: false };
            };
            let there = if import.whole() { name } else { &import.name }.to_owned();
            if path == text.path {
                if let Some((nodes, state)) = held(text, &there) {
                    return Home::Code(Code::Here(text, nodes), state);
                }
            }
            let part = || file_of(root, lang, &from, &format!("{}{}{there}", import.module, if import.module.contains('/') { "/" } else { "." })).filter(|p| *p != path);
            let Some(other) = Text::open(root, &path) else { return Home::Module { file: Some(path), import, open: false } };
            if let Some((nodes, state)) = held(&other, &there).filter(|_| !matches!(&*import.name, "" | "*")) {
                return Home::Code(Code::There(other.into(), nodes), state);
            }
            if import.whole() {
                return Home::Module { file: Some(path), import, open: false };
            }
            let (next, open) = imported(&other, &there);
            let Some(next) = next else {
                // `from shop import stock`: a file of that folder.
                if let Some(path) = part() {
                    return Home::Module { file: Some(path), import: Import { name: String::new(), ..import }, open: false };
                }
                return Home::Module { file: Some(path), import, open };
            };
            (import, from) = (next, path);
        }
        Home::Module { file: None, import, open: true }
    }
}

/// Where a name leads.
enum Home<'a> {
    /// What it stands for; whether it changes while the program runs.
    Code(Code<'a>, bool),
    /// A module that is not read further; `open`: it hands on names that it does not say.
    Module { file: Option<String>, import: Import, open: bool },
}

impl Home<'_> {
    fn file(&self) -> Option<&str> {
        match self {
            Home::Code(code, _) => Some(code.path()),
            Home::Module { file, .. } => file.as_deref(),
        }
    }

    fn state(&self) -> bool {
        matches!(self, Home::Code(_, true))
    }

    /// Whether both lead to one thing, or to two that are written alike; `None` when that cannot be known.
    fn same(&self, other: &Self, root: &Path, lang: Lang, [a, b]: [&str; 2]) -> Option<bool> {
        let bare = |path: &str| path.rsplit_once('.').map_or(path, |(p, _)| p).to_owned();
        match (self, other) {
            (Home::Code(x, _), Home::Code(y, _)) => {
                let one = x.path() == y.path() && x.class() == y.class() && x.name() == y.name() || alike(x.code(), y.code());
                // A header announces what another file defines: `a.h` and `a.cpp` say the same one.
                let parted = matches!(lang, Lang::C | Lang::Cpp) && (x.announced() != y.announced() || x.class().is_some() && x.class() == y.class());
                match parted && !one {
                    true => (bare(x.path()).rsplit('/').next() == bare(y.path()).rsplit('/').next()).then_some(true),
                    false => Some(one),
                }
            }
            (Home::Module { file: x, import: m, open }, Home::Module { file: y, import: n, open: too }) => match (x, y) {
                (Some(x), Some(y)) if x == y => Some(m.name == n.name),
                // `import fs` and `import * as fs`: a library gives the same by both.
                (None, None) if modules::plain(lang, &m.module) == modules::plain(lang, &n.module) => Some(m.name == n.name || m.whole() && n.whole()),
                _ if *open || *too => None,
                (None, None) if modules::hands_on(lang, &m.module, &n.module) => None,
                (None, None) if modules::within(root, lang, a, &m.module, &n.module) || modules::within(root, lang, b, &n.module, &m.module) => None,
                (Some(file), None) if modules::of_the_crate(root, lang, file, &n.module) => None,
                (None, Some(file)) if modules::of_the_crate(root, lang, file, &m.module) => None,
                (Some(x), Some(y)) => Some(m.name == n.name && [x, y].map(|p| std::fs::read(root.join(p)).ok()).windows(2).all(|w| w[0].is_some() && w[0] == w[1])),
                _ => {
                    let said = |file: &Option<String>, m: &Import| file.as_deref().map_or(m.module.clone(), bare);
                    (!may_be_one(&said(x, m), &said(y, n))).then_some(false)
                }
            },
            (Home::Code(code, _), Home::Module { file, import, open }) | (Home::Module { file, import, open }, Home::Code(code, _)) => match file {
                _ if *open => None,
                Some(file) => (file != code.path()).then_some(false),
                None if modules::of_the_crate(root, lang, code.path(), &import.module) => None,
                None => {
                    let path = bare(code.path());
                    let last = import.module.rsplit(['/', '.']).next().unwrap_or("");
                    (!may_be_one(&path, &import.module) && !may_be_one(&path, last)).then_some(false)
                }
            },
        }
    }

    /// What is said of two that are not the same.
    fn told(x: &Self, y: &Self, name: &str) -> (String, String) {
        if let (Home::Code(m, _), Home::Code(n, _)) = (x, y) {
            if let (Some(c), Some(d)) = (m.class(), n.class()) {
                if c != d {
                    return (format!("{c}.{name}"), format!("{d}.{name}"));
                }
            }
            let value = |c: &Code| c.code().1.first().is_some_and(|n| !matches!(c.code().0.tree.node(*n).kind, Kind::Function | Kind::Class));
            if value(m) && value(n) {
                let of = |c: &'_ Code| c.code().1[0];
                return values(name, (m.code().0, of(m)), (n.code().0, of(n)));
            }
        }
        fn one<'h>(home: &'h Home, name: &'h str) -> (&'h str, &'h str) {
            match home {
                Home::Code(code, _) => (name, code.path()),
                Home::Module { file, import, .. } => (if import.whole() { name } else { &import.name }, file.as_deref().unwrap_or(&import.module)),
            }
        }
        homes(one(x, name), one(y, name))
    }
}

/// Functions or classes of one name, or a value, in the file of the piece or in another.
enum Code<'a> {
    Here(&'a Text, Vec<NodeId>),
    There(Box<Text>, Vec<NodeId>),
}

impl Code<'_> {
    fn code(&self) -> Piece<'_> {
        match self {
            Code::Here(text, nodes) => (text, nodes),
            Code::There(text, nodes) => (text, nodes),
        }
    }

    fn path(&self) -> &str {
        &self.code().0.path
    }

    fn name(&self) -> &str {
        let (text, nodes) = self.code();
        nodes.first().map_or("", |n| text.tree.name(*n))
    }

    /// Whether its body is elsewhere.
    fn announced(&self) -> bool {
        let (text, nodes) = self.code();
        nodes.iter().all(|n| text.tree.node(*n).is(flag::DECLARATION))
    }

    /// The class it is a method of.
    fn class(&self) -> Option<String> {
        let (text, nodes) = self.code();
        holder(text, *nodes.first()?).filter(|n| !n.starts_with('#'))
    }
}

/// Whether they are written alike, their locals and comments left out; in TypeScript, their types too.
fn alike(a: Piece, b: Piece) -> bool {
    let one = |(m, n): (&NodeId, &NodeId)| match [a.0.tree.node(*m).kind, b.0.tree.node(*n).kind] {
        _ if untyped(a.0, b.0) => untyped::same((a.0, *m), (b.0, *n)),
        [Kind::Function, Kind::Function] => words::same(&words::Stretch::function(a.0, *m), &words::Stretch::function(b.0, *n)),
        [x, y] => x == y && plain(a.0, *m) == plain(b.0, *n),
    };
    // What is only announced says nothing when its body is there: a prototype, an overload.
    let bodies = |(text, nodes): Piece| {
        let (announced, whole): (Vec<NodeId>, Vec<NodeId>) = nodes.iter().partition(|n| text.tree.node(**n).is(flag::DECLARATION));
        if whole.is_empty() { announced } else { whole }
    };
    let (x, y) = (bodies(a), bodies(b));
    x.len() == y.len() && x.iter().zip(&y).all(one)
}

fn untyped(a: &Text, b: &Text) -> bool {
    [a, b].iter().all(|t| t.tree.lang.family() == Lang::TypeScript)
}

/// Functions and classes at the top of a file.
fn tops(text: &Text, name: &str) -> Vec<NodeId> {
    let tree = &text.tree;
    let inside = |id: NodeId| {
        let up = |n: &NodeId| Some(text.parents[*n as usize]).filter(|p| *p != NONE);
        std::iter::successors(up(&id), up).any(|n| matches!(tree.node(n).kind, Kind::Function | Kind::Class))
    };
    let found: Vec<NodeId> = (0..tree.nodes.len() as NodeId).filter(|id| matches!(tree.node(*id).kind, Kind::Function | Kind::Class) && tree.name(*id) == name && !inside(*id)).collect();
    if found.iter().all(|id| tree.node(*id).op == Op::Impl) { Vec::new() } else { found }
}

/// What stands at the top of a file under a name, and whether it changes while the program runs.
fn held(text: &Text, name: &str) -> Option<(Vec<NodeId>, bool)> {
    let nodes = tops(text, name);
    if !nodes.is_empty() {
        return Some((nodes, false));
    }
    match declared((text, &[]), name, Way::Bare)? {
        Said::Value { node, state } => Some((vec![node], state)),
        _ => None,
    }
}

/// The module that a file takes a name from, and whether it hands on all that others hold.
fn imported(text: &Text, name: &str) -> (Option<Import>, bool) {
    let (tree, mut found, mut open) = (&text.tree, None, false);
    for id in 0..tree.nodes.len() as NodeId {
        let whole = tree.node(id).kind == Kind::Import && tree.with_role(id, Role::Child).next().is_none();
        if !whole && tree.node(id).kind != Kind::ImportName {
            continue;
        }
        let up = text.parents[id as usize];
        let module = if whole { tree.name(id) } else if up == NONE { "" } else { tree.name(up) };
        let within = || {
            let up = |n: &NodeId| Some(text.parents[*n as usize]).filter(|p| *p != NONE);
            let mut all: Vec<&str> = std::iter::successors(up(&id), up).filter(|n| tree.node(*n).kind == Kind::Class && tree.node(*n).op == Op::Namespace).map(|n| tree.name(n)).collect();
            all.reverse();
            all
        };
        let bound = match tree.child(id, Role::Target) {
            _ if whole && tree.lang != Lang::Go => continue,
            // `import "math/rand"` is said `rand`, `money/v2` is `money`.
            None if whole => module.rsplit('.').find(|p| !p.strip_prefix('v').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))).unwrap_or(""),
            None => tree.name(id),
            Some(target) => tree.name(target),
        };
        open |= bound == "*";
        if bound == name && bound != "*" {
            let there = if whole { "" } else { tree.name(id) };
            found = Some(Import { module: from_top(tree.lang, &text.path, &within(), module), name: there.to_owned() });
        }
    }
    (found, open)
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

/// The other files of a folder of Go: what they declare is seen without a word.
struct Package<'a> {
    root: &'a Path,
    path: &'a str,
    files: OnceLock<Vec<(String, String)>>,
}

impl Package<'_> {
    /// A function of the package, or a method of one of its types.
    fn code(&self, name: &str, class: Option<&str>) -> Option<Said> {
        if !self.path.ends_with(".go") {
            return None;
        }
        let files = self.files.get_or_init(|| {
            let folder = folder(self.path);
            let list = std::fs::read_dir(self.root.join(folder)).into_iter().flatten().flatten();
            let mut paths: Vec<String> = list.filter_map(|f| f.file_name().into_string().ok()).filter(|n| n.ends_with(".go") && !n.ends_with("_test.go")).collect();
            paths.sort_unstable();
            let full = |n: String| if folder.is_empty() { n } else { format!("{folder}/{n}") };
            paths.into_iter().map(full).filter(|p| p != self.path).filter_map(|p| crate::files::text(&self.root.join(&p)).ok().map(|t| (p, t))).collect()
        });
        let full = class.map_or(name.to_owned(), |c| format!("{c}.{name}"));
        let method = |line: &str| line.starts_with("func (") && line.contains(&format!(") {name}(")) && class.is_some_and(|c| line.contains(c));
        let holds = |text: &str| if class.is_some() { text.lines().any(method) } else { text.contains(&format!("func {name}(")) };
        files.iter().filter(|(_, text)| holds(text)).find_map(|(path, text)| {
            let text = Text::read(path, text.clone())?;
            let nodes = tops(&text, &full);
            (!nodes.is_empty()).then(|| Said::There(text.into(), nodes))
        })
    }
}

/// What a name stands for in the file of a piece, outside of any function.
fn declared((text, nodes): Piece, name: &str, way: Way) -> Option<Said> {
    let tree = &text.tree;
    let own = way != Way::Bare;
    // `$this->node` is not the method `node()`.
    let apart = way == Way::Own && matches!(tree.lang, Lang::Php | Lang::Java | Lang::Rust);
    let outside = |id: NodeId| {
        let up = |n: &NodeId| Some(text.parents[*n as usize]).filter(|p| *p != NONE);
        !std::iter::successors(up(&id), up).any(|n| tree.node(n).kind == Kind::Function)
    };
    let mine = nodes.first().and_then(|n| holder(text, *n));
    // Some languages see the names of the class without naming it.
    let bare = !matches!(tree.lang, Lang::Python | Lang::JavaScript | Lang::TypeScript | Lang::Php | Lang::Rust | Lang::Go);
    let near = |id: NodeId| match holder(text, id) {
        None => !own,
        class => (own || bare) && class == mine,
    };
    let called = |id: NodeId| if outside_of_class(tree.lang) { tree.name(id).rsplit('.').next() == Some(name) } else { tree.name(id) == name };
    // The piece itself, and the class it stands in, are not around it.
    let itself = |id: NodeId| {
        let up = |n: &NodeId| Some(text.parents[*n as usize]).filter(|p| *p != NONE);
        nodes.iter().any(|n| std::iter::successors(Some(*n), up).any(|n| n == id))
    };
    let (mut value, mut code, mut writes) = (None, Vec::new(), 0);
    for id in 0..tree.nodes.len() as NodeId {
        let n = tree.node(id);
        match n.kind {
            Kind::Let | Kind::Assign => {
                let mut targets = tree.with_role(id, Role::Target);
                let target = targets.next().filter(|_| targets.next().is_none());
                let names = target.is_some_and(|t| tree.name(t) == name && matches!(tree.node(t).kind, Kind::Name | Kind::Member));
                if !names {
                    continue;
                }
                let place = outside(id) && near(id) && target.is_some_and(|t| tree.node(t).kind == Kind::Name);
                match tree.child(id, Role::Value).filter(|_| place && n.op == Op::None && value.is_none()) {
                    Some(v) => value = Some(v),
                    None => writes += u32::from(place || !outside(id)),
                }
            }
            Kind::Function | Kind::Class if called(id) && !apart && outside(id) && near(id) && !itself(id) => code.push(id),
            _ => {}
        }
    }
    // An `impl` is of a type that is written elsewhere, when nothing else of that name is here.
    if code.iter().all(|c| tree.node(*c).op == Op::Impl) {
        code.clear();
    }
    let value = value.map(|node| {
        let v = tree.node(node);
        let empty = matches!(v.kind, Kind::List | Kind::Map | Kind::Set | Kind::Composite) && tree.with_role(node, Role::Child).next().is_none();
        let made = v.kind == Kind::Call && tree.with_role(node, Role::Arg).next().is_none();
        Said::Value { node, state: writes > 0 || empty || made }
    });
    value.or_else(|| match code.is_empty() {
        true => imported(text, name).0.filter(|_| !own).map(Said::From),
        false => Some(Said::Code(code)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(a: (&str, &str), b: (&str, &str)) -> Around {
        let [a, b] = [a, b].map(|(path, source)| Text::read(path, source.into()).expect("known language"));
        let node = |t: &Text| t.tree.functions().find(|f| crate::record::name(&t.tree, &t.parents, *f).ends_with('f')).expect("a function f");
        around(Path::new("/nowhere"), (&a, &[node(&a)]), (&b, &[node(&b)]))
    }

    #[test]
    fn a_long_path_is_told_by_its_end() {
        let told = |a: &str, b: &str| homes(("load", a), ("load", b));
        assert_eq!(told("a/one.ts", "a/two.ts"), ("load of a/one.ts".into(), "load of a/two.ts".into()));
        let folder = "web/src/views/orders/history/details/panels/edit";
        assert_eq!(told(&format!("{folder}/one.ts"), &format!("{folder}/two.ts")), ("load of .../views/orders/history/details/panels/edit/one.ts".into(), "load of .../views/orders/history/details/panels/edit/two.ts".into()));
        // The same end: what comes from where they part.
        let (x, y) = (format!("first/{folder}/one.ts"), format!("second/{folder}/one.ts"));
        assert_eq!(told(&x, &y), (format!("load of {x}"), format!("load of {y}")));
        let (x, y) = (format!("shop/first/{folder}/one.ts"), format!("shop/second/{folder}/one.ts"));
        assert_eq!(told(&x, &y), (format!("load of .../first/{folder}/one.ts"), format!("load of .../second/{folder}/one.ts")));
        assert_eq!(told("Shop.Orders.History.OfTheCustomer.Loading.ByDateAndPlace.OnceOnly", "Shop.Orders.History.OfTheProvider.Loading.ByDateAndPlace.OnceOnly"), ("load of ...OfTheCustomer.Loading.ByDateAndPlace.OnceOnly".into(), "load of ...OfTheProvider.Loading.ByDateAndPlace.OnceOnly".into()));
    }

    #[test]
    fn a_constant_of_the_file_is_a_part_of_the_function() {
        for (name, source, from, to) in [
            ("py", "RATE = 0.2\n\ndef f(x):\n    return x * RATE\n", "0.2", "0.07"),
            ("py", "BASE = 2\nRATE = BASE * 3\n\ndef f(x):\n    return x * RATE\n", "BASE = 2", "BASE = 5"),
            ("py", "class A:\n    RATE = 0.2\n    def f(self, x):\n        return x * self.RATE\n", "0.2", "0.07"),
            ("js", "const LIMIT = 4;\nfunction f(x) { return x > LIMIT; }\n", "4", "9"),
            ("ts", "const RE = /a+/g;\nexport const f = (x: string) => RE.test(x);\n", "a+", "b+"),
            ("go", "package a\n\nconst rate = 20\n\nfunc f(x int) int { return x * rate }\n", "20", "7"),
            ("go", "package a\n\nconst (\n\tone = 1\n\trate = 20\n)\n\nfunc f(x int) int { return x * rate }\n", "20", "7"),
            ("c", "#define LIMIT 4\nint f(int x) { return x > LIMIT; }\n", "4", "9"),
            ("rs", "const LIMIT: u32 = 4;\nfn f(x: u32) -> bool { x > LIMIT }\n", "= 4", "= 9"),
            ("cs", "class A {\n  private const int Max = 3;\n  static bool f(int x) { return x > Max; }\n}\n", "3", "8"),
            ("java", "class A {\n  static final int MAX = 3;\n  static boolean f(int x) { return x > MAX; }\n}\n", "3", "8"),
            ("kt", "const val MAX = 3\nfun f(x: Int): Boolean { return x > MAX }\n", "3", "8"),
            ("swift", "let limit = 3\nfunc f(x: Int) -> Bool { return x > limit }\n", "3", "8"),
            ("php", "<?php\nclass A {\n  const MAX = 3;\n  function f($x) { return $x > self::MAX; }\n}\n", "3", "8"),
            ("rb", "MAX = 3\ndef f(x)\n  x > MAX\nend\n", "3", "8"),
        ] {
            let other = source.replacen(from, to, 1);
            let paths = [format!("a/one.{name}"), format!("b/two.{name}")];
            let same = seen((&paths[0], source), (&paths[1], source));
            assert!(same.differs.is_empty() && same.granted.is_empty(), "{name}: {same:?}");
            let apart = seen((&paths[0], source), (&paths[1], &other));
            assert_eq!(apart.differs.len(), 1, "{name}: {apart:?}");
        }
    }

    #[test]
    fn a_function_of_one_name_is_another_function() {
        for (name, source, from, to) in [
            ("py", "def ask(n):\n    return count(n)\n\ndef f(x):\n    return ask(x)\n", "count", "price"),
            ("py", "def deep(n):\n    return n + 1\n\ndef ask(n):\n    return deep(n)\n\ndef f(x):\n    return ask(x)\n", "+ 1", "- 1"),
            ("ts", "function ask(n: string) { return count(n); }\nexport function f(x: string) { return ask(x); }\n", "count", "price"),
            ("go", "package a\n\nfunc ask(n int) int { return n + 1 }\n\nfunc f(x int) int { return ask(x) }\n", "+ 1", "- 1"),
            ("rs", "fn ask(n: u32) -> u32 { n + 1 }\nfn f(x: u32) -> u32 { ask(x) }\n", "+ 1", "- 1"),
            ("java", "class A {\n  static int ask(int n) { return n + 1; }\n  static int f(int x) { return ask(x); }\n}\n", "+ 1", "- 1"),
            ("rb", "def ask(n)\n  n + 1\nend\n\ndef f(x)\n  ask(x)\nend\n", "+ 1", "- 1"),
            ("php", "<?php\nfunction ask($n) { return $n + 1; }\nfunction f($x) { return ask($x); }\n", "+ 1", "- 1"),
        ] {
            let paths = [format!("a/one.{name}"), format!("b/two.{name}")];
            let same = seen((&paths[0], source), (&paths[1], source));
            assert!(same.differs.is_empty(), "{name}: {same:?}");
            let apart = seen((&paths[0], source), (&paths[1], &source.replacen(from, to, 1)));
            assert_eq!(apart.differs.len(), 1, "{name}: {apart:?}");
        }
        // A method of its own class, called through it; `f` of the one stands in the file of the other too.
        for (name, source, from, to) in [
            ("py", "class A:\n    def ask(self, n):\n        return n + 1\n    def f(self, x):\n        return self.ask(x)\n", "+ 1", "- 1"),
            ("py", "class A:\n    def deep(self, n):\n        return n + 1\n    def ask(self, n):\n        return self.deep(n)\n    def f(self, x):\n        return self.ask(x)\n", "+ 1", "- 1"),
            ("ts", "class A {\n  ask(n: number) { return n + 1; }\n  f(x: number) { return this.ask(x); }\n}\n", "+ 1", "- 1"),
            ("rs", "struct A;\nimpl A {\n    fn ask(&self, n: u32) -> u32 { n + 1 }\n    fn f(&self, x: u32) -> u32 { self.ask(x) }\n}\n", "+ 1", "- 1"),
            ("java", "class A {\n  int ask(int n) { return n + 1; }\n  int f(int x) { return this.ask(x); }\n}\n", "+ 1", "- 1"),
            ("php", "<?php\nclass A {\n  function ask($n) { return $n + 1; }\n  function f($x) { return $this->ask($x); }\n}\n", "+ 1", "- 1"),
            ("rb", "class A\n  def ask(n)\n    n + 1\n  end\n  def f(x)\n    self.ask(x)\n  end\nend\n", "+ 1", "- 1"),
            ("cs", "class A {\n  int ask(int n) { return n + 1; }\n  int f(int x) { return this.ask(x); }\n}\n", "+ 1", "- 1"),
            ("swift", "class A {\n  func ask(n: Int) -> Int { return n + 1 }\n  func f(x: Int) -> Int { return self.ask(n: x) }\n}\n", "+ 1", "- 1"),
            ("kt", "class A {\n  fun ask(n: Int): Int { return n + 1 }\n  fun f(x: Int): Int { return this.ask(x) }\n}\n", "+ 1", "- 1"),
            ("go", "package a\n\nfunc (a *A) ask(n int) int { return n + 1 }\n\nfunc (a *A) f(x int) int { return a.ask(x) }\n", "+ 1", "- 1"),
            ("go", "package a\n\nfunc (a A[T]) ask(n int) int { return n + 1 }\n\nfunc (a A[T]) f(x int) int { return a.ask(x) }\n", "+ 1", "- 1"),
            ("cpp", "class A {\n  int ask(int n) { return n + 1; }\n  int f(int x) { return this->ask(x); }\n};\n", "+ 1", "- 1"),
            ("cpp", "int A::ask(int n) { return n + 1; }\nint A::f(int x) { return this->ask(x); }\n", "+ 1", "- 1"),
            ("php", "<?php\nclass A {\n  static function ask($n) { return $n + 1; }\n  function f($x) { return static::ask($x); }\n}\n", "+ 1", "- 1"),
            ("php", "<?php\nclass A {\n  static function ask($n) { return $n + 1; }\n  function f($x) { return self::ask($x); }\n}\n", "+ 1", "- 1"),
            ("rs", "struct A;\nimpl A {\n    fn ask(n: u32) -> u32 { n + 1 }\n    fn f(&self, x: u32) -> u32 { Self::ask(x) }\n}\n", "+ 1", "- 1"),
            // Its class is not said.
            ("cpp", "class A {\n  int ask(int n) { return n + 1; }\n  int f(int x) { return ask(x); }\n};\n", "+ 1", "- 1"),
            ("cpp", "int A::ask(int n) { return n + 1; }\nint A::f(int x) { return ask(x); }\n", "+ 1", "- 1"),
            ("cs", "class A {\n  int ask(int n) { return n + 1; }\n  int f(int x) { return ask(x); }\n}\n", "+ 1", "- 1"),
            ("java", "class A {\n  int ask(int n) { return n + 1; }\n  int f(int x) { return ask(x); }\n}\n", "+ 1", "- 1"),
            ("kt", "class A {\n  fun ask(n: Int): Int { return n + 1 }\n  fun f(x: Int): Int { return ask(x) }\n}\n", "+ 1", "- 1"),
            ("swift", "class A {\n  func ask(n: Int) -> Int { return n + 1 }\n  func f(x: Int) -> Int { return ask(n: x) }\n}\n", "+ 1", "- 1"),
            ("rb", "class A\n  def ask(n)\n    n + 1\n  end\n  def f(x)\n    ask(x)\n  end\nend\n", "+ 1", "- 1"),
        ] {
            let paths = [format!("a/one.{name}"), format!("b/two.{name}")];
            let same = seen((&paths[0], source), (&paths[1], source));
            assert!(same.differs.is_empty(), "{name}: {same:?}");
            let other = source.replacen(from, to, 1).replace('A', "B");
            let apart = seen((&paths[0], source), (&paths[1], &other));
            assert!(matches!(&apart.differs[..], [(a, b)] if a.starts_with("A.") && b.starts_with("B.")), "{name}: {source} {apart:?}");
        }
        // Two blocks of one type, and a method of another type of the file.
        let blocks = "struct A;\nimpl A {\n    fn ask(&self, n: u32) -> u32 { n + 1 }\n}\nimpl A {\n    fn f(&self, x: u32) -> u32 { self.ask(x) }\n}\nstruct C;\nimpl C {\n    fn ask(&self, n: u32) -> u32 { n }\n}\n";
        assert_eq!(seen(("a.rs", blocks), ("b.rs", &blocks.replace("+ 1", "- 1"))).differs.len(), 1);
        assert!(seen(("a.rs", blocks), ("b.rs", &blocks.replace("-> u32 { n }", "-> u32 { 0 }"))).differs.is_empty());
        // The same method of two types; one that is given a copy of its object changes nothing of it.
        for (one, two, apart) in [("*A", "*B", 0), ("*A", "A", 1), ("*A[T]", "*B[T]", 0)] {
            let of = |class: &str| format!("package a\n\nfunc (a {class}) ask(n int) int {{ return n + 1 }}\n\nfunc (a {class}) f(x int) int {{ return a.ask(x) }}\n");
            assert_eq!(seen(("a.go", &of(one)), ("b.go", &of(two))).differs.len(), apart, "{one} {two}");
        }
        let cpp = "int A::ask(int n) { return n + 1; }\nint A::f(int x) { return ask(x); }\n";
        assert!(seen(("a.cpp", cpp), ("b.cpp", &cpp.replace("A::", "B::"))).differs.is_empty());
        let two = |of: &str| format!("package a\n\nfunc (a *A) ask(n int) int {{ return n + 1 }}\n\nfunc (c *C) ask(n int) int {{ return {of} }}\n\nfunc (a *A) f(x int) int {{ return a.ask(x) }}\n");
        assert!(seen(("a.go", &two("n")), ("b.go", &two("0"))).differs.is_empty());
        let two = "class A:\n    def ask(self, n):\n        return n + 1\n    def f(self, x):\n        return self.ask(x)\n\nclass B:\n    def ask(self, n):\n        return n - 1\n    def f(self, x):\n        return self.ask(x)\n";
        // A field is not the method of its name.
        let node = |of: &str| format!("<?php\nclass A {{\n  function f($x) {{ $this->node = $x; return $this->node; }}\n  function node(): {of} {{ return $this->node; }}\n}}\n");
        assert!(seen(("a.php", &node("One")), ("b.php", &node("Two"))).differs.is_empty());
        let one_file = |source: &str| {
            let text = Text::read("a.py", source.into()).unwrap();
            let all: Vec<NodeId> = text.tree.functions().filter(|f| text.tree.name(*f) == "f").collect();
            around(Path::new("/nowhere"), (&text, &all[..1]), (&text, &all[1..])).differs
        };
        assert_eq!(one_file(two), [("A.ask".to_owned(), "B.ask".to_owned())]);
        assert!(one_file(&two.replace("n - 1", "n + 1")).is_empty());
        let one_name = "class A:\n    def f(self, x):\n        return A(x)\n\nclass B:\n    def f(self, x):\n        return A(x)\n";
        assert!(one_file(one_name).is_empty(), "the class around the one is around nothing for the other");
        // What a page is built from writes types and fewer braces.
        let built = |sign: &str| format!("function ask(n) {{\n  if (n > 9)\n    return 9;\n  return n {sign} 1;\n}}\nfunction f(x) {{\n  return ask(x);\n}}\n");
        let source = "export function ask(n: number): number {\n  if (n > 9) return 9;\n  return n + 1;\n}\nexport function f(x: number): number {\n  return ask(x);\n}\n";
        assert!(seen(("a.ts", source), ("b.mjs", &built("+"))).differs.is_empty());
        assert_eq!(seen(("a.ts", source), ("b.mjs", &built("-"))).differs.len(), 1);
        // Each says no more than the types; all that are taken for another are told at once.
        let wrong: Vec<&str> = [
            ("function ask(n: string): string { return OF[n]!; }", "function ask(n) { return OF[n]; }"),
            ("function ask(n: unknown) { return (n as string).trim(); }", "function ask(n) { return n.trim(); }"),
            ("function ask(n: string) {\n  return n\n    .trim()\n    .replace(/[’“]/g, \"\");\n}", "function ask(n) {\n  return n.trim().replace(/[’“]/g, \"\");\n}"),
            ("function ask(n: string) { return n.replace(/a/g, (c) => OF[c]!); }", "function ask(n) { return n.replace(/a/g, (c) => OF[c]); }"),
            ("function ask(n: string): n is Name { return n === ` `; }", "function ask(n) { return n === \" \"; }"),
            ("const ask = (n: string): string => n + 1;", "var ask = (n) => n + 1;"),
            ("const ask: Record<string, number> = { a: 1 };", "var ask = { a: 1 };"),
            ("const ask = new Map<string, number>([[\"a\", 1]]);", "var ask = new Map([[\"a\", 1]]);"),
            ("const ask = [1, 2] as const;", "var ask = [1, 2];"),
            ("const ask = { a: 1 } satisfies Table;", "var ask = { a: 1 };"),
            ("const ask = 1_000;", "var ask = 1e3;"),
            ("const ask = \"\\n\\u0001\";", "var ask = `\n\\x01`;"),
            ("function ask(n: string) { if (n) return `${n as string}-`; }", "function ask(m) {\n  if (m) {\n    return `${m}-`;\n  }\n}"),
            ("function ask(n: string): string;\nfunction ask(n: unknown): string { return `a${n}`; }", "function ask(n) { return `a${n}`; }"),
            ("class ask { private n: number = 1; of(m: string): string { return m; } }", "class ask { n = 1; of(m) { return m; } }"),
        ].into_iter().filter(|(ts, js)| {
            let with = |ask: &str, sign: &str| format!("{ask}\nexport function f(x{sign}) {{ return use(ask, x); }}\n");
            !seen(("a.ts", &with(ts, ": string")), ("b.mjs", &with(js, ""))).differs.is_empty()
        }).map(|(ts, _)| ts).collect();
        assert!(wrong.is_empty(), "{wrong:#?}");
        for (ts, js) in [
            ("function ask(n: string) { return n ? 1 : 2; }", "function ask(n) { return n ? 2 : 1; }"),
            ("function ask(n: string, m: string) { return n + m; }", "function ask(n, m) { return m + n; }"),
            ("const ask = `a${1}`;", "var ask = `b${1}`;"),
            ("const ask = `a${1}`;", "var ask = `a${2}`;"),
            ("const ask = \"\\d\";", "var ask = \"\\w\";"),
            ("const ask = OF as Name;", "var ask = AT;"),
            ("function ask(n: string) { if (n) { a(); } b(); }", "function ask(n) { if (n) { a(); b(); } }"),
            ("async function ask(n: string) { return n; }", "function ask(n) { return n; }"),
        ] {
            let with = |ask: &str| format!("{ask}\nexport function f(x) {{ return use(ask, x); }}\n");
            assert_eq!(seen(("a.ts", &with(ts)), ("b.mjs", &with(js))).differs.len(), 1, "{ts} {js}");
        }
        // Its own name, and one written with other locals.
        assert!(seen(("a.py", "def f(x):\n    return f(x - 1)\n"), ("b.py", "def f(x):\n    return f(x - 2)\n")).differs.is_empty());
        assert!(seen(("a.py", "def ask(n):\n    return n + 1\n\ndef f(x):\n    return ask(x)\n"), ("b.py", "def ask(m):\n    # one more\n    return m + 1\n\ndef f(x):\n    return ask(x)\n")).differs.is_empty());
    }

    #[test]
    fn what_is_taken_from_another_file_is_looked_for_there() {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in [
            ("shop/stock.py", "def ask(n):\n    return n + 1\n"), ("shop/price.py", "def ask(n):\n    return n - 1\n"), ("shop/again.py", "def ask(n):\n    return n + 1\n"),
            ("shop/__init__.py", "from .stock import ask\n"), ("one/rates.py", "RATE = 2\n"), ("two/rates.py", "RATE = 3\n"),
            ("go/t/a.go", "package t\n\nfunc (a *A) ask(n int) int { return n + 1 }\n"), ("go/t/b.go", "package t\n\nfunc (b *B) ask(n int) int { return n - 1 }\n"),
            ("go/a/ask.go", "package a\n\nfunc ask(n int) int { return n + 1 }\n"), ("go/b/ask.go", "package b\n\nfunc ask(n int) int { return n - 1 }\n"),
        ] {
            let at = dir.path().join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        let python = |path: &str, from: &str| Text::read(path, format!("from {from} import ask\n\ndef f(x):\n    return ask(x)\n")).unwrap();
        let of = |a: Text, b: Text| {
            let node = |t: &Text| t.tree.functions().find(|f| t.tree.name(*f) == "f").unwrap();
            around(dir.path(), (&a, &[node(&a)]), (&b, &[node(&b)])).differs
        };
        let stock = || python("shop/a.py", ".stock");
        assert_eq!(of(stock(), python("shop/b.py", ".price")), [("ask of shop/stock.py".to_owned(), "ask of shop/price.py".to_owned())]);
        for same in [".stock", "shop.stock", ".again", ".", "shop"] {
            assert!(of(stock(), python("shop/b.py", same)).is_empty(), "{same}");
        }
        // Another module, were it not read.
        assert_eq!(of(stock(), python("shop/b.py", "elsewhere")), [("ask of shop/stock.py".to_owned(), "ask of elsewhere".to_owned())]);
        let value = |from: &str| Text::read(&format!("{from}/v.py"), "from rates import RATE\n\ndef f(x):\n    return x * RATE\n".into()).unwrap();
        assert_eq!(of(value("one"), value("two")), [("RATE = 2".to_owned(), "RATE = 3".to_owned())], "each folder has its own `rates`");
        let own = Text::read("shop/stock.py", "def ask(n):\n    return n + 1\n\ndef f(x):\n    return ask(x)\n".into()).unwrap();
        assert!(of(own, stock()).is_empty(), "taken from the file of the other");
        let go = |package: &str| Text::read(&format!("go/{package}/f.go"), format!("package {package}\n\nfunc f(x int) int {{ return ask(x) }}\n")).unwrap();
        assert_eq!(of(go("a"), go("b")).len(), 1);
        let method = |path: &str, class: &str| Text::read(path, format!("package t\n\nfunc (a *{class}) f(x int) int {{ return a.ask(x) }}\n")).unwrap();
        let of = |a: Text, b: Text| {
            let node = |t: &Text| t.tree.functions().next().unwrap();
            around(dir.path(), (&a, &[node(&a)]), (&b, &[node(&b)])).differs
        };
        assert_eq!(of(method("go/t/c.go", "A"), method("go/t/d.go", "B")), [("A.ask".to_owned(), "B.ask".to_owned())]);
        assert!(of(method("go/t/c.go", "A"), method("go/t/d.go", "A")).is_empty());
    }

    #[test]
    fn one_thing_reached_by_two_ways_is_not_two() {
        let c = "#include \"a.h\"\nint Box::ask(int n) { return n + 1; }\nint Box::f(int x) { return ask(x); }\n";
        let h = "class Box {\n  int ask(int n);\n  int f(int x) { return ask(x); }\n};\n";
        let of = seen(("a.cpp", c), ("a.h", h));
        assert!(of.differs.is_empty() && of.granted.is_empty(), "{:?} {:?}", of.differs, of.granted);
        let of = seen(("a.cpp", c), ("b.hpp", h));
        assert!(of.differs.is_empty(), "{:?}", of.differs);
        assert_eq!(of.granted, ["`ask` is the same in both files"]);
        // An `impl` for the type of another is not that type.
        let rust = |more: &str| format!("use money::Money;\n{more}fn f(x: u32) -> u32 {{ Money::ask(x) }}\n");
        let of = seen(("a.rs", &rust("impl Shown for Money {\n    fn shown(&self) -> u32 { 1 }\n}\n")), ("b.rs", &rust("")));
        assert!(of.differs.is_empty() && of.granted.is_empty(), "{:?} {:?}", of.differs, of.granted);
        let ts = |from: &str| format!("import Pool = {from}.Pool;\nexport function f(x) {{ return new Pool(x); }}\n");
        let of = seen(("a.ts", &ts("lib")), ("b.ts", &ts("lib.inner")));
        assert!(of.differs.is_empty(), "{:?}", of.differs);
        assert_eq!(of.granted, ["`Pool` is the same in both files"]);
        assert!(seen(("a.ts", &ts("lib")), ("b.ts", &ts("lib"))).granted.is_empty());
        let rust = |name: &str| format!("fn f(x: Option<u32>) -> u32 {{\n    match x {{\n        Some({name}) => 1,\n        _ => 2,\n    }}\n}}\n");
        assert!(seen(("a.rs", &format!("use shown::Shown as _;\n{}", rust("_"))), ("b.rs", &rust("_"))).granted.is_empty());
    }

    #[test]
    fn a_crate_of_the_project_may_hand_on_what_it_holds() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("core/src")).unwrap();
        std::fs::write(dir.path().join("core/Cargo.toml"), "[package]\nname = \"shop-core\"\n\n[dependencies]\nmoney = \"1\"\n").unwrap();
        let file = |path: &str, from: &str| Text::read(path, format!("use {from};\nfn f(x: u32) -> u32 {{ ask(x) }}\n")).unwrap();
        let of = |from: &str| {
            let (a, b) = (file("core/src/a.rs", from), file("disk/src/b.rs", "shop_core::rates::ask_rate as ask"));
            let node = |t: &Text| t.tree.functions().next().unwrap();
            around(dir.path(), (&a, &[node(&a)]), (&b, &[node(&b)]))
        };
        let inner = of("rates::ask");
        assert!(inner.differs.is_empty(), "{:?}", inner.differs);
        assert_eq!(inner.granted, ["`ask` is the same in both files"]);
        assert_eq!(of("money::ask").differs.len(), 1);
    }

    #[test]
    fn one_name_taken_from_two_modules_is_two_things() {
        for (ending, one, two, said) in [
            ("py", "from legacy.money import ask\n\ndef f(x):\n    return ask(x)\n", "from modern.money import ask\n\ndef f(x):\n    return ask(x)\n", ["ask of legacy.money", "ask of modern.money"]),
            ("py", "from money import old as ask\n\ndef f(x):\n    return ask(x)\n", "from money import new as ask\n\ndef f(x):\n    return ask(x)\n", ["old of money", "new of money"]),
            ("py", "import old.money as ask\n\ndef f(x):\n    return ask.to(x)\n", "import new.money as ask\n\ndef f(x):\n    return ask.to(x)\n", ["ask of old.money", "ask of new.money"]),
            ("ts", "import { ask } from 'one';\nexport function f(x) { return ask(x); }\n", "import { ask } from 'two';\nexport function f(x) { return ask(x); }\n", ["ask of one", "ask of two"]),
            ("go", "package a\n\nimport \"math/rand\"\n\nfunc f(x int) int { return rand.Int(x) }\n", "package a\n\nimport \"crypto/rand\"\n\nfunc f(x int) int { return rand.Int(x) }\n", ["rand of math.rand", "rand of crypto.rand"]),
            ("java", "import a.Money;\nclass A {\n  static int f(int x) { return Money.ask(x); }\n}\n", "import b.Money;\nclass A {\n  static int f(int x) { return Money.ask(x); }\n}\n", ["Money of a", "Money of b"]),
            ("rs", "use crate::old::ask;\nfn f(x: u32) -> u32 { ask(x) }\n", "use crate::new::ask;\nfn f(x: u32) -> u32 { ask(x) }\n", ["ask of a/old", "ask of b/new"]),
            ("php", "<?php\nuse Old\\Money;\nfunction f($x) { return new Money($x); }\n", "<?php\nuse Fresh\\Money;\nfunction f($x) { return new Money($x); }\n", ["Money of Old", "Money of Fresh"]),
        ] {
            let paths = [format!("a/one.{ending}"), format!("b/two.{ending}")];
            let of = |a: &str, b: &str| seen((&paths[0], a), (&paths[1], b));
            assert_eq!(of(one, two).differs, [(said[0].to_owned(), said[1].to_owned())], "{one}");
            assert!(of(one, two).granted.is_empty(), "{one}");
            if ending != "rs" {
                assert!(of(one, one).differs.is_empty(), "{one}");
            }
        }
    }

    #[test]
    fn a_local_a_comment_and_the_layout_are_not() {
        let one = "MAX = [1, 2]\n\ndef f(x):\n    return MAX[x]\n";
        assert!(seen(("a.py", one), ("b.py", "MAX = [\n    1,\n    2,  # two\n]\n\ndef f(x):\n    return MAX[x]\n")).differs.is_empty());
        assert!(seen(("a.py", "x = 1\ndef f(x):\n    return x\n"), ("b.py", "x = 2\ndef f(x):\n    return x\n")).differs.is_empty());
    }

    #[test]
    fn what_cannot_be_compared_is_said() {
        let of = |a: &str, b: &str| seen(("a/x.js", a), ("b/y.js", b)).granted.join("; ");
        assert_eq!(of("const cache = new Map();\nfunction f(k) { return cache.get(k); }", "const cache = new Map();\nfunction f(k) { return cache.get(k); }"), "the two files may share `cache`");
        assert_eq!(of("import { db } from '@/db';\nfunction f(k) { return db.get(k); }", "import { db } from './db';\nfunction f(k) { return db.get(k); }"), "`db` is the same in both files");
        assert_eq!(of("import { db } from '@/db';\nfunction f(k) { return db.get(k); }", "function f(k) { return db.get(k); }"), "`db` is the same in both files");
        assert_eq!(of("import { db } from '../db';\nfunction f(k) { return db.get(k); }", "import { db } from '../db';\nfunction f(k) { return db.get(k); }"), "");
    }

    #[test]
    fn what_reads_beside_its_file() {
        let one = "import { readFileSync } from 'node:fs';\nconst here = new URL('./a.json', import.meta.url);\nexport function f() { return readFileSync(here); }\n";
        assert_eq!(seen(("a/x.ts", one), ("b/y.ts", one)).differs, [("`import.meta` in a/x.ts".to_owned(), "`import.meta` in b/y.ts".to_owned())]);
    }
}
