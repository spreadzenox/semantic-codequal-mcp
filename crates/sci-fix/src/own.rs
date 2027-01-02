//! What each copy has of its own though it is written the same: the list that a
//! call leaves to the next one, a counter, who calls it, what others set on it.
//! Two that become one share it: they would no longer do what they did.
use crate::extract::Run;
use crate::project::{last, words, Project};
use crate::view::slice;
use sci_engine::pair::Text;
use sci_uast::{Kind, Lang, NodeId, Op, Role, NONE};
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

type File = (Rc<Option<Text>>, Text);

/// Something of that kind that there was once for each copy, and is there less often now.
pub fn shared(project: &Project, files: &[File]) -> Option<String> {
    let mut left: BTreeMap<String, i64> = BTreeMap::new();
    let told = callers(project, files);
    for (old, new) in files {
        for (text, sign) in (**old).iter().map(|t| (t, 1)).chain([(new, -1)]) {
            for what in kept(text, &told) {
                *left.entry(what).or_default() += sign;
            }
        }
    }
    let what = left.into_iter().find(|(_, n)| *n > 0).map(|l| l.0);
    what.or_else(|| files.iter().find_map(|(old, new)| marked((**old).as_ref()?, new)))
}

fn kept(text: &Text, told: &[String]) -> Vec<String> {
    let tree = &text.tree;
    let mut out = Vec::new();
    for f in tree.functions() {
        let Some(body) = tree.child(f, Role::Body) else { continue };
        if tree.lang == Lang::Python {
            let lasting = |p: &NodeId| tree.child(*p, Role::Default).is_some_and(|d| matches!(tree.node(d).kind, Kind::List | Kind::Map | Kind::Set | Kind::Comp | Kind::Call)) && changed(text, body, tree.name(*p));
            out.extend(tree.with_role(f, Role::Param).filter(lasting).map(|_| "each of them keeps its own default value between two calls".to_owned()));
        }
    }
    // `static int level = [] { const char *e = …`: the variable is no constant.
    let fixed = |l: &str| l.split('=').next().is_some_and(|l| words(l).any(|w| matches!(w, "const" | "constexpr")));
    let states = match tree.lang {
        // A pattern or a table that is filled once is the same for all.
        Lang::Rust => text.source.lines().map(str::trim_start).filter(|l| l.starts_with("static ") && ["static mut ", "Atomic", "Mutex<", "RwLock<", "Cell<"].iter().any(|w| l.contains(w))).count(),
        Lang::C | Lang::Cpp => inside(text, |l| ["static ", "thread_local "].iter().any(|w| l.starts_with(w)) && (!l.contains('(') || l.contains("(*")) && !fixed(l) || l.starts_with("static ") && l.contains('=') && !fixed(l)),
        Lang::Php => inside(text, |l| l.starts_with("static $")),
        _ => 0,
    };
    out.extend((0..states).map(|_| "each of them keeps its own `static` between two calls".to_owned()));
    out.extend(sci_uast::callers(tree.lang, &text.source).into_iter().map(|w| format!("`{w}` tells which function it is in")));
    let calls = (0..tree.nodes.len() as NodeId).filter(|id| !told.is_empty() && tree.node(*id).kind == Kind::Call).filter_map(|id| tree.child(id, Role::Callee)).map(|c| tree.name(c));
    out.extend(calls.filter(|c| told.iter().any(|t| t == c)).map(|c| format!("`{c}` is told which function calls it")));
    out
}

/// Lines of the bodies of functions.
fn inside(text: &Text, is: impl Fn(&str) -> bool) -> usize {
    let tree = &text.tree;
    let bodies: Vec<(usize, usize)> = tree.functions().filter_map(|f| tree.child(f, Role::Body)).map(|b| (tree.node(b).start as usize, tree.node(b).end as usize)).collect();
    let mut at = 0;
    text.source.split_inclusive('\n').filter(|l| {
        let start = at;
        at += l.len();
        is(l.trim_start()) && bodies.iter().any(|(a, b)| *a < start && start < *b)
    }).count()
}

