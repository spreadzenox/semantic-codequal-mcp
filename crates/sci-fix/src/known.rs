//! What each file that a correction writes knows once it is written: every name
//! it reads is declared or imported there, and every import still serves.
use crate::project::{self, Project};
use crate::scopes::Scopes;
use crate::view;
use sci_engine::pair::Text;
use sci_uast::{Kind, Lang, NodeId, Op, Role, NONE};
use std::collections::HashSet;
use std::rc::Rc;

type File = (Rc<Option<Text>>, Text);

/// Types that need no import.
const PYTHON: &[&str] = &[
    "str", "int", "float", "bool", "bytes", "bytearray", "None", "list", "dict", "tuple", "set", "frozenset", "object", "type", "complex", "range",
    "slice", "memoryview", "BaseException", "Exception", "OSError", "ValueError", "KeyError", "TypeError", "RuntimeError", "True", "False", "staticmethod", "classmethod",
];
const RUST: &[&str] = &[
    "String", "Vec", "Option", "Result", "Box", "Self", "Some", "None", "Ok", "Err", "Fn", "FnMut", "FnOnce", "Iterator", "IntoIterator", "DoubleEndedIterator",
    "ExactSizeIterator", "Extend", "Into", "From", "TryFrom", "TryInto", "AsRef", "AsMut", "Default", "Clone", "Copy", "Send", "Sync", "Sized", "Unpin", "Drop",
    "ToString", "ToOwned", "Eq", "Ord", "PartialEq", "PartialOrd", "Future", "IntoFuture",
];
const SCRIPT: &[&str] = &[
    "Array", "ArrayBuffer", "AsyncGenerator", "AsyncIterable", "AsyncIterator", "Awaited", "BigInt", "Blob", "Boolean", "Buffer", "DataView", "Date", "Document",
    "Element", "Error", "Event", "EventTarget", "Exclude", "Extract", "File", "FormData", "Function", "Generator", "Headers", "Intl", "Iterable", "Iterator", "JSON",
    "KeyboardEvent", "Map", "Math", "MouseEvent", "Node", "NodeJS", "NonNullable", "Number", "Object", "Omit", "Parameters", "Partial", "Pick", "PointerEvent",
    "Promise", "PromiseLike", "ReadableStream", "Readonly", "ReadonlyArray", "ReadonlyMap", "ReadonlySet", "Record", "RegExp", "Request", "RequestInit", "Required",
    "Response", "ReturnType", "Set", "Storage", "String", "Symbol", "URL", "URLSearchParams", "WeakMap", "WeakSet", "WebSocket", "Window", "Worker", "JSX",
    "AbortController", "AbortSignal", "TypeError", "RangeError", "SyntaxError", "InstanceType", "ConstructorParameters", "ThisType", "DOMException", "DOMRect",
    "Uint8Array", "Uint16Array", "Uint32Array", "Int8Array", "Int16Array", "Int32Array", "Float32Array", "Float64Array", "TextDecoder", "TextEncoder", "WritableStream",
];

fn known(t: &Text) -> HashSet<String> {
    let mut all = view::bound(t, &[0]);
    let tops = t.tree.tops();
    all.extend(tops.iter().flat_map(|id| match t.tree.node(*id).kind {
        Kind::Import => project::words(view::slice(t, *id)).collect::<Vec<_>>(),
        _ => vec![t.tree.name(*id)],
    }).map(str::to_owned));
    all
}

/// Is it written there as a name of its own: not in `a.Name`, `a::Name`, `'name'`?
fn alone(t: &Text, name: &str) -> bool {
    let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    t.source.match_indices(name).any(|(i, _)| {
        let (before, after) = (&t.source[..i], &t.source[i + name.len()..]);
        !before.ends_with(['\'', '"', '`', '.']) && !before.ends_with("::") && !part(before.chars().next_back()) && !part(after.chars().next())
    })
}

