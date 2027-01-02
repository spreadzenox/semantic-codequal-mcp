//! What only Swift asks of a correction: errors that are announced, values that
//! are copied, files that see each other without a word.
use crate::extract::Run;
use crate::project::{words, Project};
use crate::view::{line_start, slice, Func};
use sci_engine::pair::Text;
use sci_uast::{flag, Kind, NodeId, Op, Role, NONE};
use std::collections::HashSet;

/// What is written before the code of a function: `private func f(a: Int) throws -> Int`.
pub fn head(text: &Text, f: NodeId) -> &str {
    let tree = &text.tree;
    let n = tree.node(f);
    let body = tree.child(f, Role::Body).map_or(n.end, |b| tree.node(b).start);
    text.source.get(n.start as usize..body.max(n.start) as usize).unwrap_or("")
}

/// Is its code compiled again wherever it is called, in another module too?
pub fn inlined(text: &Text, f: NodeId) -> bool {
    let start = crate::call::above(&text.source, line_start(&text.source, text.tree.node(f).start as usize));
    let body = text.tree.child(f, Role::Body).map_or(start, |b| text.tree.node(b).start as usize);
    text.source.get(start..body).is_some_and(|h| ["@inlinable", "@_alwaysEmitIntoClient", "@_transparent"].iter().any(|w| h.contains(w)))
}

pub fn says(text: &Text, f: NodeId, word: &str) -> bool {
    words(head(text, f)).any(|w| w == word)
}

/// `try await f()`, where `f` throws and waits.
pub fn announced(f: &Func, call: &str) -> String {
    let throws = says(f.text, f.node, "throws") || says(f.text, f.node, "rethrows");
    let waits = f.is(flag::ASYNC);
    format!("{}{}{call}", if throws { "try " } else { "" }, if waits { "await " } else { "" })
}

/// The words callers write: `for`, `_`, else the name.
pub fn labels<'a>(f: &Func<'a>) -> Vec<&'a str> {
    let tree = &f.text.tree;
    f.params.iter().map(|p| tree.child(p.node, Role::Key).map_or(tree.name(p.node), |k| tree.name(k))).collect()
}

/// `label: value`, or why the parameter cannot be passed on.
pub fn argument(kept: &Func, nth: usize, value: &str, written: &str) -> Result<String, String> {
    let param = kept.slice(kept.params[nth].node);
    let has = |w: &str| [param, written].iter().any(|t| words(t).any(|x| x == w));
    if has("inout") {
        return Err("a parameter is passed by reference".into());
    }
    if has("autoclosure") {
        return Err("a parameter is computed when it is read".into());
    }
    if kept.params[nth].rest {
        return Err("it takes any number of arguments".into());
    }
    let label = labels(kept)[nth];
    Ok(if label == "_" { value.to_owned() } else { format!("{label}: {value}") })
}

/// Types Swift itself says, the same in every file.
const BUILTIN: [&str; 7] = ["Int", "String", "Bool", "Double", "Data", "Date", "URL"];

fn module(project: &Project, path: &str) -> Option<String> {
    let file = project.unit(path).and_then(|u| u.swift.as_ref());
    // A package or a project file may part the files in targets. Without
    // one, nothing says that two files are in two modules.
    let parted = project.paths.iter().any(|p| p.rsplit('/').next() == Some("Package.swift") || p.contains(".xcodeproj/"));
    if parted {
        if let Some(m) = file.filter(|m| !m.module.is_empty()) {
            return Some(m.module.to_string());
        }
        // Files of one folder under `Sources/<Target>` are one module,
        // read or not; the file itself is no target.
        let parts: Vec<&str> = path.split('/').collect();
        if let Some(i) = parts.iter().position(|p| *p == "Sources") {
            if let Some(target) = parts.get(i + 1).filter(|_| parts.len() > i + 2) {
                return Some(format!("sources:{target}"));
            }
        }
        // In a package, a file of no target stays apart; in a project of
        // Xcode alone, the files are one target here.
        let packaged = project.paths.iter().any(|p| p.rsplit('/').next() == Some("Package.swift"));
        return if packaged { None } else { Some("xcode".to_owned()) };
    }
    // No module in its path: the files are one module, as they were.
    file.map(|_| String::new())
}

pub fn one_module(project: &Project, a: &Text, b: &Text) -> bool {
    let of = |t: &Text| module(project, &t.path);
    of(a).is_some() && of(a) == of(b)
}

