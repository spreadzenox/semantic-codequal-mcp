//! How a file names a function of another one, without a cycle and without a
//! new dependency between two packages.
use crate::project::{directory, Project};
use crate::view::{line_end, line_start, slice, Func};
use crate::{Edit, IMPORT};
use sci_engine::pair::Text;
use sci_resolve::unit::Ex;
use sci_uast::{Kind, Lang, NodeId, Role};

pub enum Named {
    /// By its own name, as things are.
    Here,
    /// Under the name of the copy, once this is written.
    Alias(Vec<Edit>),
}

pub fn same_package(from: &Func, to: &Func) -> bool {
    from.text.path == to.text.path || package(from.text, to.text).is_ok()
}

pub fn name(project: &Project, kept: &Func, other: &Func) -> Result<Named, String> {
    if kept.scope != 0 {
        return Err("it is not visible from another file".into());
    }
    direction(kept.text, other.text)?;
    match kept.text.tree.lang {
        Lang::Go => go(kept, other),
        Lang::Python => python(project, kept, other),
        Lang::JavaScript | Lang::TypeScript => script(project, kept, other),
        Lang::Rust => rust(project, kept, other),
        Lang::Kotlin => kotlin(project, kept, other),
        Lang::Swift => swift(project, kept, other),
        _ => Err("no file both could take it from".into()),
    }
}

pub fn direction(from: &Text, to: &Text) -> Result<(), String> {
    if sci_dup::is_test(&from.path) && !sci_dup::is_test(&to.path) {
        return Err("the code would depend on its tests".into());
    }
    Ok(())
}

/// The line `to` writes to call these functions of `from`, with the names a correction would give their module; nothing to
/// write where `to` sees them as it is. Whether loading `from` does more than declare is for the caller to say.
pub fn line(project: &Project, from: &str, to: &str, names: &[&str]) -> Result<Option<String>, String> {
    let (from, to) = (project.text(from), project.text(to));
    let (Some(from), Some(to)) = (from.as_ref(), to.as_ref()) else { return Err("one of the files cannot be read".into()) };
    if from.tree.lang.family() != to.tree.lang.family() {
        return Err("they are in two languages".into());
    }
    direction(from, to)?;
    let whole = if from.whole.is_empty() { &from.source } else { &from.whole };
    if let Some(name) = names.iter().find(|n| sci_langs::page::inside(&from.path, whole, n)) {
        let word = if [".vue", ".svelte", ".astro"].iter().any(|e| from.path.ends_with(e)) { "component" } else { "page" };
        return Err(format!("`{name}` stays inside its {word}: move it to a module that both import."));
    }
    let all = |open: &str, close: &str| if names.len() == 1 { names[0].to_owned() } else { format!("{open}{}{close}", names.join(", ")) };
    match from.tree.lang {
        Lang::Go => package(from, to).map(|()| None),
        Lang::Python => Ok(Some(format!("from {} import {}", python_path(project, from, to, true)?, names.join(", ")))),
        Lang::JavaScript | Lang::TypeScript if requires(project, from, to) => {
            let name = script_path(project, &from.path, Some(from), to)?;
            let quote = if to.source.matches('"').count() > to.source.matches('\'').count() { '"' } else { '\'' };
            Ok(Some(format!("const {{ {} }} = require({quote}{name}{quote}){}", names.join(", "), crate::call::ending(to, ";"))))
        }
        Lang::JavaScript | Lang::TypeScript => Ok(Some(crate::heads::line(to, &script_known(project, from, to)?, &names.join(", ")))),
        Lang::Rust => Ok(Some(format!("use {}::{};", rust_module(project, from, to)?, all("{", "}")))),
        Lang::Kotlin => {
            jvm_module(project, from, to)?;
            let package = jvm_package(from);
            match names {
                _ if package == jvm_package(to) => Ok(None),
                [name] if !package.is_empty() => Ok(Some(format!("import {package}.{name}"))),
                _ => Err("they are in two packages".into()),
            }
        }
        // Files of one module see each other without an import.
        Lang::Swift if crate::swift::one_module(project, from, to) => Ok(None),
        _ => Err("no file both could take it from".into()),
    }
}

/// What `to` has to write to call a function `name` that `from` will have.
pub fn helper(project: &Project, from: &Text, to: &Text, name: &str) -> Result<Vec<Edit>, String> {
    direction(from, to)?;
    let (at, line) = match from.tree.lang {
        Lang::Go => {
            package(from, to)?;
            return Ok(Vec::new());
        }
        _ if sci_dup::is_test(&from.path) => return Err("no file both could take it from".into()),
        Lang::Python => return Ok(vec![taken(to, &python_module(project, from, to)?, name, None)]),
        Lang::JavaScript | Lang::TypeScript => {
            let module = script_module(project, from, to)?;
            single(from)?;
            return Ok(vec![taken(to, &module, name, None)]);
        }
        Lang::Rust => rust_use(to, &format!("{}::{name}", rust_module(project, from, to)?)),
        // Files of one module see each other without an import.
        Lang::Swift if crate::swift::one_module(project, from, to) => return Ok(Vec::new()),
        _ => return Err("no file both could take it from".into()),
    };
    Ok(vec![insert(to, at, line)])
}