/// A name that a file now reads, that none of the files read before without
/// saying what it is, and that nothing there declares.
pub fn stranger(project: &Project, files: &[File]) -> Option<String> {
    let unread = |t: &Text| project::free(t, &[0], &known(t));
    let before: HashSet<String> = files.iter().filter_map(|(old, _)| (**old).as_ref()).flat_map(|t| unread(t)).collect();
    let mut out: Vec<String> = files.iter().flat_map(|(_, new)| {
        let directory = |p: &str| p.rsplit_once('/').map_or("", |p| p.0).to_owned();
        let foreign = |n: &str| {
            // What waits for a type, until somebody gives it.
            if n.starts_with(crate::extract::UNKNOWN) {
                return false;
            }
            let large = n.len() > 1 && n.starts_with(char::is_uppercase);
            match new.tree.lang {
                Lang::Python => !PYTHON.contains(&n),
                Lang::Rust => large && !RUST.contains(&n),
                Lang::TypeScript => large && !SCRIPT.contains(&n) && !["HTML", "SVG", "CSS", "React", "RTC", "WebGL"].iter().any(|w| n.starts_with(w)),
                Lang::Go => new.source.match_indices(&format!("{n}.")).any(|(i, w)| new.source[i + w.len()..].starts_with(char::is_uppercase) && !new.source[..i].ends_with(|c: char| c.is_alphanumeric() || "_.\"".contains(c))),
                Lang::Java | Lang::Kotlin | Lang::Php => large && project.class(n).is_some_and(|(u, _)| directory(&u.path) != directory(&new.path)),
                _ => false,
            }
        };
        unread(new).into_iter().filter(|n| !before.contains(n) && foreign(n) && alone(new, n)).collect::<Vec<_>>()
    }).collect();
    // What the file the code comes from declares or imports.
    if files.len() > 1 && files.iter().all(|(_, new)| crate::place::shares(new.tree.lang)) {
        let from: Vec<_> = files.iter().filter_map(|(old, _)| (**old).as_ref()).map(|t| (t.path.as_str(), known(t))).collect();
        for (old, new) in files {
            let own = (**old).as_ref().map(unread).unwrap_or_default();
            out.extend(unread(new).into_iter().filter(|n| !own.contains(n) && alone(new, n) && from.iter().any(|(p, k)| *p != new.path && k.contains(n))));
        }
    }
    out.sort();
    out.into_iter().next()
}

/// Names of these functions, or of what is `within` them, that no block of them declares.
fn loose<'a>(t: &'a Text, functions: impl Iterator<Item = NodeId>, within: Option<NodeId>) -> HashSet<&'a str> {
    functions.flat_map(|f| {
        let scopes = Scopes::of(t, f);
        let within = within.unwrap_or(f);
        t.tree.subtree(within).filter(|n| t.tree.node(*n).kind == Kind::Name && scopes.holder(*n).is_none()).map(|n| t.tree.name(n)).collect::<Vec<_>>()
    }).collect()
}

/// A variable that the new function reads and that was one of the function its
/// lines come from.
pub fn adrift(files: &[File], added: Option<&(String, String)>) -> Option<String> {
    let (name, path) = added?;
    let new = files.iter().map(|f| &f.1).find(|t| t.path == *path)?;
    let f = new.tree.functions().find(|f| new.tree.name(*f) == name)?;
    let outer = |t: &Text| -> Vec<NodeId> {
        let all: Vec<NodeId> = t.tree.functions().collect();
        all.iter().copied().filter(|f| !all.iter().any(|o| o != f && t.tree.subtree(*o).contains(f))).collect()
    };
    let olds: Vec<&Text> = files.iter().filter_map(|(old, _)| (**old).as_ref()).collect();
    let before: HashSet<&str> = olds.iter().flat_map(|t| loose(t, outer(t).into_iter(), None)).collect();
    let tops: HashSet<&str> = files.iter().flat_map(|(_, t)| t.tree.tops().into_iter().flat_map(|c| {
        let targets = t.tree.with_role(c, Role::Target).flat_map(|n| view::names(t, n)).map(|n| t.tree.name(n));
        std::iter::once(t.tree.name(c)).chain(targets).collect::<Vec<_>>()
    })).collect();
    let locals: HashSet<String> = olds.iter().flat_map(|t| view::bound(t, &outer(t))).collect();
    let mut out: Vec<&str> = loose(new, outer(new).into_iter().filter(|o| new.tree.subtree(*o).contains(&f)), Some(f)).into_iter().filter(|n| *n != name && locals.contains(*n) && !before.contains(n) && !tops.contains(n)).collect();
    out.sort_unstable();
    out.first().map(|n| (*n).to_owned())
}