/// Is a part of the file only built for some systems?
fn chosen(text: &Text) -> bool {
    text.source.lines().any(|l| l.trim_start().starts_with("#if"))
}

/// Do the names of `kept` mean the same in the other file of its module?
/// Every file of a module sees what the others declare, but what is private.
pub fn same_meanings(project: &Project, kept: &Text, other: &Text, names: &HashSet<String>) -> Result<(), String> {
    if !one_module(project, kept, other) {
        return Err("they are in two modules".into());
    }
    let imports = |t: &Text| -> HashSet<String> {
        t.tree.children(0).filter(|c| t.tree.node(*c).kind == Kind::Import).map(|c| t.tree.name(c).to_owned()).collect()
    };
    let (a, b) = (imports(kept), imports(other));
    if !a.is_subset(&b) && !b.is_subset(&a) {
        return Err("the two files do not import the same".into());
    }
    for t in [kept, other] {
        let hidden = t.tree.children(0).filter(|c| t.tree.node(*c).is(flag::PRIVATE)).flat_map(|c| {
            let targets = t.tree.with_role(c, Role::Target).map(|n| t.tree.name(n));
            targets.chain([t.tree.name(c)]).collect::<Vec<_>>()
        });
        if let Some(name) = hidden.into_iter().find(|n| names.contains(*n) && !(BUILTIN.contains(n) && project.class(*n).is_none())) {
            return Err(format!("`{name}` is private in one of the files"));
        }
    }
    Ok(())
}

/// May the other file call a function of the top level, or a method of the same type?
pub fn visible(project: &Project, kept: &Func, other: &Func) -> Result<(), String> {
    if !one_module(project, kept.text, other.text) {
        return Err("they are in two modules".into());
    }
    if kept.is(flag::PRIVATE) || kept.scope != 0 && says(kept.text, kept.scope, "private") {
        return Err("it is private in its file".into());
    }
    if chosen(kept.text) {
        return Err("it is only built for some systems".into());
    }
    Ok(())
}

/// `A.B` for what is written in `extension A.B`, or in `B` inside of `A`.
fn full_name(f: &Func) -> String {
    let tree = &f.text.tree;
    let mut out: Vec<String> = Vec::new();
    let mut at = f.scope;
    while at != NONE {
        let n = tree.node(at);
        if n.kind == Kind::Class {
            let name = tree.name(at);
            let head = f.text.source[n.start as usize..n.end as usize].split('{').next().unwrap_or("");
            // The tree may only have the last of them.
            let dotted = head.split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '.')).find(|w| w.rsplit('.').next() == name.rsplit('.').next());
            out.push(dotted.unwrap_or(name).to_owned());
        }
        at = f.text.parents[at as usize];
    }
    out.reverse();
    out.join(".")
}

/// Two parts of one type: the declaration and its extensions.
pub fn one_type(project: &Project, kept: &Func, other: &Func) -> bool {
    if kept.owner != other.owner || kept.owner.is_empty() {
        return false;
    }
    if kept.text.path == other.text.path && kept.scope == other.scope {
        return true;
    }
    // `A.Iterator` and `B.Iterator`: `self.next()` would call itself.
    if full_name(kept) != full_name(other) {
        return false;
    }
    // Two functions may each declare a class of this name.
    let local = |f: &Func| {
        let mut at = f.text.parents[f.scope as usize];
        while at != NONE && f.text.tree.node(at).kind != Kind::Function {
            at = f.text.parents[at as usize];
        }
        at != NONE
    };
    if local(kept) || local(other) {
        return false;
    }
    // `extension A where T: B`: only some of them have it.
    let plain = |f: &Func| {
        let tree = &f.text.tree;
        let start = tree.node(f.scope).start as usize;
        let head = f.text.source[start..].split('{').next().unwrap_or("");
        // `extension A<Int>`
        let some = tree.node(f.scope).op == Op::Impl && head.split(':').next().is_some_and(|h| h.contains('<'));
        tree.node(f.scope).op != Op::Interface && !some && !words(head).any(|w| w == "where")
    };
    let known = project.class(&kept.owner).is_none_or(|(_, c)| c.op != Op::Interface);
    let near = kept.text.path == other.text.path || visible(project, kept, other).is_ok();
    plain(kept) && known && near
}