/// What the name of a file of Go can end with to be built there only; `unix`
/// and `other` say the same by custom.
const SYSTEMS: [&str; 29] = [
    "aix", "android", "darwin", "dragonfly", "freebsd", "illumos", "ios", "js", "linux", "netbsd", "openbsd", "plan9", "solaris", "wasip1",
    "windows", "unix", "other", "386", "amd64", "arm", "arm64", "loong64", "mips", "mips64", "ppc64", "ppc64le", "riscv64", "s390x", "wasm",
];

/// One package, whatever the file; the tests see it, not the reverse.
fn go(kept: &Func, other: &Func) -> Result<Named, String> {
    package(kept.text, other.text)?;
    if kept.name == other.name {
        return Err("two builds have it under one name".into());
    }
    Ok(Named::Here)
}

pub fn package(from: &Text, to: &Text) -> Result<(), String> {
    let package = |t: &Text| t.source.lines().find_map(|l| l.strip_prefix("package ").map(|p| p.trim().to_owned()));
    let limited = |t: &Text| t.source.starts_with("//go:build") || t.source.contains("\n//go:build") || t.source.contains("\n// +build");
    let system = |t: &Text| {
        let stem = t.path.trim_end_matches(".go").trim_end_matches("_test");
        stem.rsplit(['_', '/']).take(2).any(|s| SYSTEMS.contains(&s)) && stem.rsplit('/').next().is_some_and(|s| s.contains('_'))
    };
    if directory(&from.path) != directory(&to.path) || package(from) != package(to) {
        return Err("they are in two packages".into());
    }
    if from.path.ends_with("_test.go") && !to.path.ends_with("_test.go") {
        return Err("the code would depend on its tests".into());
    }
    if limited(from) || system(from) {
        return Err("it is only built for some systems".into());
    }
    Ok(())
}

/// Nothing else of the file may have the name.
fn unbound(project: &Project, other: &Func) -> bool {
    project.unit(&other.text.path).is_some_and(|u| u.exports.iter().filter(|(n, _)| **n == *other.name).count() <= 1)
}

/// After the last import of the head of the file.
pub fn after_imports(text: &Text) -> usize {
    let tree = &text.tree;
    let mut at = 0;
    for child in tree.tops() {
        let n = tree.node(child);
        match n.kind {
            Kind::Import => at = line_end(&text.source, n.end as usize),
            Kind::Literal if at == 0 => at = line_end(&text.source, n.end as usize),
            _ if at > 0 => break,
            _ => {}
        }
    }
    at
}

/// `use a::b;` after the others, or below what the file says of itself:
/// `//! …`, `#![allow(…)]` and the comment that comes before them.
fn rust_use(text: &Text, path: &str) -> (usize, String) {
    let source = &text.source;
    let at = after_imports(text);
    if at > 0 {
        // Among those of the crate, in their order.
        let tree = &text.tree;
        let own: Vec<NodeId> = tree.tops().into_iter().filter(|n| tree.node(*n).kind == Kind::Import && slice(text, *n).starts_with("use crate::")).collect();
        let new = format!("use {path};");
        let next = own.iter().find(|n| slice(text, **n) > new.as_str()).map(|n| line_start(source, tree.node(*n).start as usize));
        let at = next.or_else(|| own.last().map(|n| line_end(source, tree.node(*n).end as usize))).filter(|_| path.starts_with("crate::")).unwrap_or(at);
        return (at, new + "\n");
    }
    let (mut at, mut line) = (0, 0);
    while line < source.len() {
        let end = line_end(source, line);
        let said = source[line..end].trim();
        let note = said.starts_with("//") && !said.starts_with("///") && !said.starts_with("//!");
        if said.starts_with("//!") || said.starts_with("#![") || said.is_empty() && source[at..line].trim_start().starts_with("//") {
            at = end;
        } else if !said.is_empty() && !note {
            break;
        }
        line = end;
    }
    let above = if at == 0 || source[..at].ends_with("\n\n") { "" } else { "\n" };
    let below = if source[at..].starts_with('\n') { "" } else { "\n" };
    (at, format!("{above}use {path};\n{below}"))
}

/// A name to import: [`crate::heads`] finds where, once the code is written.
/// The same, for what only types say.
pub fn typed(text: &Text, module: &str, name: &str, alias: Option<&str>) -> Edit {
    let taken = taken(text, module, name, alias);
    Edit { text: taken.text + "\ntype", ..taken }
}

pub fn taken(text: &Text, module: &str, name: &str, alias: Option<&str>) -> Edit {
    let text_ = format!("{module}\n{name}\n{}", alias.filter(|a| *a != name).unwrap_or(""));
    Edit { path: text.path.clone(), start: IMPORT, end: IMPORT, text: text_ }
}

fn insert(text: &Text, at: usize, line: String) -> Edit {
    Edit { path: text.path.clone(), start: at, end: at, text: line }
}

fn aliased(kept: &Func, other: &Func) -> String {
    if kept.name == other.name { kept.name.clone() } else { format!("{} as {}", kept.name, other.name) }
}

