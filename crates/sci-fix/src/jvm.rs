//! What only the compilers of Java and Kotlin look at.
use crate::call::twins;
use crate::extract::Run;
use crate::import::jvm_package;
use crate::project::Project;
use crate::view::{line_end, line_start, slice};
use crate::Edit;
use sci_engine::pair::Text;
use sci_resolve::unit::Ex;
use sci_uast::{flag, Kind, Lang, NodeId, Role, NONE};
use std::collections::HashSet;

/// Java lets these go without a word.
const UNCHECKED: [&str; 14] = [
    "RuntimeException", "IllegalArgumentException", "IllegalStateException", "NullPointerException", "UnsupportedOperationException",
    "IndexOutOfBoundsException", "ArrayIndexOutOfBoundsException", "NumberFormatException", "ArithmeticException", "ClassCastException",
    "Error", "AssertionError", "NoSuchElementException", "UncheckedIOException",
];

/// Caught for safety more often than thrown.
const BROAD: [&str; 2] = ["Exception", "Throwable"];

/// Types Kotlin itself says, the same in every file.
const KOTLIN: [&str; 8] = ["Int", "String", "Long", "Boolean", "Double", "Unit", "List", "Map"];

/// Classes every file sees, whatever it imports.
const LANG: [&str; 26] = [
    "String", "Object", "Integer", "Long", "Double", "Float", "Boolean", "Character", "Byte", "Short", "Number", "Math", "System", "StringBuilder", "Iterable",
    "Comparable", "CharSequence", "Runnable", "Thread", "Exception", "RuntimeException", "IllegalArgumentException", "IllegalStateException", "NullPointerException",
    "Class", "Enum",
];

/// Does a `throws` say nothing of what is thrown?
pub fn broad(list: &str) -> bool {
    list.split([' ', ',']).any(|t| BROAD.contains(&t))
}

/// Files looked at for a call that stands where nothing may be thrown.
const LOOKED: usize = 20;

/// What the code around each run lets through, as a function made of it has
/// to say: `throws IOException `. `catch (Exception e)` does not say that
/// anything is thrown: nothing is when each call is made elsewhere without it.
pub fn throws(project: &Project, runs: &[(&Run, NodeId)]) -> Result<String, String> {
    let mut found: Option<Vec<String>> = None;
    for (run, function) in runs {
        let mut own: Vec<String> = around(run.text, *function, run.nodes[0]).into_iter().filter(|e| !UNCHECKED.contains(&e.rsplit('.').next().unwrap_or(e))).collect();
        own.sort_unstable();
        own.dedup();
        if own.iter().any(|e| BROAD.contains(&e.as_str())) && run.nodes.iter().all(|n| quiet(project, run.text, *n)) {
            own.retain(|e| !BROAD.contains(&e.as_str()));
        }
        // What calls a lambda may take what is thrown there; a method has to say it.
        if own.is_empty() && run.text.tree.node(*function).is(flag::LAMBDA) && run.nodes.iter().any(|n| loud(project, run.text, *n)) {
            return Err("what it calls may throw, which only the code around it says".into());
        }
        if found.as_ref().is_some_and(|f| *f != own) {
            return Err("what may be thrown there is not the same".into());
        }
        found = Some(own);
    }
    let all = found.unwrap_or_default();
    Ok(if all.is_empty() { String::new() } else { format!("throws {} ", all.join(", ")) })
}

/// Is something called there that says what it throws?
fn loud(project: &Project, text: &Text, node: NodeId) -> bool {
    const KNOWN: [&str; 14] = ["sleep", "waitFor", "await", "call", "close", "readLine", "readString", "writeString", "readAllBytes", "transferTo", "newInstance", "invoke", "execute", "createTempFile"];
    let tree = &text.tree;
    let asked = |list: &str| list.split(',').map(str::trim).any(|t| !t.is_empty() && !UNCHECKED.contains(&t.rsplit('.').next().unwrap_or(t)));
    tree.subtree(node).any(|id| match tree.node(id).kind {
        Kind::Throw => !UNCHECKED.iter().any(|e| slice(text, id).contains(e)),
        Kind::Call => tree.child(id, Role::Callee).is_some_and(|c| {
            let mut own = project.named(tree.name(c)).filter(|(u, _)| u.lang == Lang::Java).peekable();
            own.peek().is_none() && KNOWN.contains(&tree.name(c)) || own.any(|(u, f)| project.text(&u.path).as_ref().as_ref().is_some_and(|t| asked(declared(t, f.node))))
        }),
        _ => false,
    })
}