/// `Kept.f(…)`, written in another type.
pub fn from_another_type(project: &Project, kept: &Func, other: &Func) -> bool {
    let tree = &kept.text.tree;
    let private = kept.is(flag::PRIVATE) && kept.text.path != other.text.path || says(kept.text, kept.node, "private");
    // `Self` and its own names are other things there.
    let mut names = crate::project::free(kept.text, &[kept.node], &crate::view::bound(kept.text, &[kept.node]));
    names.remove(&kept.name);
    let own = |n: &String| n == "Self" || project.defines(&kept.owner, n) || project.defines(&other.owner, n)
        || [&kept.owner, &other.owner].iter().any(|o| project.class(o).is_none_or(|(_, c)| c.fields.iter().any(|(f, _)| **f == **n)));
    let plain = tree.with_role(kept.scope, Role::TypeParam).next().is_none() && tree.node(kept.scope).op != Op::Interface;
    let near = kept.text.path == other.text.path || visible(project, kept, other).is_ok();
    plain && near && !private && !kept.owner.contains('.') && !names.iter().any(own) && kept.text.parents[kept.scope as usize] == 0
}

/// Marks that must be on both, or on the one that is kept only.
pub fn same_marks(kept: &Func, other: &Func) -> Result<(), String> {
    let of = |f: &Func| -> HashSet<String> {
        let tree = &f.text.tree;
        tree.with_role(f.node, Role::Decorator).map(|d| f.slice(d).to_owned()).filter(|d| !d.contains("discardableResult")).collect()
    };
    match of(kept).symmetric_difference(&of(other)).min() {
        Some(mark) => Err(format!("only one says `{mark}`")),
        None => Ok(()),
    }
}

/// `#function`, `#line`: another value in another function.
pub fn placed(code: &str) -> Result<(), String> {
    match ["#function", "#line", "#column", "#file", "#dsohandle"].iter().find(|w| code.contains(**w)) {
        Some(w) => Err(format!("`{w}` says where it is written")),
        None => Ok(()),
    }
}

/// `expectSnapshot(actual: a)`, whose last parameter is `= #function`: the name of its file.
pub fn asked(project: &Project, text: &Text, nodes: impl Iterator<Item = NodeId>) -> Result<(), String> {
    let tree = &text.tree;
    let asks = |path: &str, f: NodeId| project.text(path).as_ref().as_ref().is_some_and(|t| head(t, f).contains("#function"));
    for id in nodes.filter(|n| tree.node(*n).kind == Kind::Call) {
        let name = tree.child(id, Role::Callee).map_or("", |c| tree.name(c));
        if name.contains("Snapshot") || project.named(name).any(|(u, f)| u.lang == tree.lang && asks(&u.path, f.node)) {
            return Err(format!("`{name}` looks at who calls it"));
        }
    }
    Ok(())
}

/// Is it bound by `if let`, `guard let`? It is no longer an optional.
pub fn unwrapped(text: &Text, id: NodeId) -> bool {
    let tree = &text.tree;
    let mut at = id;
    while at != NONE && tree.node(at).role != Role::Cond && !matches!(tree.node(at).kind, Kind::Block | Kind::Function) {
        at = text.parents[at as usize];
    }
    at != NONE && tree.node(at).role == Role::Cond
}

/// The types of the project and of the language that no head may name alone.
const OPEN: &[&str] = &[
    "Array", "Set", "Dictionary", "Optional", "Range", "ClosedRange", "Result", "ContiguousArray", "ArraySlice", "Slice", "Task", "KeyPath", "WritableKeyPath", "ReferenceWritableKeyPath",
    "UnsafePointer", "UnsafeMutablePointer", "UnsafeBufferPointer", "UnsafeMutableBufferPointer", "Unmanaged", "Binding", "State", "Published", "AnyPublisher", "PassthroughSubject", "CurrentValueSubject",
    "AsyncStream", "AsyncThrowingStream", "CheckedContinuation", "UnsafeContinuation", "KeyValuePairs", "CollectionOfOne", "Measurement", "FetchRequest", "NSFetchRequest",
];

/// `let heap: Heap = [1]`: what is written says less than the type.
pub fn vague(project: &Project, own: &str, ty: &str) -> bool {
    let mut from = 0;
    words(ty).any(|w| {
        let at = from + ty[from..].find(w).unwrap_or(0);
        from = at + w.len();
        let generic = || project.generic(w).unwrap_or_else(|| OPEN.contains(&w));
        !ty[from..].trim_start().starts_with('<') && w != own && generic()
    })
}