/// Loading a file that does more than declare would do it twice.
pub fn quiet(text: &Text) -> bool {
    let tree = &text.tree;
    !tree.tops().into_iter().any(|c| {
        let n = tree.node(c);
        matches!(n.kind, Kind::Call | Kind::Loop | Kind::With)
            || n.kind == Kind::If && !slice(text, c).contains("__main__") && tree.subtree(c).any(|k| tree.node(k).kind == Kind::Call)
    })
}

fn python(project: &Project, kept: &Func, other: &Func) -> Result<Named, String> {
    if !unbound(project, other) {
        return Err(format!("{} has two meanings there", other.name));
    }
    let module = python_module(project, kept.text, other.text)?;
    Ok(Named::Alias(vec![taken(other.text, &module, &kept.name, Some(&other.name))]))
}

/// How `text` imports from the file `from`.
pub fn python_module(project: &Project, from: &Text, text: &Text) -> Result<String, String> {
    python_path(project, from, text, false)
}

/// `loaded`: loading `from` is known to do no harm.
fn python_path(project: &Project, from: &Text, text: &Text, loaded: bool) -> Result<String, String> {
    let to = text.path.as_str();
    let known = text.tree.tops().into_iter().find(|c| {
        text.tree.node(*c).kind == Kind::Import && text.tree.child(*c, Role::Child).is_some()
            && project.file_of(to, text.tree.name(*c)) == Some(&from.path)
    });
    let (Some(a), Some(b)) = (project.unit(&from.path), project.unit(to)) else {
        return Err("its module has no name".into());
    };
    if let Some(import) = known {
        return Ok(text.tree.name(import).to_owned());
    }
    let top = |m: &str| m.split('.').next().unwrap_or("").to_owned();
    let apart = directory(&from.path) != directory(to) && (top(&a.module) != top(&b.module) || !a.module.contains('.'));
    // Tests beside their package take it by its name: what one file of the folder does, the others can.
    if apart && !(loaded && taken_by(project, &|p| directory(p) == directory(to)).into_iter().any(|(p, m)| top(m) == top(&a.module) && project.file_of(p, m).is_some_and(|f| top_folder(f) == top_folder(&from.path)))) {
        return Err("they are in two packages".into());
    }
    if !loaded && !quiet(from) {
        return Err("loading its file does more than declare".into());
    }
    if project.reaches(&from.path, to) {
        return Err("the files would import each other".into());
    }
    if !a.module.contains('.') && by_path(project, text) {
        return Err("it is loaded by its path: the files beside it are not found".into());
    }
    if let Some(name) = from_top(project, &from.path, to) {
        return Ok(name);
    }
    if loaded && !apart && a.module.contains('.') {
        return Ok(match habit(project, to) {
            Some(Way::Relative) => dotted(&a.module, &b.module, to),
            Some(Way::Bare) if directory(&from.path) == directory(to) => a.module.rsplit('.').next().unwrap_or("").to_owned(),
            _ => a.module.to_string(),
        });
    }
    if !loaded {
        found(project, text, &a.module, &from.path)?;
    }
    Ok(python_name(text, &a.module, &b.module))
}

#[derive(Clone, Copy, PartialEq)]
enum Way {
    Relative,
    /// `import other`, of a package: its files are run from their own folder.
    Bare,
    Full,
}

/// How a file writes what it imports of its own package; else those of its folder, else those of the package. A module that
/// another program loads knows itself by no full name.
fn habit(project: &Project, path: &str) -> Option<Way> {
    let ways = |within: &dyn Fn(&str) -> bool| {
        let mut count = [0; 3];
        for (p, m) in taken_by(project, within) {
            let Some(file) = project.file_of(p, m).filter(|f| top_folder(f) == top_folder(path)) else { continue };
            let way = if m.starts_with('.') { Way::Relative } else if !m.contains('.') && directory(file) == directory(p) { Way::Bare } else { Way::Full };
            count[way as usize] += 1;
        }
        let most = count.iter().copied().max().filter(|n| *n > 0)?;
        [Way::Relative, Way::Full, Way::Bare].into_iter().find(|w| count[*w as usize] == most)
    };
    ways(&|p| p == path).or_else(|| ways(&|p| directory(p) == directory(path))).or_else(|| ways(&|p| top_folder(p) == top_folder(path)))
}

/// What these files import of the project, `(file, module as written)`.
fn taken_by<'p>(project: &'p Project, within: &dyn Fn(&str) -> bool) -> Vec<(&'p str, &'p str)> {
    let near = project.paths.iter().filter(|p| within(p)).filter_map(|p| project.unit(p)).filter(|u| u.lang == Lang::Python);
    let of = |u: &'p sci_resolve::unit::Unit| u.exports.iter().filter_map(move |(_, e)| if let Ex::Import(m, _) = e { Some((&*u.path, &**m)) } else { None });
    near.flat_map(of).filter(|(p, m)| project.file_of(p, m).is_some()).collect()
}

fn top_folder(path: &str) -> &str {
    path.split_once('/').map_or("", |(top, _)| top)
}