/// Does the body change what the parameter was given, or let others have it?
fn changed(text: &Text, body: NodeId, name: &str) -> bool {
    const READ: [&str; 14] = ["get", "items", "keys", "values", "copy", "index", "count", "len", "list", "dict", "set", "tuple", "sorted", "isinstance"];
    let tree = &text.tree;
    tree.subtree(body).filter(|id| tree.node(*id).kind == Kind::Name && tree.name(*id) == name).any(|id| {
        let up = text.parents[id as usize];
        let (n, role) = (tree.node(up), tree.node(id).role);
        match n.kind {
            Kind::Member => !READ.contains(&tree.name(up)),
            Kind::Index => n.role == Role::Target,
            Kind::Call => role == Role::Arg && !tree.child(up, Role::Callee).is_some_and(|c| READ.contains(&tree.name(c))),
            Kind::Binary | Kind::Unary | Kind::If | Kind::Loop | Kind::Clause | Kind::Template => false,
            Kind::Spread => false,
            _ => true,
        }
    })
}

/// C# gives the name of the caller to whoever asks for it.
fn callers(project: &Project, files: &[File]) -> Vec<String> {
    if !files.iter().any(|(_, new)| new.tree.lang == Lang::CSharp) {
        return Vec::new();
    }
    let mut out: Vec<String> = project.holding("CallerMemberName").filter_map(|p| (*project.text(p)).as_ref().map(|text| {
        let tree = &text.tree;
        tree.functions().filter(|f| tree.with_role(*f, Role::Param).any(|p| slice(text, p).contains("CallerMemberName"))).map(|f| tree.name(f).to_owned()).collect::<Vec<_>>()
    })).flatten().collect();
    out.sort();
    out.dedup();
    out
}

/// `load.label = "a"`, where `load` is now the function of another file.
fn marked(old: &Text, new: &Text) -> Option<String> {
    if !crate::place::shares(old.tree.lang) {
        return None;
    }
    let tree = &old.tree;
    let own = |t: &Text| -> HashSet<String> { t.tree.functions().map(|f| t.tree.name(f).to_owned()).collect() };
    let (before, after) = (own(old), own(new));
    (0..tree.nodes.len() as NodeId).filter(|id| tree.node(*id).kind == Kind::Member && tree.node(*id).role == Role::Target)
        .filter_map(|id| tree.child(id, Role::Object)).filter(|o| tree.node(*o).kind == Kind::Name).map(|o| tree.name(o))
        .find(|n| before.contains(*n) && !after.contains(*n)).map(|n| format!("something is set on `{n}` itself"))
}