/// A view on what another value holds: only `@_lifetime` lets a function give one.
pub fn lent(ty: &str) -> bool {
    words(ty).any(|w| matches!(w, "Span" | "RawSpan" | "MutableSpan" | "MutableRawSpan" | "OutputSpan" | "OutputRawSpan" | "UTF8Span"))
}

/// A function that the new one may keep: `@escaping`, unless one of those that are given
/// may not be kept, and then none is.
pub fn kept(project: &Project, runs: &[(&Text, &[NodeId], String)], ty: &str) -> bool {
    let alias = || project.class(ty.trim_start_matches("@Sendable ")).filter(|(_, c)| c.op == Op::Alias).is_some_and(|(u, c)| {
        project.text(&u.path).as_ref().as_ref().is_some_and(|t| slice(t, c.node).contains("->"))
    });
    let optional = ty.ends_with('?');
    if optional || ty.contains("@escaping") || !(ty.contains("->") && !ty.starts_with('[') || alias()) {
        return false;
    }
    runs.iter().all(|(text, functions, name)| {
        let tree = &text.tree;
        let given = functions.iter().find_map(|f| tree.with_role(*f, Role::Param).find(|p| tree.name(*p) == name));
        given.is_none_or(|p| slice(text, p).contains("@escaping"))
    })
}

/// Does a type written in the head of a new function only have this name in
/// another type? `Element` is what a generic one calls its own.
pub fn hidden<'t>(project: &Project, text: &Text, class: Option<NodeId>, types: impl Iterator<Item = &'t String>) -> bool {
    let own = class.map_or("", |c| text.tree.name(c));
    let inside = |w: &str| class.is_some_and(|c| text.tree.subtree(c).any(|k| k != c && text.tree.node(k).kind == Kind::Class && text.tree.name(k).rsplit('.').next() == Some(w)));
    let generic = |w: &str| matches!(w, "Element" | "Key" | "Value" | "Index" | "Output" | "Failure" | "Input" | "Content" | "Body" | "Self" | "Wrapped" | "SubSequence" | "Iterator");
    types.into_iter().any(|t| {
        let mut from = 0;
        words(t).any(|w| {
            let at = from + t[from..].find(w).unwrap_or(0);
            from = at + w.len();
            let after_dot = t[..at].ends_with('.');
            let bare = !after_dot && w.starts_with(char::is_uppercase) && w != own;
            bare && (project.nested(w) && !inside(w) || class.is_none() && generic(w) && project.class(w).is_none())
        })
    })
}

/// Does an error leave the run? `try? f()` and `do { try f() } catch …` keep theirs,
/// and `XCTAssertEqual(try f(), 1)` what it computes itself.
pub fn throws(r: &Run, function: NodeId) -> bool {
    let tree = &r.text.tree;
    let (start, end) = r.span();
    // Nothing may leave a function that does not say it.
    let mut at = r.text.parents[r.nodes[0] as usize];
    let mut caught = false;
    while at != NONE && at != function {
        caught |= tree.node(at).kind == Kind::Try && tree.with_role(at, Role::Catch).next().is_some();
        at = r.text.parents[at as usize];
    }
    let plain = !tree.node(function).is(flag::LAMBDA) && !tree.node(function).is(flag::ACCESSOR);
    if plain && !caught && !says(r.text, function, "throws") && !says(r.text, function, "rethrows") {
        return false;
    }
    let computes = |id: NodeId| tree.child(id, Role::Callee).is_some_and(|c| tree.name(c).starts_with("XCTAssert"));
    // `catch let e as A` leaves the others.
    let all = |id: NodeId| tree.with_role(id, Role::Catch).any(|c| tree.child(c, Role::Type).is_none() && !slice(r.text, c).split('{').next().is_some_and(|h| words(h).any(|w| w == "where")));
    // In a `do` of the run, in a function it declares.
    let kept = |at: usize| r.all().any(|id| {
        let n = tree.node(id);
        let body = match n.kind {
            Kind::Try if all(id) => tree.child(id, Role::Body),
            Kind::Function => Some(id),
            Kind::Call if computes(id) => Some(id),
            Kind::Literal if n.op == Op::Str => Some(id),
            _ => None,
        };
        body.is_some_and(|b| (tree.node(b).start as usize..tree.node(b).end as usize).contains(&at))
    });
    let source = &r.text.source;
    let word = |w: &'static str| source[start..end].match_indices(w).map(move |(i, _)| start + i).filter(move |at| {
        let around = [source[..*at].chars().next_back(), source[at + w.len()..].chars().next()];
        !around.iter().flatten().any(|c| c.is_alphanumeric() || matches!(c, '_' | '?' | '!' | '.'))
    });
    let commented = |at: usize| source[..at].rsplit('\n').next().is_some_and(|l| l.contains("//"));
    let out = word("try").chain(word("throw")).any(|at| !kept(at) && !commented(at));
    out
}