/// Does Python find the package of `module`, in the file `path`, whichever way `user` is started?
/// A program finds what is beside it, and a file that others load by its bare name finds no package around it.
pub fn found(project: &Project, user: &Text, module: &str, path: &str) -> Result<(), String> {
    let Some((top, rest)) = module.split_once('.') else { return Ok(()) };
    let takes = |u: &str, says: &dyn Fn(&str) -> bool| project.unit(u).is_some_and(|u| u.exports.iter().any(|(_, e)| matches!(e, Ex::Import(m, _) if says(m))));
    if takes(&user.path, &|m| m.split('.').next() == Some(top)) || user.tree.tops().into_iter().any(|c| user.tree.node(c).kind == Kind::Import && user.tree.name(c).starts_with('.')) {
        return Ok(());
    }
    let own = project.unit(&user.path).map_or("", |u| &*u.module);
    if own.split('.').next() != Some(top) {
        // The folder that holds the package.
        let above = (0..=rest.matches('.').count() + 1).fold(path, |p, _| directory(p));
        return if directory(&user.path) == above { Ok(()) } else { Err("they are in two packages".into()) };
    }
    let bare = crate::place::stem(&user.path);
    let short = |p: &&str| *p != user.path && takes(p, &|m| m == bare) && project.file_of(p, bare).is_none_or(|f| f == user.path);
    if project.holding(bare).any(|p| short(&p)) { Err(format!("{} is loaded by its bare name: the package around it is not found", user.path)) } else { Ok(()) }
}

/// `spec_from_file_location("tool", "scripts/tool.py")`: `import other` finds
/// nothing there, unless the file does it already.
pub fn by_path(project: &Project, text: &Text) -> bool {
    let stem = text.path.rsplit('/').next().unwrap_or("").trim_end_matches(".py");
    let near = |c: NodeId| text.tree.node(c).kind == Kind::Import && project.file_of(&text.path, text.tree.name(c)).is_some_and(|f| directory(f) == directory(&text.path));
    let loads = |p: &str| p != text.path && project.beside(p).is_some_and(|s| ["spec_from_file_location", "SourceFileLoader", "run_path"].iter().any(|w| s.contains(w)));
    !text.tree.tops().into_iter().any(near) && project.holding(stem).any(loads)
}

/// `lib.a` where the program is run from above `lib`, a folder without
/// `__init__.py`: as the other files write it, unless this one says `a`.
fn from_top(project: &Project, file: &str, user: &str) -> Option<String> {
    let name = sci_resolve::other_name(project.unit(file)?)?;
    let (folder, _) = name.rsplit_once('.')?;
    let takes = |path: &str, says: &dyn Fn(&str) -> bool| project.unit(path).is_some_and(|u| u.lang == Lang::Python && u.exports.iter().any(|(_, e)| matches!(e, Ex::Import(m, _) if says(m))));
    let short = |m: &str| project.file_of(user, m).is_some_and(|p| directory(p) == directory(file)) && !m.contains('.');
    let long = |m: &str| m.strip_prefix(folder).is_some_and(|r| r.is_empty() || r.starts_with('.'));
    (!takes(user, &short) && project.paths.iter().any(|p| takes(p, &long))).then_some(name)
}

/// The module `to` as the file `text`, that is `own`, writes its imports.
pub fn python_name(text: &Text, to: &str, own: &str) -> String {
    let relative = text.tree.tops().into_iter().any(|c| text.tree.node(c).kind == Kind::Import && text.tree.name(c).starts_with('.'));
    if relative && to.contains('.') { dotted(to, own, &text.path) } else { to.to_owned() }
}

/// `.a`, `..b.c`: the module `to` seen from the module `from`.
fn dotted(to: &str, from: &str, path: &str) -> String {
    let mut here: Vec<&str> = from.split('.').collect();
    if !path.ends_with("/__init__.py") {
        here.pop();
    }
    let there: Vec<&str> = to.split('.').collect();
    let same = here.iter().zip(&there).take_while(|(a, b)| a == b).count().min(there.len() - 1);
    format!("{}{}", ".".repeat(here.len() - same + 1), there[same..].join("."))
}

fn script(project: &Project, kept: &Func, other: &Func) -> Result<Named, String> {
    let text = other.text;
    if !unbound(project, other) {
        return Err(format!("{} has two meanings there", other.name));
    }
    let module = script_module(project, kept.text, text)?;
    let head = |f: &Func| f.slice(f.anchor).starts_with("export ");
    if [kept, other].iter().any(|f| f.slice(f.anchor).starts_with("export default")) {
        return Err("a default export has no name".into());
    }
    let mut edits = Vec::new();
    if !head(kept) {
        if kept.text.source.contains("export {") || kept.text.source.contains("export default {") {
            return Err("its file lists what it exports".into());
        }
        single(kept.text)?;
        edits.push(insert(kept.text, kept.text.tree.node(kept.anchor).start as usize, "export ".into()));
    }
    let n = text.tree.node(other.anchor);
    let rest = format!("{}{}", &text.source[..n.start as usize], &text.source[n.end as usize..]);
    let here = crate::project::words(&rest).any(|w| w == other.name);
    if here || !head(other) {
        edits.push(taken(text, &module, &kept.name, Some(&other.name)));
    }
    if head(other) {
        let end = crate::call::ending(text, ";");
        let line = if here { format!("export {{ {} }}{end}\n", other.name) } else { format!("export {{ {} }} from {}\n", aliased(kept, other), quoted(text, &module)) };
        edits.push(insert(text, after_imports(text), line));
    }
    Ok(Named::Alias(edits))
}

