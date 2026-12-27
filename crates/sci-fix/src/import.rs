//! How a file names a function of another one, without a cycle and without a
//! new dependency between two packages.
use crate::project::{directory, Project};
use crate::view::{line_end, line_start, slice, Func};
use crate::Edit;
use sci_engine::pair::Text;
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
        _ => Err("no file both could take it from".into()),
    }
}

fn direction(from: &Text, to: &Text) -> Result<(), String> {
    if sci_dup::is_test(&from.path) && !sci_dup::is_test(&to.path) {
        return Err("the code would depend on its tests".into());
    }
    Ok(())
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
        Lang::Python => {
            let (module, at) = python_module(project, from, to)?;
            (at, format!("from {module} import {name}\n"))
        }
        Lang::JavaScript | Lang::TypeScript => {
            let (module, _) = script_module(project, from, to)?;
            single(from)?;
            (after_imports(to), format!("import {{ {name} }} from {}\n", quoted(to, &module)))
        }
        Lang::Rust => (after_imports(to), format!("use {}::{name};\n", rust_module(project, from, to)?)),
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

fn package(from: &Text, to: &Text) -> Result<(), String> {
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
fn after_imports(text: &Text) -> usize {
    let tree = &text.tree;
    let mut at = 0;
    for child in tree.children(0) {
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

fn insert(text: &Text, at: usize, line: String) -> Edit {
    Edit { path: text.path.clone(), start: at, end: at, text: line }
}

fn aliased(kept: &Func, other: &Func) -> String {
    if kept.name == other.name { kept.name.clone() } else { format!("{} as {}", kept.name, other.name) }
}

/// Loading a file that does more than declare would do it twice.
fn quiet(text: &Text) -> bool {
    let tree = &text.tree;
    !tree.children(0).any(|c| {
        let n = tree.node(c);
        matches!(n.kind, Kind::Call | Kind::Loop | Kind::With)
            || n.kind == Kind::If && !slice(text, c).contains("__main__") && tree.subtree(c).any(|k| tree.node(k).kind == Kind::Call)
    })
}

fn python(project: &Project, kept: &Func, other: &Func) -> Result<Named, String> {
    if !unbound(project, other) {
        return Err(format!("{} has two meanings there", other.name));
    }
    let (module, at) = python_module(project, kept.text, other.text)?;
    if at > other.text.tree.node(other.anchor).start as usize {
        return Err("the imports come after it".into());
    }
    Ok(Named::Alias(vec![insert(other.text, at, format!("from {module} import {}\n", aliased(kept, other)))]))
}

/// How `text` imports from the file `from`, and where it can write it.
fn python_module(project: &Project, from: &Text, text: &Text) -> Result<(String, usize), String> {
    let to = text.path.as_str();
    let known = text.tree.children(0).find(|c| {
        text.tree.node(*c).kind == Kind::Import && text.tree.child(*c, Role::Child).is_some()
            && project.file_of(to, text.tree.name(*c)) == Some(&from.path)
    });
    let (Some(a), Some(b)) = (project.unit(&from.path), project.unit(to)) else {
        return Err("its module has no name".into());
    };
    if let Some(import) = known {
        return Ok((text.tree.name(import).to_owned(), line_end(&text.source, text.tree.node(import).end as usize)));
    }
    let top = |m: &str| m.split('.').next().unwrap_or("").to_owned();
    if directory(&from.path) != directory(to) && (top(&a.module) != top(&b.module) || !a.module.contains('.')) {
        return Err("they are in two packages".into());
    }
    if !quiet(from) {
        return Err("loading its file does more than declare".into());
    }
    if project.reaches(&from.path, to) {
        return Err("the files would import each other".into());
    }
    let relative = text.tree.children(0).any(|c| text.tree.node(c).kind == Kind::Import && text.tree.name(c).starts_with('.'));
    let written = if relative && a.module.contains('.') { dotted(&a.module, &b.module, to) } else { a.module.to_string() };
    Ok((written, after_imports(text)))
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
    let (module, _) = script_module(project, kept.text, text)?;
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
    let mut line = format!("import {{ {} }} from {}\n", aliased(kept, other), quoted(text, &module));
    if head(other) {
        line += &format!("export {{ {} }}{}\n", other.name, crate::call::ending(text, ";"));
    }
    edits.push(insert(text, after_imports(text), line));
    Ok(Named::Alias(edits))
}

/// `'./a';`, as the file quotes and ends its imports.
fn quoted(text: &Text, module: &str) -> String {
    let quote = if text.source.lines().any(|l| l.starts_with("import") && l.contains('"')) { '"' } else { '\'' };
    format!("{quote}{module}{quote}{}", crate::call::ending(text, ";"))
}

/// Where each file gives one thing, tools may count on it.
fn single(text: &Text) -> Result<(), String> {
    let given = |l: &&str| l.starts_with("export ");
    let mut all = text.source.lines().filter(given).peekable();
    if all.peek().is_some() && all.all(|l| l.starts_with("export default")) {
        return Err("its file exports one thing".into());
    }
    Ok(())
}

/// How `text` names the file `from`, and whether it already does.
fn script_module(project: &Project, from: &Text, text: &Text) -> Result<(String, bool), String> {
    let to = text.path.as_str();
    if sci_dup::is_test(&from.path) && ["test", "spec", "cy"].iter().any(|t| from.path.contains(&format!(".{t}."))) {
        return Err("loading a test runs it".into());
    }
    if project.package(&from.path, &["package.json"]) != project.package(to, &["package.json"]) {
        return Err("they are in two packages".into());
    }
    let module = |t: &Text| t.source.lines().any(|l| l.starts_with("import ") || l.starts_with("export ") || l.starts_with("import{"));
    if !module(from) || !module(text) {
        return Err("one of the files is not a module".into());
    }
    let imports = || text.tree.children(0).filter(|c| text.tree.node(*c).kind == Kind::Import);
    if let Some(import) = imports().find(|c| project.file_of(to, text.tree.name(*c)) == Some(&from.path)) {
        return Ok((text.tree.name(import).to_owned(), true));
    }
    if !quiet(from) || project.reaches(&from.path, to) {
        return Err("the files would import each other, or loading one does more than declare".into());
    }
    // As the file writes its imports, else as the other one does.
    let first = |t: &Text| t.tree.children(0).filter(|c| t.tree.node(*c).kind == Kind::Import).map(|c| t.tree.name(c).to_owned()).find(|m| m.starts_with('.'));
    let style = first(text).or_else(|| first(from));
    let style = style.map(|m| [".js", ".ts", ".mjs", ".jsx", ".tsx"].into_iter().find(|e| m.ends_with(e)).unwrap_or(""));
    let (stem, own) = from.path.rsplit_once('.').unwrap_or((&from.path, ""));
    let end = match style {
        Some(end) => end.to_owned(),
        None if own.starts_with("ts") => String::new(),
        None => format!(".{own}"),
    };
    Ok((format!("{}{end}", relative(directory(to), stem)), false))
}

/// The file `to` seen from the directory `from`.
fn relative(from: &str, to: &str) -> String {
    let here: Vec<&str> = from.split('/').filter(|p| !p.is_empty()).collect();
    let there: Vec<&str> = to.split('/').collect();
    let same = here.iter().zip(&there).take_while(|(a, b)| a == b).count();
    let up = here.len() - same;
    let start = if up == 0 { "./".to_owned() } else { "../".repeat(up) };
    start + &there[same..].join("/")
}

fn rust(project: &Project, kept: &Func, other: &Func) -> Result<Named, String> {
    if other.scope != 0 {
        return Err("it is not at the top of its file".into());
    }
    let path = rust_module(project, kept.text, other.text)?;
    let mut edits = Vec::new();
    let public = |f: &Func| f.slice(f.node).starts_with("pub");
    if public(other) {
        return Err("it is public under two paths".into());
    }
    if !public(kept) {
        edits.push(insert(kept.text, kept.text.tree.node(kept.node).start as usize, "pub(crate) ".into()));
    }
    edits.push(insert(other.text, after_imports(other.text), format!("use {path}::{};\n", aliased(kept, other))));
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
        let seen = files.iter().any(|f: &String| {
            let text = project.text(&format!("{root}{f}"));
            text.as_ref().as_ref().is_some_and(|t| {
                let mut before = "";
                t.source.lines().any(|l| {
                    let ok = l.trim_end().ends_with(&line) && !before.contains("cfg") && (i == 0 || l.trim_start().starts_with("pub"));
                    before = l;
                    ok
                })
            })
        });
        if !seen && !b.starts_with(&format!("{parent}/")) {
            return Err("its module is not visible from there".into());
        }
    }
    Ok(std::iter::once("crate").chain(module).collect::<Vec<_>>().join("::"))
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
    if matches!(tree.lang, Lang::C | Lang::Cpp | Lang::CSharp | Lang::Ruby | Lang::Php) || old.path.ends_with("__init__.py") {
        return Vec::new();
    }
    let imports: Vec<NodeId> = tree.children(0).filter(|c| tree.node(*c).kind == Kind::Import).collect();
    let uses = |t: &Text, name: &str| {
        let spans: Vec<(u32, u32)> = t.tree.children(0).map(|c| t.tree.node(c)).filter(|n| n.kind == Kind::Import).map(|n| (n.start, n.end)).collect();
        t.source.match_indices(name).any(|(at, _)| {
            let around = [t.source[..at].chars().next_back(), t.source[at + name.len()..].chars().next()];
            !around.iter().flatten().any(|c| c.is_alphanumeric() || *c == '_') && !spans.iter().any(|(a, b)| (*a..*b).contains(&(at as u32)))
        })
    };
    let mut out = Vec::new();
    for id in imports.iter().copied() {
        let n = tree.node(id);
        let (start, end) = (line_start(source, n.start as usize), line_end(source, n.end as usize));
        if imports.iter().any(|o| *o != id && (start..end).contains(&(tree.node(*o).start as usize))) {
            continue;
        }
        let mut names: Vec<&str> = tree.children(id).map(|c| tree.child(c, Role::Target).map_or(tree.name(c), |t| tree.name(t))).collect();
        if names.is_empty() && tree.lang == Lang::Go {
            let mut parts = slice(old, id).trim_matches('"').rsplit('/');
            let last = parts.next().unwrap_or("");
            let version = last.starts_with('v') && last[1..].chars().all(|c| c.is_ascii_digit());
            let last = if version { parts.next().unwrap_or("") } else { last };
            names.push(last.split(".v").next().unwrap_or(last).trim_start_matches("go-"));
        }
        if !names.is_empty() && names.iter().all(|n| !n.is_empty() && uses(old, n) && !uses(new, n)) {
            out.push(Edit { path: old.path.clone(), start, end, text: String::new() });
        }
    }
    out
}