/// Whether nothing in this code throws what Java asks to declare, as far as the
/// project shows it.
fn quiet(project: &Project, text: &Text, node: NodeId) -> bool {
    let tree = &text.tree;
    let called = |text: &Text, id: NodeId| match text.tree.node(id).kind {
        Kind::Call => text.tree.child(id, Role::Callee).map(|c| text.tree.name(c).to_owned()),
        _ => None,
    };
    let bare = |text: &Text, name: &str| {
        let tree = &text.tree;
        (0..tree.nodes.len() as NodeId).filter(|id| called(text, *id).is_some_and(|n| n == name)).any(|id| {
            let above = std::iter::successors(Some(id), |n| Some(text.parents[*n as usize]).filter(|p| *p != NONE)).find(|n| tree.node(*n).kind == Kind::Function);
            above.is_some_and(|f| !tree.node(f).is(flag::LAMBDA) && tree.node(f).sym != NONE && around(text, f, id).is_empty())
        })
    };
    tree.subtree(node).all(|id| match tree.node(id).kind {
        Kind::Throw | Kind::Try => false,
        Kind::Call => called(text, id).is_some_and(|name| {
            bare(text, &name) || project.holding(&name).filter(|p| p.ends_with(".java") && *p != text.path).take(LOOKED).any(|p| (*project.text(p)).as_ref().is_some_and(|t| bare(t, &name)))
        }),
        _ => true,
    })
}

fn around(text: &Text, function: NodeId, first: NodeId) -> Vec<String> {
    let tree = &text.tree;
    let mut out = Vec::new();
    let mut at = first;
    while at != function {
        let up = text.parents[at as usize];
        if tree.node(up).kind == Kind::Try && tree.node(at).role == Role::Body {
            for clause in tree.with_role(up, Role::Catch) {
                // `catch (final IOException | SQLException e)`
                let head = slice(text, clause).split_once('(').and_then(|(_, r)| r.split_once(')')).map_or("", |(h, _)| h).trim();
                let types = head.trim_start_matches("final ").rsplit_once(char::is_whitespace).map_or("", |(t, _)| t);
                out.extend(types.split('|').map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()));
            }
        }
        at = up;
    }
    out.extend(declared(text, function).split(',').map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()));
    out
}

/// What a method says that it throws, as written.
pub fn declared(text: &Text, function: NodeId) -> &str {
    let tree = &text.tree;
    let node = tree.node(function);
    if node.sym == NONE || node.is(flag::LAMBDA) {
        return "";
    }
    let end = tree.child(function, Role::Body).map_or(node.end, |b| tree.node(b).start);
    let head = &text.source[node.start as usize..end as usize];
    head.rsplit_once(")").and_then(|(_, r)| r.split_once("throws ")).map_or("", |(_, list)| list)
}

/// `shop.query.Wrapper<Row> query` as the file writes the others: `Wrapper<Row> query`,
/// with its import when it has none.
pub fn shortened(text: &Text, head: &str) -> (String, Vec<Edit>) {
    let (mut out, mut edits) = (head.to_owned(), Vec::new());
    if !matches!(text.tree.lang, Lang::Java | Lang::Kotlin) {
        return (out, edits);
    }
    let end = if text.tree.lang == Lang::Java { ";" } else { "" };
    let source = &text.source;
    let imports: Vec<(usize, usize)> = text.tree.tops().into_iter().map(|c| text.tree.node(c)).filter(|n| n.kind == Kind::Import)
        .map(|n| (line_start(source, n.start as usize), line_end(source, n.end as usize))).collect();
    let said = |i: &(usize, usize)| source[i.0..i.1].trim();
    let long = |w: &&str| w.rsplit_once('.').is_some_and(|(package, class)| class.starts_with(char::is_uppercase) && package.split('.').all(|p| p.starts_with(|c: char| c.is_ascii_lowercase())));
    let mut names: Vec<&str> = head.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')).filter(long).collect();
    names.sort_unstable();
    names.dedup();
    for name in names {
        let class = name.rsplit('.').next().unwrap_or(name);
        let line = format!("import {name}{end}");
        if !imports.iter().any(|i| said(i) == line) {
            // Another class of this name, or no import to stand beside.
            let used = source.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|w| w == class);
            let own: Vec<_> = imports.iter().filter(|i| !said(i).starts_with("import static")).collect();
            let Some(last) = own.last().filter(|_| !used) else { continue };
            let at = own.iter().find(|i| said(i) > line.as_str()).map_or(last.1, |i| i.0);
            edits.push(Edit { path: text.path.clone(), start: at, end: at, text: format!("{line}\n") });
        }
        out = out.replace(name, class);
    }
    (out, edits)
}