/// `'./a';`, as the file quotes and ends its imports.
fn quoted(text: &Text, module: &str) -> String {
    let quote = if text.source.lines().any(|l| l.starts_with("import") && l.contains('"')) { '"' } else { '\'' };
    format!("{quote}{module}{quote}{}", crate::call::ending(text, ";"))
}

/// Where each file gives one thing, tools may count on it.
pub fn single(text: &Text) -> Result<(), String> {
    let given = |l: &&str| l.starts_with("export ");
    let mut all = text.source.lines().filter(given).peekable();
    if all.peek().is_some() && all.all(|l| l.starts_with("export default")) {
        return Err("its file exports one thing".into());
    }
    Ok(())
}

/// How `text` names the file `from`.
pub fn script_module(project: &Project, from: &Text, text: &Text) -> Result<String, String> {
    let to = text.path.as_str();
    if sci_dup::is_test(&from.path) && ["test", "spec", "cy"].iter().any(|t| from.path.contains(&format!(".{t}."))) {
        return Err("loading a test runs it".into());
    }
    if !module(from) {
        return Err("one of the files is not a module".into());
    }
    let imports = || text.tree.tops().into_iter().filter(|c| text.tree.node(*c).kind == Kind::Import);
    if let Some(import) = imports().find(|c| project.file_of(to, text.tree.name(*c)) == Some(&from.path)) {
        return Ok(text.tree.name(import).to_owned());
    }
    if !quiet(from) || project.reaches(&from.path, to) {
        return Err("the files would import each other, or loading one does more than declare".into());
    }
    script_name(project, &from.path, Some(from), text)
}

/// The same for whoever knows that loading `from` does no harm, in a file that may have no import yet.
fn script_known(project: &Project, from: &Text, text: &Text) -> Result<String, String> {
    if let Some(import) = text.tree.tops().into_iter().find(|c| text.tree.node(*c).kind == Kind::Import && project.file_of(&text.path, text.tree.name(*c)) == Some(&from.path)) {
        return Ok(text.tree.name(import).to_owned());
    }
    if project.reaches(&from.path, &text.path) {
        return Err("the files would import each other".into());
    }
    script_path(project, &from.path, Some(from), text)
}

/// Whether a script gives and takes by `require`.
pub fn common_js(t: &Text) -> bool {
    t.path.ends_with(".cjs") || !module(t) && ["require(", "module.exports", "exports."].iter().any(|w| t.source.contains(w))
}

/// Whether `to` takes `from` by `require`: a file that says nothing yet goes by the other, then by its package.
fn requires(project: &Project, from: &Text, to: &Text) -> bool {
    if common_js(to) || module(to) || !to.path.ends_with(".js") {
        return common_js(to);
    }
    let typed = || {
        let at = project.package(&to.path, &["package.json"])?;
        let said = project.beside(format!("{at}/package.json").trim_start_matches('/'))?;
        Some(said.split_whitespace().collect::<String>().contains("\"type\":\"module\""))
    };
    common_js(from) && !typed().unwrap_or(false)
}

fn module(t: &Text) -> bool {
    t.source.lines().any(|l| l.starts_with("import ") || l.starts_with("export ") || l.starts_with("import{"))
}

/// `./a.js`: the file at `path`, written or not, as `text` would import it.
pub fn script_name(project: &Project, path: &str, from: Option<&Text>, text: &Text) -> Result<String, String> {
    if !module(text) {
        return Err("one of the files is not a module".into());
    }
    script_path(project, path, from, text)
}

fn script_path(project: &Project, path: &str, from: Option<&Text>, text: &Text) -> Result<String, String> {
    if project.package(path, &["package.json"]) != project.package(&text.path, &["package.json"]) {
        return Err("they are in two packages".into());
    }
    // As the file writes its imports, else as the other one does.
    let first = |t: &Text| t.tree.tops().into_iter().filter(|c| t.tree.node(*c).kind == Kind::Import).map(|c| t.tree.name(c).to_owned()).find(|m| m.starts_with('.') && !m.ends_with(".css") && !m.ends_with(".json"));
    let style = first(text).or_else(|| first(from?));
    let style = style.map(|m| [".js", ".ts", ".mjs", ".jsx", ".tsx"].into_iter().find(|e| m.ends_with(e)).unwrap_or(""));
    let (stem, own) = path.rsplit_once('.').unwrap_or((path, ""));
    let end = match style {
        // Only a bundler finds a file without its ending, or `.js` for `.ts`.
        Some(".js") if own.starts_with("ts") => ".js".to_owned(),
        Some("") if !matches!(own, "mjs" | "cjs") => String::new(),
        None if own.starts_with("ts") && node(project, &text.path) => ".js".to_owned(),
        None if own.starts_with("ts") => String::new(),
        _ if own.is_empty() => String::new(),
        _ => format!(".{own}"),
    };
    Ok(format!("{}{end}", relative(directory(&text.path), stem)))
}