/// Views gathered by the braces around them, a closure that may have lost its
/// object, a type that is not finished: a function cannot take these statements.
pub fn movable(project: &Project, r: &Run, functions: &[NodeId], class: Option<NodeId>) -> Result<(), String> {
    let (text, tree) = (r.text, &r.text.tree);
    let outer = functions[functions.len() - 1];
    let (start, end) = r.span();
    placed(&text.source[start..end])?;
    asked(project, text, r.all())?;
    // What follows is only built for the versions that pass there.
    let opens = |n: NodeId| slice(text, n).split('{').next().is_some_and(|h| h.contains("#available") || h.contains("#unavailable"));
    if !r.whole && r.nodes.iter().any(|n| tree.node(*n).kind == Kind::If && opens(*n)) {
        return Err("only some versions of the system come to what follows".into());
    }
    // `#if os(Linux)`, `let host = "a"`: the tree does not say what is declared.
    if !r.whole && text.source[start..end].lines().any(|l| l.trim_start().starts_with("#if")) {
        return Err("it is only built for some systems".into());
    }
    // Called there, the function would make the closure keep its object.
    let closure = functions.iter().find(|f| tree.node(**f).is(flag::LAMBDA)).filter(|_| class.is_some_and(|c| project.class(tree.name(c)).is_none_or(|(_, d)| !d.value)));
    // `Void.self` is no object.
    if closure.is_some_and(|f| !words(&slice(text, *f).replace(".self", "")).any(|w| w == "self")) {
        return Err("a closure would keep its object".into());
    }
    if !r.whole && text.source[start..end].contains("async let ") {
        return Err("it goes on beside what follows".into());
    }
    // `guard … else { throw a }`: a call is no way out for the compiler.
    if !r.whole && r.nodes.last().is_some_and(|n| tree.node(*n).kind == Kind::Throw) {
        return Err("nothing comes back from it".into());
    }
    // `if let message {` reads a variable that the tree does not show.
    let short = r.all().filter(|n| tree.node(*n).kind == Kind::Let && tree.child(*n, Role::Value).is_none() && unwrapped(text, *n)).filter_map(|n| tree.child(n, Role::Target));
    for t in short {
        let own = r.all().take_while(|n| *n < t).any(|n| tree.node(n).role == Role::Target && tree.name(n) == tree.name(t));
        if !own {
            return Err(format!("it tests `{}` in one word", tree.name(t)));
        }
    }
    // What is before the function, as the `#if` around it, goes with it.
    if functions.iter().any(|f| tree.node(*f).start as usize > start) {
        return Err("it starts before the function".into());
    }
    for f in functions {
        let head = head(text, *f);
        let before = &text.source[text.source[..tree.node(*f).start as usize].trim_end().rfind('\n').map_or(0, |i| i + 1)..tree.node(*f).start as usize];
        if words(head).any(|w| w == "some") || [head, before].iter().any(|t| t.contains("Builder")) {
            return Err("the braces around it gather what each statement gives".into());
        }
        if words(head).any(|w| matches!(w, "nonisolated" | "rethrows")) || head.contains("throws(") || [head, before].iter().any(|t| t.contains("@available") || t.contains("@backDeployed")) {
            return Err("what is written before it changes what it means".into());
        }
        let lambda = tree.node(*f).is(flag::LAMBDA);
        // A value worked out starts where its braces do.
        let opened = text.source.get(tree.node(*f).start as usize..start).unwrap_or("");
        if opened.contains("#available") || opened.contains("#unavailable") {
            return Err("only some versions of the system come to it".into());
        }
        if lambda && (opened.contains("weak self") || opened.contains("unowned self")) {
            return Err("its object may be gone".into());
        }
    }
    // A closure given to a view: `VStack { Text("a"); Text("b") }`.
    let view = |id: NodeId| tree.node(id).kind == Kind::Call && tree.child(id, Role::Callee).is_some_and(|c| tree.name(c).starts_with(char::is_uppercase));
    // Made and given to nobody: `XCTFail()` is no type.
    let made = |id: NodeId| view(id) && tree.child(id, Role::Callee).is_some_and(|c| tree.node(c).kind == Kind::Name && tree.name(c).chars().nth(1).is_none_or(char::is_lowercase));
    // `p { "1" }`, whose value nobody takes: the text is what the page holds.
    let page = |id: NodeId| tree.node(id).kind == Kind::Call && tree.with_role(id, Role::Arg).any(|a| {
        let inside = tree.child(a, Role::Body).filter(|_| tree.node(a).is(flag::LAMBDA)).map(|b| tree.children(b).collect::<Vec<_>>());
        inside.is_some_and(|i| {
            let text = i.first().map(|n| if tree.node(*n).kind == Kind::Return { tree.child(*n, Role::Value).unwrap_or(*n) } else { *n });
            i.len() == 1 && text.is_some_and(|t| tree.node(t).kind == Kind::Literal && tree.node(t).op == Op::Str)
        })
    });
    // What is alone in a closure is what the closure gives.
    let dropped = |id: NodeId| {
        let block = text.parents[id as usize];
        block != NONE && tree.node(block).kind == Kind::Block && (tree.children(block).count() > 1 || tree.node(text.parents[block as usize]).kind != Kind::Function)
    };
    let gathered = r.nodes.iter().all(|n| view(*n)) || r.nodes.iter().any(|n| made(*n)) || r.all().any(|n| (made(n) || page(n)) && dropped(n));
    if (!r.whole || tree.node(functions[0]).is(flag::LAMBDA)) && gathered {
        return Err("the braces around it gather what each statement gives".into());
    }
    if tree.node(outer).is(flag::CONSTRUCTOR) {
        let ready = ["super.init(", "self.init("].iter().any(|c| text.source.get(tree.node(outer).start as usize..start).is_some_and(|s| s.contains(c)));
        if !ready {
            return Err("its object is not finished yet".into());
        }
    }
    let written = || r.all().any(|n| tree.node(n).role == Role::Target && tree.node(text.parents[n as usize]).kind != Kind::Let);
    if tree.node(outer).is(flag::ACCESSOR) && class.is_some_and(|c| !says(text, c, "class")) && written() {
        return Err("a value cannot change itself from there".into());
    }
    if r.nodes.iter().any(|n| tree.node(*n).start as usize > start && text.source[start..tree.node(*n).start as usize].lines().any(|l| l.trim_start().starts_with("#"))) {
        return Err("a part of it is only built sometimes".into());
    }
    Ok(())
}