/// A name that an import written inside a function gave it, read in the new
/// text where nothing declares it any more.
pub fn orphaned(files: &[File]) -> Option<String> {
    let mut given: HashSet<String> = HashSet::new();
    for old in files.iter().filter_map(|(old, _)| (**old).as_ref()) {
        for f in old.tree.functions() {
            given.extend(old.tree.subtree(f).filter(|id| crate::extract::import_of(old, *id)).flat_map(|id| project::words(view::slice(old, id))).map(str::to_owned));
        }
    }
    if given.is_empty() {
        return None;
    }
    let mut out: Vec<String> = Vec::new();
    for (old, new) in files {
        let before: HashSet<&str> = (**old).as_ref().map(|t| loose(t, t.tree.functions(), None)).unwrap_or_default();
        let tops = known(new);
        out.extend(loose(new, new.tree.functions(), None).into_iter().filter(|n| given.contains(*n) && !before.contains(n) && !tops.contains(*n)).map(str::to_owned));
    }
    out.sort_unstable();
    out.into_iter().next()
}

/// A variable the new function reads or writes that nothing there declares:
/// not a parameter of it, not at the top of its file, not imported there and
/// not a member of its class. Called names are not variables: what they call
/// may stand in a header nobody here reads.
pub fn unknown(project: &Project, files: &[File], added: Option<&(String, String)>) -> Option<String> {
    let (name, path) = added?;
    let new = files.iter().map(|f| &f.1).find(|t| t.path == *path)?;
    // In other languages strangers and adrift refuse what is not known.
    if !matches!(new.tree.lang, Lang::C | Lang::Cpp) {
        return None;
    }
    let tree = &new.tree;
    let f = tree.functions().find(|f| tree.name(*f) == name)?;
    let scopes = Scopes::of(new, f);
    let mut freevar: HashSet<String> = HashSet::new();
    for id in tree.subtree(f).filter(|n| tree.node(*n).kind == Kind::Name && scopes.holder(*n).is_none()) {
        let node = tree.node(id);
        // `obj.field`, `std::thing`: the object is a qualifier there, and a
        // missed variable is still caught where it stands or is written alone.
        let p = new.parents[id as usize];
        if node.role == Role::Callee || node.role == Role::Object && p != NONE && tree.node(p).kind == Kind::Member {
            continue;
        }
        let n = tree.name(id);
        if !n.is_empty() && n != "_" && !n.starts_with(crate::extract::UNKNOWN) {
            freevar.insert(n.to_owned());
        }
    }
    // A name already free in this file was declared by what it includes:
    // the new function reads it there as the old ones did.
    let before: HashSet<String> = files
        .iter()
        .find(|(_, new)| new.path == *path)
        .and_then(|(old, _)| (**old).as_ref())
        .map(|old| loose(old, old.tree.functions(), None).into_iter().map(str::to_owned).collect::<HashSet<String>>())
        .unwrap_or_default();
    let mut tops: HashSet<String> = HashSet::new();
    for c in tree.tops() {
        tops.insert(tree.name(c).to_owned());
        for t in tree.with_role(c, Role::Target) {
            for n in view::names(new, t) {
                tops.insert(tree.name(n).to_owned());
            }
        }
        if tree.node(c).kind == Kind::Import {
            tops.extend(project::words(view::slice(new, c)).map(str::to_owned));
            for ch in tree.children(c) {
                tops.insert(tree.name(ch).to_owned());
            }
        }
    }
    // What its class holds, where a bare name may be one that holds.
    let members: HashSet<String> = {
        let mut at = f;
        let mut class = NONE;
        loop {
            let p = new.parents[at as usize];
            if p == NONE { break; }
            if tree.node(p).kind == Kind::Class && tree.node(p).op != Op::Namespace {
                class = p;
                break;
            }
            at = p;
        }
        let mut set: HashSet<String> = HashSet::new();
        if class != NONE {
            if let Some(body) = tree.child(class, Role::Body) {
                for ch in tree.children(body) {
                    match tree.node(ch).kind {
                        Kind::Function => { set.insert(tree.name(ch).to_owned()); }
                        Kind::Let => {
                            for t in tree.with_role(ch, Role::Target) {
                                for n in view::names(new, t) {
                                    set.insert(tree.name(n).to_owned());
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            let own = tree.name(class).rsplit('.').next().unwrap_or("").to_owned();
            for base in std::iter::once(own.as_str()).chain(project.above(&own).iter().map(String::as_str)) {
                if let Some((_, decl)) = project.class(base) {
                    set.extend(decl.fields.iter().map(|(field, _)| field.to_string()));
                }
            }
        }
        set
    };
    let member = |n: &str| matches!(tree.lang, Lang::Java | Lang::CSharp | Lang::Swift | Lang::Kotlin | Lang::Cpp | Lang::Ruby)
        && (members.contains(n) || {
            let mut at = f;
            let mut own = String::new();
            loop {
                let p = new.parents[at as usize];
                if p == NONE { break; }
                if tree.node(p).kind == Kind::Class && tree.node(p).op != Op::Namespace {
                    own = tree.name(p).rsplit('.').next().unwrap_or("").to_owned();
                    break;
                }
                at = p;
            }
            !own.is_empty() && (project.defines(&own, n) || project.above(&own).iter().any(|base| project.defines(base, n)))
        });
    let builtin = |n: &str| matches!(tree.lang, Lang::Python) && PYTHON.contains(&n)
        || matches!(tree.lang, Lang::Rust) && RUST.contains(&n)
        || matches!(tree.lang, Lang::JavaScript | Lang::TypeScript) && SCRIPT.contains(&n)
        || ["true", "false", "null", "nil", "undefined", "this", "self", "super", "cls"].contains(&n)
        || tree.lang == Lang::Kotlin && n == "it";
    let mut out: Vec<String> = freevar.into_iter().filter(|n| !before.contains(n) && !tops.contains(n) && !builtin(n) && !member(n)
        && project.meaning(path, n) == crate::project::Meaning::Outside).collect();
    out.sort_unstable();
    out.into_iter().next()
}

/// A parameter that is set before it is read, or whose size was that of an array.
pub fn idle_parameter(files: &[File], added: Option<&(String, String)>) -> Option<String> {
    let (name, path) = added?;
    let new = files.iter().map(|f| &f.1).find(|t| t.path == *path)?;
    let tree = &new.tree;
    let f = tree.functions().find(|f| tree.name(*f) == name)?;
    tree.with_role(f, Role::Param).filter(|p| !tree.name(*p).is_empty()).find_map(|p| {
        let own = tree.name(p);
        let named = |id: NodeId| tree.node(id).kind == Kind::Name && tree.name(id) == own;
        let first = tree.child(f, Role::Body).and_then(|b| tree.subtree(b).find(|id| named(*id)))?;
        let up = new.parents[first as usize];
        let reads = tree.with_role(up, Role::Value).any(|v| tree.subtree(v).any(named));
        // `if (c) { x = 1; } use(x);` reads what it was given.
        let part = if tree.node(up).kind == Kind::Loop { up } else { new.parents[up as usize] };
        let within = tree.subtree(f).filter(|id| named(*id)).all(|id| (part..part + tree.node(part).size).contains(&id));
        let set = within && tree.node(first).role == Role::Target && matches!(tree.node(up).kind, Kind::Assign | Kind::Loop) && (tree.node(up).kind == Kind::Loop || tree.node(up).op == Op::None) && !reads;
        if set {
            return Some(format!("it sets `{own}` before it reads it"));
        }
        let ty = tree.child(p, Role::Type).map_or("", |t| tree.name(t));
        let said: String = view::slice(new, f).split_whitespace().collect();
        let sized = matches!(tree.lang, Lang::C | Lang::Cpp) && [format!("sizeof({own})"), format!("sizeof{own}")].iter().any(|w| said.contains(w.as_str()));
        (sized && (ty.starts_with(crate::extract::UNKNOWN) || ty.contains(['*', '[']))).then(|| format!("`sizeof` would no longer measure `{own}`"))
    })
}