/// Does Node load what this file imports, as it is written? It guesses no ending.
fn node(project: &Project, path: &str) -> bool {
    let Some(dir) = project.package(path, &["tsconfig.json"]) else { return false };
    let mut at = format!("{dir}/tsconfig.json").trim_start_matches('/').to_owned();
    // A file may start from another one, that says it for all.
    for _ in 0..4 {
        let Some(said) = project.beside(&at) else { return false };
        let said: String = said.lines().map(|l| l.split(" //").next().unwrap_or(l)).collect::<String>().split_whitespace().collect::<String>();
        let of = |key: &str| said.split(&format!("\"{key}\":\"")).nth(1).and_then(|v| v.split('"').next()).map(str::to_lowercase);
        if let Some(way) = of("moduleResolution").or_else(|| of("module")) {
            return way.starts_with("node") && !matches!(way.as_str(), "node" | "node10");
        }
        let Some(up) = of("extends").filter(|u| u.starts_with('.')) else { return false };
        at = plain(&format!("{}/{up}", directory(&at)));
        if !at.ends_with(".json") {
            at += ".json";
        }
    }
    false
}

/// The path without its `.` and `..`.
fn plain(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => { out.pop(); }
            _ => out.push(part),
        }
    }
    out.join("/")
}

/// The file `to` seen from the directory `from`.
pub fn relative(from: &str, to: &str) -> String {
    let here: Vec<&str> = from.split('/').filter(|p| !p.is_empty()).collect();
    let there: Vec<&str> = to.split('/').collect();
    let same = here.iter().zip(&there).take_while(|(a, b)| a == b).count();
    let up = here.len() - same;
    let start = if up == 0 { "./".to_owned() } else { "../".repeat(up) };
    start + &there[same..].join("/")
}

/// The files of a module see each other. Two functions of one name live there
/// only where one is private, and it hides the other: gone, the other is seen.
fn swift(project: &Project, kept: &Func, other: &Func) -> Result<Named, String> {
    crate::swift::visible(project, kept, other)?;
    if kept.name != other.name {
        return Ok(Named::Here);
    }
    if other.scope != 0 || !other.is(sci_uast::flag::PRIVATE) || crate::swift::labels(kept) != crate::swift::labels(other) {
        return Err("two parts of the module have it under one name".into());
    }
    Ok(Named::Alias(Vec::new()))
}

/// Where the function itself starts: `#[inline]` is written before `pub`.
fn below_marks(f: &Func) -> usize {
    let (tree, source) = (&f.text.tree, &f.text.source);
    let mut at = tree.with_role(f.node, Role::Decorator).map(|d| tree.node(d).end).fold(tree.node(f.node).start, u32::max) as usize;
    loop {
        at = source.len() - source[at..].trim_start().len();
        if !source[at..].starts_with("//") {
            return at;
        }
        at = line_end(source, at);
    }
}

fn rust(project: &Project, kept: &Func, other: &Func) -> Result<Named, String> {
    if other.scope != 0 {
        return Err("it is not at the top of its file".into());
    }
    let path = rust_module(project, kept.text, other.text)?;
    let mut edits = Vec::new();
    let public = |f: &Func| f.text.source[below_marks(f)..].starts_with("pub");
    if public(other) {
        return Err("it is public under two paths".into());
    }
    if !public(kept) {
        edits.push(insert(kept.text, below_marks(kept), "pub(crate) ".into()));
    }
    let (at, line) = rust_use(other.text, &format!("{path}::{}", aliased(kept, other)));
    edits.push(insert(other.text, at, line));
    Ok(Named::Alias(edits))
}

/// `crate::a::b`, when the file `to` can see it.
fn rust_module(project: &Project, from: &Text, to: &Text) -> Result<String, String> {
    let (from, to) = (from.path.as_str(), to.path.as_str());
    let package = |p: &str| project.package(p, &["Cargo.toml"]);
    if package(from) != package(to) {
        return Err("they are in two packages".into());
    }
    let root = package(from).map_or(String::new(), |p| if p.is_empty() { "src/".into() } else { format!("{p}/src/") });
    let (Some(a), Some(b)) = (from.strip_prefix(&*root), to.strip_prefix(&*root)) else {
        return Err("they are in two programs".into());
    };
    if a.starts_with("bin/") || b.starts_with("bin/") || a == "main.rs" || b == "main.rs" {
        return Err("they are in two programs".into());
    }
    let module: Vec<&str> = a.trim_end_matches(".rs").split('/').filter(|p| !matches!(*p, "mod" | "lib")).collect();
    // Each module of the path must be seen from outside of its parent.
    for i in 0..module.len() {
        let parent = module[..i].join("/");
        let line = format!("mod {};", module[i]);
        let files = if i == 0 { vec!["lib.rs".into(), "main.rs".into()] } else { vec![format!("{parent}.rs"), format!("{parent}/mod.rs")] };
        // What is written above the line of the module, down to it.
        let above = files.iter().find_map(|f: &String| {
            let text = project.text(&format!("{root}{f}"));
            let source = &(*text).as_ref()?.source;
            let lines: Vec<&str> = source.lines().map(|l| l.split("//").next().unwrap_or(l).trim()).collect();
            let at = lines.iter().position(|l| *l == line || l.starts_with("pub") && l.ends_with(&format!(" {line}")))?;
            let first = lines[..at].iter().rposition(|l| l.is_empty() || l.ends_with([';', '}', '{'])).map_or(0, |n| n + 1);
            Some(lines[first..=at].join("\n"))
        });
        let inside = b.starts_with(&format!("{}/", module[..=i].join("/")));
        // A macro or what builds it may give it any name.
        if above.is_none() && !inside {
            return Err("where its module is declared is not known".into());
        }
        if above.as_ref().is_some_and(|a| a.contains("cfg(")) && !inside {
            return Err("its module is only built under a condition".into());
        }
        let seen = above.is_some_and(|a| i == 0 || a.lines().last().is_some_and(|l| l.starts_with("pub")));
        if !seen && !b.starts_with(&format!("{parent}/")) {
            return Err("its module is not visible from there".into());
        }
    }
    Ok(std::iter::once("crate").chain(module).collect::<Vec<_>>().join("::"))
}