/// Declared with `var` around the run and used through its methods: given to a
/// function, a copy of it would change, or nothing could.
pub fn copied(r: &Run, functions: &[NodeId], name: &str) -> bool {
    let tree = &r.text.tree;
    if !variable(r.text, functions, name) {
        return false;
    }
    r.all().filter(|n| tree.node(*n).kind == Kind::Name && tree.name(*n) == name).any(|id| changes(r.text, id))
}

/// `x.append(1)`, `x.size = 1`, `&x`: may what is written there change `x`?
pub fn changes(text: &Text, id: NodeId) -> bool {
    let tree = &text.tree;
    let mut at = id;
    loop {
        let up = text.parents[at as usize];
        if up == NONE {
            return false;
        }
        match tree.node(up).kind {
            Kind::Member | Kind::Index if tree.node(at).role == Role::Object => at = up,
            Kind::Call => return at != id && tree.node(at).role == Role::Callee,
            Kind::Unary => return matches!(tree.node(up).op, Op::Ref | Op::RefMut),
            _ => return tree.node(at).role == Role::Target,
        }
    }
}

/// `table[key] = …`: a parameter is not to be filled.
pub fn filled(text: &Text, id: NodeId) -> bool {
    let tree = &text.tree;
    let (mut at, mut keyed) = (id, false);
    while text.parents[at as usize] != NONE && tree.node(at).role == Role::Object && matches!(tree.node(text.parents[at as usize]).kind, Kind::Member | Kind::Index) {
        at = text.parents[at as usize];
        keyed |= tree.node(at).kind == Kind::Index;
    }
    keyed && tree.node(at).role == Role::Target
}