/// Macros, and methods that a trait or an extension gives, are of the file that
/// declares them: `tag!()` and `n.label()` may be two things in two files.
pub fn given(lang: Lang, code: &str, files: &[&Text]) -> Option<String> {
    let calls = |name: &str, before: &[&str], after: &[&str]| !name.is_empty() && code.match_indices(name).any(|(i, _)| {
        before.iter().any(|b| code[..i].ends_with(b)) && after.iter().any(|a| code[i + name.len()..].starts_with(a))
    });
    files.iter().find_map(|text| match lang {
        Lang::Rust => {
            let macros = text.source.match_indices("macro_rules! ").map(|(i, m)| words(&text.source[i + m.len()..]).next().unwrap_or(""));
            let one = macros.into_iter().find(|m| code.match_indices(m).any(|(i, _)| code[i + m.len()..].starts_with('!') && !code[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_'))).map(|m| format!("{m}!"));
            let tree = &text.tree;
            let traits = (0..tree.nodes.len() as NodeId).filter(|c| tree.node(*c).kind == Kind::Class && tree.node(*c).op == Op::Trait);
            one.or_else(|| traits.flat_map(|c| tree.subtree(c)).filter(|f| tree.node(*f).kind == Kind::Function).map(|f| tree.name(f)).find(|m| calls(m, &[".", "::"], &["(", "::<"])).map(str::to_owned))
        }
        Lang::Kotlin | Lang::Swift => {
            let private = text.source.lines().map(str::trim_start).filter(|l| l.starts_with("private ") || l.starts_with("fileprivate "));
            let kotlin = private.clone().filter_map(|l| l.split_once("fun ")).filter_map(|(_, l)| l.split('(').next()).filter_map(|h| h.rsplit_once('.')).map(|(_, m)| m.trim());
            let swift = text.source.split("\nprivate extension ").chain(text.source.split("\nfileprivate extension ")).skip(1).flat_map(|e| e.split("\n}").next().unwrap_or("").split("func ").skip(1).map(|f| words(f).next().unwrap_or("")).collect::<Vec<_>>());
            let mut all: Vec<&str> = if lang == Lang::Kotlin { kotlin.collect() } else { swift.collect() };
            all.sort_unstable();
            all.into_iter().find(|m| calls(m, &["."], &["(", " {"])).map(str::to_owned)
        }
        _ => None,
    })
}

/// Outside the project, what is undone when its value goes: a folder that is deleted, a server that stops.
const UNDONE: &[&str] = &[
    "TempDir", "tempdir", "TempPath", "NamedTempFile", "TemporaryDirectory", "NamedTemporaryFile", "MockServer", "ServerGuard", "TcpListener", "UdpSocket",
];

/// A variable of these statements that they keep for themselves, whose end undoes
/// something: `fichier`, whose `Drop` deletes the file that the rest reads.
pub fn freed(project: &Project, r: &Run, functions: &[NodeId], outputs: &[String]) -> Option<String> {
    let (tree, lang) = (&r.text.tree, r.text.tree.lang);
    if !matches!(lang, Lang::Rust | Lang::Cpp | Lang::Python | Lang::Php | Lang::Swift) {
        return None;
    }
    // Nothing is left to do after them: it ends at the same time.
    let function = tree.node(*functions.first()?);
    if r.text.source.get(r.span().1..function.end as usize).is_none_or(|rest| !rest.contains(char::is_alphanumeric)) {
        return None;
    }
    // A pointer into something that goes: `text.c_str()`.
    let points = lang == Lang::Cpp && outputs.iter().any(|o| project.type_of(r.text, functions, o).is_some_and(|t| t.contains(['*', '&']) || t.contains("string_view") || t.contains("span<")));
    told(project, r, functions).into_iter().filter(|(name, _)| !outputs.contains(name)).find_map(|(name, said)| {
        let owns = || said.first().is_some_and(|t| !t.contains(['*', '&']) && (t.contains("string") || t.contains("vector") || t.contains("unique_ptr") || t.contains("stream")));
        (ends(project, lang, &said) || points && owns()).then_some(name)
    })
}

/// `argv: list.as_mut_ptr()`, `out->data = buffer`: what is kept points into a
/// variable of these statements, that ends with the new function.
pub fn dangling(project: &Project, r: &Run, outputs: &[String]) -> Option<String> {
    let (tree, lang) = (&r.text.tree, r.text.tree.lang);
    let up = |n: NodeId| r.text.parents[n as usize];
    let root = |mut n: NodeId| {
        while let Some(o) = tree.child(n, Role::Object) { n = o; }
        tree.name(n).to_owned()
    };
    if lang == Lang::Rust {
        let taken = r.all().filter(|n| tree.node(*n).kind == Kind::Call && tree.child(*n, Role::Callee).is_some_and(|c| matches!(tree.name(c), "as_ptr" | "as_mut_ptr")));
        if let Some(n) = taken.filter(|n| {
            // Given at once to what reads it: `open(name.as_ptr())`.
            let mut at = *n;
            while tree.node(at).role != Role::Arg && matches!(tree.node(up(at)).kind, Kind::Cast | Kind::Unary) { at = up(at); }
            !(tree.node(at).role == Role::Arg && tree.node(up(at)).kind == Kind::Call)
        }).map(|n| tree.child(n, Role::Callee).map_or(String::new(), root)).find(|n| !outputs.contains(n)) {
            return Some(n);
        }
        // `let id = fmt_u64(n, &mut buf);` kept: `id` is made from a reference
        // to a variable of these statements, that ends with the new function.
        let mut locals: HashSet<String> = HashSet::new();
        for n in r.all().filter(|n| tree.node(*n).kind == Kind::Let) {
            for t in tree.with_role(n, Role::Target).filter(|t| tree.node(*t).kind == Kind::Name) {
                locals.insert(tree.name(t).to_owned());
            }
        }
        let functions = r.functions();
        let from_local = |value: NodeId, borrowed: &[(String, String)]| -> Option<String> {
            // A call that gives a value of its own, as its declaration says,
            // does not point into what it was given.
            let owned = |call: NodeId| project.value(r.text, &functions, call, 6).is_some_and(|ty| !ty.contains(['&', '*', '\'']));
            for n in tree.subtree(value) {
                if tree.node(n).kind == Kind::Unary && matches!(tree.node(n).op, Op::Ref | Op::RefMut) {
                    if let Some(inner) = tree.child(n, Role::Value).or_else(|| tree.children(n).next()) {
                        let name = root(inner);
                        let local = if locals.contains(&name) { Some(name.clone()) } else { borrowed.iter().find(|(v, _)| v == &name).map(|(_, l)| l.clone()) };
                        if let Some(local) = local {
                            let mut at = n;
                            let mut call = None;
                            while at != value {
                                let above = up(at);
                                if above == NONE { break; }
                                if tree.node(above).kind == Kind::Call { call = Some(above); break; }
                                at = above;
                            }
                            if call.is_none_or(|c| !owned(c)) { return Some(local); }
                        }
                    }
                }
                if tree.node(n).kind == Kind::Call {
                    if let Some(callee) = tree.child(n, Role::Callee).filter(|c| matches!(tree.name(*c), "as_str" | "as_bytes" | "as_ptr" | "as_mut_ptr" | "deref")) {
                        if let Some(obj) = tree.child(callee, Role::Object) {
                            let name = root(obj);
                            let local = if locals.contains(&name) { Some(name.clone()) } else { borrowed.iter().find(|(v, _)| v == &name).map(|(_, l)| l.clone()) };
                            if let Some(local) = local {
                                if !owned(n) { return Some(local); }
                            }
                        }
                    }
                }
            }
            // `let other = r;` where `r` already borrows the variable.
            if tree.node(value).kind == Kind::Name {
                let name = root(value);
                if let Some((_, l)) = borrowed.iter().find(|(v, _)| v == &name) { return Some(l.clone()); }
            }
            None
        };
        let mut borrowed: Vec<(String, String)> = Vec::new();
        for _ in 0..=r.nodes.len() {
            let mut changed = false;
            for n in r.all().filter(|n| matches!(tree.node(*n).kind, Kind::Let | Kind::Assign)) {
                let (Some(target), Some(value)) = (tree.child(n, Role::Target), tree.child(n, Role::Value)) else { continue };
                let name = root(target);
                if borrowed.iter().any(|(v, _)| v == &name) { continue; }
                if let Some(l) = from_local(value, &borrowed) {
                    borrowed.push((name, l));
                    changed = true;
                }
            }
            if !changed { break; }
        }
        if let Some((_, l)) = borrowed.iter().find(|(v, _)| outputs.contains(v)) {
            return Some(l.clone());
        }
        for n in r.all().filter(|n| tree.node(*n).kind == Kind::Return) {
            // A return of a function inside these statements is its own.
            let mut at = n;
            let mut nested = false;
            loop {
                let p = r.text.parents[at as usize];
                if p == NONE || r.nodes.contains(&p) { break; }
                if tree.node(p).kind == Kind::Function { nested = true; break; }
                at = p;
            }
            if nested { continue; }
            if let Some(value) = tree.child(n, Role::Value) {
                if let Some(l) = from_local(value, &borrowed) { return Some(l); }
            }
        }
        if r.whole {
            if let Some(last) = r.nodes.last().copied() {
                let tail = matches!(tree.node(last).kind, Kind::Call | Kind::Name | Kind::Member | Kind::Index | Kind::Unary | Kind::Binary | Kind::Cast | Kind::If);
                if tail {
                    if let Some(l) = from_local(last, &borrowed) { return Some(l); }
                }
            }
        }
        return None;
    }
    if !matches!(lang, Lang::C | Lang::Cpp) {
        return None;
    }
    let lets: Vec<NodeId> = r.all().filter(|n| tree.node(*n).kind == Kind::Let).collect();
    let made = |n: &str| lets.iter().find(|l| tree.with_role(**l, Role::Target).any(|t| tree.name(t) == n)).copied();
    if let Some(n) = r.all().filter(|n| matches!(tree.node(*n).kind, Kind::Assign | Kind::Let)).find_map(|n| {
        let target = root(tree.child(n, Role::Target)?);
        let mut value = tree.child(n, Role::Value)?;
        while tree.node(value).kind == Kind::Cast { value = tree.child(value, Role::Value).or_else(|| tree.children(value).last())?; }
        let address = tree.node(value).op == Op::Ref;
        let name = root(if address { tree.child(value, Role::Value).or_else(|| tree.children(value).next())? } else { value });
        let own = made(&name).filter(|_| !outputs.contains(&name))?;
        let array = slice(r.text, own).split('=').next().is_some_and(|s| s.contains(&format!("{name}[")));
        let kept = outputs.contains(&target) || made(&target).is_none();
        (kept && (address || array && tree.node(value).kind == Kind::Name)).then_some(name)
    }) {
        return Some(n);
    }
    // `char *p = buf; return p;`, `return &x;`: the given value points into a
    // variable of these statements, that ends with the new function.
    let mut locals: HashSet<String> = HashSet::new();
    let mut refs: HashSet<String> = HashSet::new();
    for n in r.all().filter(|n| tree.node(*n).kind == Kind::Let) {
        for t in tree.with_role(n, Role::Target).filter(|t| tree.node(*t).kind == Kind::Name) {
            let name = tree.name(t).to_owned();
            if lang == Lang::Cpp && slice(r.text, n).split('=').next().is_some_and(|s| s.contains('&')) { refs.insert(name.clone()); }
            locals.insert(name);
        }
    }
    let mut points: Vec<(String, String)> = Vec::new();
    for _ in 0..=r.nodes.len() {
        let mut changed = false;
        for n in r.all().filter(|n| matches!(tree.node(*n).kind, Kind::Let | Kind::Assign)) {
            let (Some(target), Some(mut value)) = (tree.child(n, Role::Target), tree.child(n, Role::Value)) else { continue };
            let name = root(target);
            if points.iter().any(|(v, _)| v == &name) { continue; }
            while tree.node(value).kind == Kind::Cast {
                let Some(next) = tree.child(value, Role::Value).or_else(|| tree.children(value).last()) else { break };
                value = next;
            }
            let into = if tree.node(value).kind == Kind::Unary && tree.node(value).op == Op::Ref {
                tree.child(value, Role::Value).or_else(|| tree.children(value).next()).map(|v| root(v)).filter(|v| locals.contains(v))
            } else if tree.node(value).kind == Kind::Name {
                let v = root(value);
                if array(r, &v) { Some(v) } else if refs.contains(&v) && locals.contains(&v) { Some(v) } else { points.iter().find(|(p, _)| p == &v).map(|(_, l)| l.clone()) }
            } else { None };
            if let Some(l) = into {
                points.push((name, l));
                changed = true;
            }
        }
        if !changed { break; }
    }
    if let Some((_, l)) = points.iter().find(|(v, _)| outputs.contains(v)) {
        return Some(l.clone());
    }
    let ref_return = lang == Lang::Cpp && r.functions().first().and_then(|f| tree.child(*f, Role::Type)).is_some_and(|t| slice(r.text, t).contains('&'));
    for n in r.all().filter(|n| tree.node(*n).kind == Kind::Return) {
        let mut at = n;
        let mut nested = false;
        loop {
            let p = r.text.parents[at as usize];
            if p == NONE || r.nodes.contains(&p) { break; }
            if tree.node(p).kind == Kind::Function { nested = true; break; }
            at = p;
        }
        if nested { continue; }
        let Some(mut value) = tree.child(n, Role::Value) else { continue };
        while tree.node(value).kind == Kind::Cast {
            let Some(next) = tree.child(value, Role::Value).or_else(|| tree.children(value).last()) else { break };
            value = next;
        }
        if tree.node(value).kind == Kind::Unary && tree.node(value).op == Op::Ref {
            if let Some(v) = tree.child(value, Role::Value).or_else(|| tree.children(value).next()) {
                let name = root(v);
                if locals.contains(&name) { return Some(name); }
            }
            continue;
        }
        if let Some(l) = tree.subtree(value).filter(|x| tree.node(*x).kind == Kind::Name).find_map(|x| {
            let name = tree.name(x).to_owned();
            if tree.node(value).kind == Kind::Name && array(r, &name) { Some(name) } else if tree.node(value).kind == Kind::Name { points.iter().find(|(p, _)| p == &name).map(|(_, l)| l.clone()) } else if tree.node(value).kind == Kind::Binary && points.iter().any(|(p, _)| p == &name) { points.iter().find(|(p, _)| p == &name).map(|(_, l)| l.clone()) } else if ref_return && tree.node(value).kind == Kind::Name && locals.contains(&name) { Some(name) } else { None }
        }) {
            return Some(l);
        }
    }
    None
}

/// Does the end of this variable of theirs undo something?
pub fn undone(project: &Project, r: &Run, functions: &[NodeId], name: &str) -> bool {
    let lang = r.text.tree.lang;
    matches!(lang, Lang::Rust | Lang::Cpp | Lang::Python | Lang::Php) && told(project, r, functions).iter().any(|(n, said)| n == name && ends(project, lang, said))
}

fn ends(project: &Project, lang: Lang, said: &[String]) -> bool {
    said.iter().flat_map(|s| words(s)).any(|w| UNDONE.contains(&w) || undoes(project, lang, w, 3))
}

/// Each variable that these statements set, with what the code says of its type.
fn told(project: &Project, r: &Run, functions: &[NodeId]) -> Vec<(String, Vec<String>)> {
    let tree = &r.text.tree;
    r.nodes.iter().filter(|n| matches!(tree.node(**n).kind, Kind::Let | Kind::Assign)).filter_map(|n| {
        let target = tree.child(*n, Role::Target).filter(|t| tree.node(*t).kind == Kind::Name)?;
        let name = tree.name(target);
        let mut said: Vec<String> = Vec::new();
        said.extend(tree.child(*n, Role::Type).map(|t| slice(r.text, t).to_owned()));
        said.extend(project.type_of(r.text, functions, name));
        // `Guard::new(…)`, `make_unique<Guard>(…)`.
        said.extend(tree.child(*n, Role::Value).map(|v| slice(r.text, v).split('(').next().unwrap_or("").to_owned()));
        Some((name.to_owned(), said))
    }).collect()
}

/// Does a value of this class do something when it goes, itself or by what it holds?
fn undoes(project: &Project, lang: Lang, class: &str, depth: u32) -> bool {
    let itself = match lang {
        Lang::Rust => project.holding("Drop").filter(|p| p.ends_with(".rs")).any(|p| {
            project.beside(p).is_some_and(|s| s.split("Drop for ").skip(1).any(|rest| words(rest.split(['<', '{']).next().unwrap_or("")).last() == Some(class)))
        }),
        // One that does nothing, or what the compiler writes, tells nothing.
        Lang::Cpp => class.starts_with(char::is_uppercase) && project.class(class).is_some() && project.holding(class).any(|p| {
            let mark = format!("~{class}(");
            project.beside(p).is_some_and(|s| s.split(&mark).skip(1).any(|rest| {
                let rest: String = rest.chars().filter(|c| !c.is_whitespace()).take(24).collect();
                !["=default", "{}", "noexcept=default", "override=default", "noexcept{}", "override{}", ";"].iter().any(|e| rest.strip_prefix(')').is_some_and(|r| r.starts_with(e)))
            }))
        }),
        Lang::Python => project.defines(class, "__del__"),
        Lang::Php => project.defines(class, "__destruct"),
        _ => project.defines(class, "deinit"),
    };
    itself || depth > 0 && project.class(class).is_some_and(|(_, c)| {
        c.fields.iter().filter_map(|(_, ty)| last(ty)).any(|f| f != class && undoes(project, lang, f, depth - 1))
    })
}

/// `char text[32];` in these statements.
pub fn array(r: &Run, name: &str) -> bool {
    let tree = &r.text.tree;
    r.all().filter(|n| tree.node(*n).kind == Kind::Let && tree.with_role(*n, Role::Target).any(|t| tree.name(t) == name))
        .any(|n| slice(r.text, n).split('=').next().is_some_and(|s| words(s).any(|w| w == name) && s.contains(&format!("{name}["))))
}