/// The package a file of Java or Kotlin says it is in.
pub fn jvm_package(text: &Text) -> &str {
    text.source.lines().find_map(|l| l.strip_prefix("package ")).map_or("", |p| p.split("//").next().unwrap_or(p).trim().trim_end_matches(';').trim_end())
}

/// Built together, or the first one before the second: `src/test` sees
/// `src/main`, `src/androidTest` does not see `src/test`.
fn jvm_module(project: &Project, from: &Text, to: &Text) -> Result<(), String> {
    let module = |t: &Text| project.package(&t.path, &["build.gradle", "build.gradle.kts", "pom.xml"]);
    let set = |t: &Text| t.path.split('/').skip_while(|p| *p != "src").nth(1).unwrap_or("").to_owned();
    if module(from) != module(to) || set(from) != set(to) && !matches!(set(from).as_str(), "main" | "commonMain") {
        return Err("they are built apart".into());
    }
    Ok(())
}

/// A function of the top level of a file: its package sees it, others import it.
fn kotlin(project: &Project, kept: &Func, other: &Func) -> Result<Named, String> {
    jvm_module(project, kept.text, other.text)?;
    let private = |f: &Func| f.slice(f.anchor)[..(f.text.tree.node(f.body).start - f.text.tree.node(f.anchor).start) as usize].contains("private ");
    if private(kept) {
        return Err("it is private to its file".into());
    }
    let package = jvm_package(kept.text);
    if package == jvm_package(other.text) {
        return if kept.name == other.name { Err("their package has both under one name".into()) } else { Ok(Named::Here) };
    }
    // An import is of its file only: whoever takes the copy from there would lose it.
    if !private(other) || package.is_empty() || !unbound(project, other) {
        return Err("they are in two packages".into());
    }
    let at = after_imports(other.text);
    if at == 0 {
        return Err("its file has no imports to add to".into());
    }
    Ok(Named::Alias(vec![insert(other.text, at, format!("import {package}.{}\n", aliased(kept, other)))]))
}

/// A static method of Java seen from another class of its package.
pub fn java(project: &Project, kept: &Func, other: &Func) -> bool {
    let head = &kept.slice(kept.anchor)[..(kept.text.tree.node(kept.body).start - kept.text.tree.node(kept.anchor).start) as usize];
    // Its own static fields and methods are not those of the other class.
    let own = |n: &String| project.class(&kept.owner).is_none_or(|(_, c)| project.defines(&c.name, n) || c.fields.iter().any(|(f, _)| **f == **n));
    let mut names = crate::project::free(kept.text, &[kept.node], &crate::view::bound(kept.text, &[kept.node]));
    names.remove(&kept.name);
    !names.iter().any(own)
        && !head.contains("private ")
        && jvm_package(kept.text) == jvm_package(other.text)
        && jvm_module(project, kept.text, other.text).is_ok()
        && direction(kept.text, other.text).is_ok()
        && project.class(&kept.owner).is_some_and(|(_, c)| c.outer.is_none())
}

/// A static method seen from another class of the project.
pub fn csharp(project: &Project, kept: &Func, other: &Func) -> bool {
    let space = |t: &Text| t.source.lines().find_map(|l| l.trim_start_matches('\u{feff}').strip_prefix("namespace ").map(|n| n.trim_end_matches(['{', ';', ' ']).to_owned()));
    let (a, b) = (space(kept.text), space(other.text));
    let project_of = |f: &Func| project.package(&f.text.path, &["*.csproj"]);
    let head = kept.slice(kept.node);
    // Its own static fields are not those of the other class.
    let field = |n: &String| project.class(&other.owner).is_none_or(|(_, c)| project.defines(&c.name, n) || c.fields.iter().any(|(f, _)| **f == **n));
    let mut names = crate::project::free(kept.text, &[kept.node], &crate::view::bound(kept.text, &[kept.node]));
    names.remove(&kept.name);
    !names.iter().any(field) && a.is_some() && a == b && project_of(kept) == project_of(other)
        && (head.starts_with("public ") || head.starts_with("internal "))
        && !kept.slice(kept.scope).contains("private class")
}