/// After the run something sets it, or calls what may change it.
pub fn may_change(r: &Run, function: NodeId, name: &str) -> bool {
    let tree = &r.text.tree;
    let to = r.range().1;
    (to..function + tree.node(function).size).filter(|n| tree.node(*n).kind == Kind::Name && tree.name(*n) == name).any(|id| {
        let above = tree.node(r.text.parents[id as usize]);
        tree.node(id).role != Role::Arg && tree.node(id).role != Role::Value || matches!(above.op, Op::Ref | Op::RefMut)
    })
}

/// `var x`, `for var x`, `inout x`.
pub fn variable(text: &Text, functions: &[NodeId], name: &str) -> bool {
    let tree = &text.tree;
    functions.iter().flat_map(|f| tree.subtree(*f)).any(|id| {
        let n = tree.node(id);
        match n.kind {
            Kind::Param => tree.name(id) == name && words(slice(text, id)).any(|w| w == "inout"),
            Kind::Let | Kind::Loop => {
                let own = tree.with_role(id, Role::Target).any(|t| crate::view::names(text, t).iter().any(|k| tree.name(*k) == name));
                let end = tree.child(id, Role::Value).or(tree.child(id, Role::Iter)).map_or(n.end, |v| tree.node(v).start).max(n.start);
                let line = text.source[..n.start as usize].rfind('\n').map_or(0, |i| i + 1);
                own && [&text.source[n.start as usize..end as usize], &text.source[line..n.start as usize]].iter().any(|t| words(t).any(|w| w == "var"))
            }
            _ => false,
        }
    })
}

/// A text is not always a `String`: `Text("a")` is translated, `URL("a")` is
/// checked, a number may be a `CGFloat`, `true` whatever is written with it. Only what the project declares says it.
pub fn literal(project: &Project, text: &Text, id: NodeId, usual: Option<&str>) -> Option<String> {
    let tree = &text.tree;
    let mut above = text.parents[id as usize];
    let arg = if above != NONE && tree.node(above).kind == Kind::NamedArg { above } else { id };
    let label = if arg == id { "_" } else { tree.name(arg) };
    above = text.parents[arg as usize];
    let usual = usual.map(str::to_owned);
    match tree.node(above).kind {
        Kind::Let if tree.child(above, Role::Type).is_none() => usual,
        Kind::Call if tree.node(arg).role == Role::Arg => {
            let callee = tree.name(tree.child(above, Role::Callee)?);
            let args: Vec<NodeId> = tree.with_role(above, Role::Arg).collect();
            let nth = args.iter().position(|a| *a == arg)?;
            // `XCTAssertEqual(settings["a"], "b")`: a text, or what is written like one.
            if matches!(callee, "XCTAssertEqual" | "XCTAssertNotEqual") && nth < 2 && args.len() > 1 {
                let mut functions = Vec::new();
                let mut at = above;
                while at != NONE {
                    if tree.node(at).kind == Kind::Function {
                        functions.push(at);
                    }
                    at = text.parents[at as usize];
                }
                let other = project.value(text, &functions, args[1 - nth], 6)?;
                return usual.filter(|t| t == other.trim_end_matches('?'));
            }
            if callee.starts_with("XCTAssert") && tree.node(id).op == Op::Str || matches!(callee, "print" | "fatalError" | "debugPrint") {
                return usual;
            }
            let mut found: Option<String> = None;
            for (unit, f) in project.named(callee).filter(|(u, _)| u.lang == tree.lang) {
                let there = project.text(&unit.path);
                let there = there.as_ref().as_ref()?;
                let own = |p: NodeId| there.tree.child(p, Role::Key).map_or(there.tree.name(p), |k| there.tree.name(k));
                let mut params = there.tree.with_role(f.node, Role::Param).filter(|p| own(*p) == label);
                let Some(param) = params.next().filter(|_| label != "_" || params.next().is_none()) else { continue };
                let ty = there.tree.name(there.tree.child(param, Role::Type)?).trim_end_matches('?').to_owned();
                if found.as_ref().is_some_and(|f| *f != ty) {
                    return None;
                }
                found = Some(ty);
            }
            found.filter(|t| usual.as_deref() == Some(t) || matches!(&**t, "Int64" | "Int32" | "UInt" | "UInt8" | "UInt32" | "UInt64" | "Float" | "CGFloat" | "TimeInterval" | "Double"))
        }
        _ => None,
    }
}