/// A function of Kotlin made of these statements would not mean the same.
pub fn kotlin(text: &Text, functions: &[NodeId], nodes: &[NodeId], inputs: &[String]) -> Result<(), String> {
    let tree = &text.tree;
    for f in functions {
        let n = tree.node(*f);
        // `apply { … }`, `launch { … }`: names in it may be those of an object
        // nothing shows, and what it calls may wait.
        if n.sym == NONE || n.is(flag::LAMBDA) {
            return Err("it depends on the block around it".into());
        }
        if tree.with_role(*f, Role::Param).any(|p| tree.name(p) == "this") {
            return Err("it needs an object it is not given".into());
        }
        if tree.with_role(*f, Role::Decorator).any(|d| tree.name(d).ends_with("Composable")) {
            return Err("only a function of the screen may call it".into());
        }
    }
    let set = |id: NodeId| tree.node(id).role == Role::Target && tree.node(id).kind == Kind::Name && tree.node(text.parents[id as usize]).kind == Kind::Assign;
    match nodes.iter().flat_map(|n| tree.subtree(*n)).find(|id| set(*id) && inputs.iter().any(|i| i == tree.name(*id))) {
        Some(id) => Err(format!("it sets `{}`, and a parameter never changes", tree.name(id))),
        None => Ok(()),
    }
}

/// What `name` stands for in a file: its package comes before `.*` imports.
fn meaning(project: &Project, text: &Text, name: &str) -> String {
    let Some(unit) = project.unit(&text.path) else { return format!("{}:{name}", text.path) };
    let package = jvm_package(text);
    match unit.exports.iter().rev().find(|(n, _)| **n == *name).map(|e| &e.1) {
        Some(Ex::Import(module, what)) => format!("{module}.{}", what.as_deref().unwrap_or("")),
        Some(_) => format!("{package}.{name}"),
        None if text.tree.lang == Lang::Kotlin && KOTLIN.contains(&name) && project.class(name).is_none() => format!("kotlin.{name}"),
        None if LANG.contains(&name) => format!("java.lang.{name}"),
        None => {
            let near = project.class(name).is_some_and(|(u, _)| project.text(&u.path).as_ref().as_ref().is_some_and(|t| jvm_package(t) == package))
                || project.named(name).any(|(u, _)| project.text(&u.path).as_ref().as_ref().is_some_and(|t| jvm_package(t) == package));
            let known = near || project.class(name).is_some() || project.named(name).next().is_some();
            let mut stars: Vec<&str> = unit.stars.iter().map(|s| &**s).collect();
            stars.sort_unstable();
            if known { format!("{package}.{name}") } else { format!("*{}", stars.join(" ")) }
        }
    }
}

pub fn same_meanings(project: &Project, kept: &Text, other: &Text, names: &HashSet<String>) -> Result<(), String> {
    if kept.path == other.path {
        return Ok(());
    }
    let mut names: Vec<&String> = names.iter().collect();
    names.sort_unstable();
    for name in names {
        let own = |t: &Text| project.unit(&t.path).is_some_and(|u| u.exports.iter().any(|(n, e)| **n == **name && !matches!(e, Ex::Import(..))));
        if meaning(project, kept, name) != meaning(project, other, name) && !(own(kept) && own(other) && twins(kept, other, name)) {
            return Err(format!("`{name}` is not the same in both files"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sci_engine::Engine;

    #[test]
    fn a_long_name_becomes_an_import() {
        let text = Text::read("A.java", "package shop;\n\nimport java.util.List;\nimport org.last.Other;\n\nclass A {\n    List<Wrapped> all;\n}\n".into()).unwrap();
        let (head, edits) = shortened(&text, "void f(java.util.List<Row> a, my.query.Wrapper<Row> b, my.Wrapped c) {");
        assert_eq!(head, "void f(List<Row> a, Wrapper<Row> b, my.Wrapped c) {");
        assert_eq!(crate::apply(&text.source, edits.iter().collect()).unwrap().lines().nth(3), Some("import my.query.Wrapper;"));
        assert_eq!(edits.len(), 1);
    }

    /// `Int` of Kotlin is the same in both files, whatever they import; an
    /// `Int` of their own, in another package, is not.
    #[test]
    fn kotlin_types_are_the_same_in_both_files() {
        let dir = tempfile::tempdir().unwrap();
        for (path, source) in [
            ("a.kt", "import kotlin.math.*\n\nfun countA(values: List<String>, limit: Int): Int {\n    var total = 0\n    for (v in values) {\n        if (v.length > limit) total += v.length\n    }\n    return total\n}\n"),
            ("b.kt", "fun countB(values: List<String>, limit: Int): Int {\n    var total = 0\n    for (v in values) {\n        if (v.length > limit) total += v.length\n    }\n    return total\n}\n"),
            ("c.kt", "package other\n\nclass Int\n"),
        ] {
            std::fs::write(dir.path().join(path), source).unwrap();
        }
        let cache = tempfile::tempdir().unwrap();
        let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
        let state = engine.refresh(|_, _| {}).unwrap();
        let project = Project::new(&engine, &state);
        let of = |path: &str| meaning(&project, project.text(path).as_ref().as_ref().unwrap(), "Int");
        assert_eq!(of("a.kt"), of("b.kt"));
        assert_ne!(of("c.kt"), of("b.kt"));
    }
}