/// Imports that nothing uses once the code is gone. Go does not compile with
/// them, the others complain.
pub fn unused(old: &Text, new: &Text) -> Vec<Edit> {
    let (tree, source) = (&old.tree, &old.source);
    if matches!(tree.lang, Lang::C | Lang::Cpp | Lang::Swift | Lang::CSharp | Lang::Ruby | Lang::Php) || old.path.ends_with("__init__.py") {
        return Vec::new();
    }
    let imports: Vec<NodeId> = tree.tops().into_iter().filter(|c| tree.node(*c).kind == Kind::Import).collect();
    let mut out = Vec::new();
    for id in imports.iter().copied() {
        let n = tree.node(id);
        let (start, end) = (line_start(source, n.start as usize), line_end(source, n.end as usize));
        if imports.iter().any(|o| *o != id && (start..end).contains(&(tree.node(*o).start as usize))) {
            continue;
        }
        let names = brought(old, id);
        if !names.is_empty() && names.iter().all(|n| !n.is_empty() && uses(old, n) && !uses(new, n)) {
            out.push(Edit { path: old.path.clone(), start, end, text: String::new() });
        } else if let Some((from, to, text)) = thinner(old, id, |n| uses(old, n) && !uses(new, n)) {
            out.push(Edit { path: old.path.clone(), start: from, end: to, text });
        }
    }
    out
}

/// `use a::{B, C};` without what is gone.
fn thinner(text: &Text, import: NodeId, gone: impl Fn(&str) -> bool) -> Option<(usize, usize, String)> {
    let said = slice(text, import);
    let (open, close) = (said.find('{')?, said.rfind('}')?);
    let list = &said[open + 1..close];
    if text.tree.lang != Lang::Rust || list.contains(['{', '\n', '*']) {
        return None;
    }
    let all: Vec<&str> = list.split(',').map(str::trim).filter(|i| !i.is_empty()).collect();
    let kept: Vec<&str> = all.iter().copied().filter(|i| !gone(i.rsplit([' ', ':']).next().unwrap_or(i))).collect();
    if kept.is_empty() || kept.len() == all.len() {
        return None;
    }
    let from = text.tree.node(import).start as usize;
    let new = match kept[..] {
        [one] if one != "self" => (open, close + 1, one.to_owned()),
        _ => (open + 1, close, kept.join(", ")),
    };
    Some((from + new.0, from + new.1, new.2))
}

/// The names that an import gives to its file.
fn brought(text: &Text, import: NodeId) -> Vec<&str> {
    let tree = &text.tree;
    let mut names: Vec<&str> = tree.children(import).map(|c| tree.child(c, Role::Target).map_or(tree.name(c), |t| tree.name(t))).collect();
    if names.is_empty() && tree.lang == Lang::Go {
        let mut parts = slice(text, import).trim_matches('"').rsplit('/');
        let last = parts.next().unwrap_or("");
        let version = last.starts_with('v') && last[1..].chars().all(|c| c.is_ascii_digit());
        let last = if version { parts.next().unwrap_or("") } else { last };
        names.push(last.split(".v").next().unwrap_or(last).trim_start_matches("go-"));
    }
    names
}

/// Does the file say this name elsewhere than in its imports?
fn uses(t: &Text, name: &str) -> bool {
    let spans: Vec<(u32, u32)> = t.tree.tops().into_iter().map(|c| t.tree.node(c)).filter(|n| n.kind == Kind::Import).map(|n| (n.start, n.end)).collect();
    t.source.match_indices(name).any(|(at, _)| {
        let around = [t.source[..at].chars().next_back(), t.source[at + name.len()..].chars().next()];
        // Go: `peer.FromContext`, not `"peer"`.
        if t.tree.lang == Lang::Go && (around[1] != Some('.') || matches!(around[0], Some('.' | '"'))) {
            return false;
        }
        !around.iter().flatten().any(|c| c.is_alphanumeric() || *c == '_') && !spans.iter().any(|(a, b)| (*a..*b).contains(&(at as u32)))
    })
}

/// A name that is still imported, that the file used and uses no more.
pub fn left(old: &Text, new: &Text) -> Option<String> {
    let lang = new.tree.lang;
    if !matches!(lang, Lang::Go | Lang::Rust | Lang::Java | Lang::Kotlin | Lang::Python | Lang::JavaScript | Lang::TypeScript) || new.path.ends_with("__init__.py") {
        return None;
    }
    new.tree.tops().into_iter().filter(|c| new.tree.node(*c).kind == Kind::Import)
        .filter(|c| !slice(new, *c).trim_start().starts_with("export") && !slice(new, *c).trim_start().starts_with("pub ") && !slice(new, *c).contains("__future__"))
        .flat_map(|c| brought(new, c)).find(|n| !n.is_empty() && uses(old, n) && !uses(new, n)).map(str::to_owned)
}
