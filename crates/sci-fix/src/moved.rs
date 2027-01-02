//! What lines lose, or begin to share, once they leave the function they were
//! written in: a check that ended the test, the name that an exception says, a
//! mark of the compiler, the line that a failure names.
use crate::extract::{defined, shouted, spread, Run};
use crate::project::{words, Project};
use crate::view::{line_start, names, slice};
use sci_uast::{Kind, Lang, NodeId, Op, Role, NONE};
use std::collections::{BTreeSet, HashSet};

/// `int a = f(), b = 0;` starts in the middle when only `b` is the same: `a` would go with it.
pub fn split(r: &Run) -> bool {
    let (tree, source) = (&r.text.tree, &r.text.source);
    let up = r.text.parents[r.nodes[0] as usize];
    if up == NONE || tree.node(up).kind != Kind::Block {
        return false;
    }
    let all: Vec<NodeId> = tree.children(up).collect();
    let joined = |a: NodeId, b: NodeId| {
        let (end, start) = (tree.node(a).end as usize, tree.node(b).start as usize);
        tree.node(a).kind == Kind::Let && tree.node(b).kind == Kind::Let && (end > start || source[end..start].trim() == ",")
    };
    let at = |n: NodeId| all.iter().position(|c| *c == n);
    let first = at(r.nodes[0]).is_some_and(|i| i > 0 && joined(all[i - 1], all[i]));
    first || at(r.nodes[r.nodes.len() - 1]).is_some_and(|i| i + 1 < all.len() && joined(all[i], all[i + 1]))
}

/// What every use of this macro of the project does where it is written: a `static` of its own, the line it names.
/// The line is a doubt, not a refusal: the places would tell one line between them.
pub fn placed(project: &Project, name: &str) -> Result<Option<String>, String> {
    let mut said = HashSet::new();
    spread(project, name, &mut said);
    if said.contains("static") {
        return Err(format!("the macro {name} keeps a value of its own at each place"));
    }
    if said.contains("__LINE__") || said.contains("__FILE__") {
        return Ok(Some(format!("the macro {name} says the line it is written on")));
    }
    Ok(None)
}

/// A check that ends the test only ends the function it is written in.
/// By name: the definition is usually in a header nobody here reads.
pub fn fatal(r: &Run) -> Option<String> {
    let tree = &r.text.tree;
    if tree.lang != Lang::Cpp || r.whole {
        return None;
    }
    let ends = |w: &str| w.starts_with("ASSERT_") || w.starts_with("GTEST_SKIP") || matches!(w, "FAIL" | "GTEST_FAIL");
    r.all().map(|n| tree.name(n)).find(|w| ends(w)).map(str::to_owned)
}

/// A variable declared by the run that a macro names after it: no word of the code says so.
pub fn wanted_by_macro(project: &Project, r: &Run, function: NodeId, given: &[String]) -> Option<(String, String)> {
    let tree = &r.text.tree;
    if !matches!(tree.lang, Lang::C | Lang::Cpp) || r.whole {
        return None;
    }
    let own: HashSet<&str> = r.nodes.iter().filter(|n| tree.node(**n).kind == Kind::Let).flat_map(|n| tree.with_role(*n, Role::Target))
        .flat_map(|t| names(r.text, t)).map(|n| tree.name(n)).filter(|n| !given.iter().any(|g| g == n)).collect();
    let mut done = HashSet::new();
    let calls = (r.range().1..function + tree.node(function).size).filter(|n| tree.node(*n).kind == Kind::Call).filter_map(|n| tree.child(n, Role::Callee)).map(|c| tree.name(c));
    calls.filter(|m| done.insert(*m)).find_map(|m| {
        let said: HashSet<String> = defined(project, m).iter().flat_map(|b| words(free_part(b)).map(str::to_owned).collect::<Vec<_>>()).collect();
        own.iter().filter(|n| said.contains(**n)).min().map(|n| (m.to_owned(), (*n).to_owned()))
    })
}

/// What a macro is replaced by, without its parameters where it has some.
pub fn free_part(body: &str) -> &str {
    body.strip_prefix('(').and_then(|b| b.split_once(')')).map_or(body, |b| b.1)
}

/// `__device__ int f()`, `FORCE_INLINE int f()`, `[[gnu::hot]] int f()`: what the
/// compiler is told of a function of C++, other than how it is called or shared.
pub fn marks(r: &Run, function: NodeId) -> BTreeSet<String> {
    let (tree, source) = (&r.text.tree, &r.text.source);
    if !matches!(tree.lang, Lang::C | Lang::Cpp) {
        return BTreeSet::new();
    }
    let n = tree.node(function);
    let mut from = line_start(source, n.start as usize);
    // `HD_INLINE` alone on the line above.
    while from > 0 {
        let above = line_start(source, from - 1);
        let line = source[above..from].trim();
        if line.is_empty() || line.ends_with([';', '}', '{', ':', '>', ',', ')', '/']) || line.starts_with(['#', '/', '*']) { break; }
        from = above;
    }
    let body = tree.child(function, Role::Body).map_or(n.end, |b| tree.node(b).start) as usize;
    let head = &source[from..body.max(from)];
    let name = tree.name(function).rsplit(':').next().unwrap_or("");
    // A test is a macro with a body, its head says nothing else.
    let Some(end) = head.match_indices(name).find(|(i, _)| !name.is_empty() && head[i + name.len()..].trim_start().starts_with('(')).map(|(i, _)| i) else { return BTreeSet::new() };
    let mut out = BTreeSet::new();
    let mut depth = 0;
    let plain: String = head[..end].chars().filter(|c| {
        depth += i32::from(*c == '<') - i32::from(*c == '>');
        depth == 0
    }).collect();
    if plain.contains("[[") && !plain.contains("[[nodiscard") && !plain.contains("[[maybe_unused") {
        out.insert("[[".to_owned());
    }
    // How it is called and who sees it are not for who it calls.
    let outer = |w: &str| ["API", "CALL", "CALLBACK", "EXPORT", "EXPORTS", "DLL", "EXTERN", "EXTERN_C"].iter().any(|e| w.ends_with(e)) || matches!(w, "STDMETHODCALLTYPE" | "__cdecl" | "__stdcall" | "__fastcall" | "__declspec" | "__init" | "__exit" | "__extension__" | "__restrict");
    // `CJSON_PUBLIC(int) f()` holds the type.
    let holds = |w: &str| plain.split_once(w).is_some_and(|p| p.1.trim_start().starts_with('('));
    let said: Vec<&str> = words(&plain).filter(|w| !outer(w)).collect();
    for (i, w) in said.iter().enumerate() {
        // The last one is the type: `HRESULT`.
        let told = shouted(w) && i + 1 < said.len() && !holds(w) || w.starts_with("__") && !w.contains(|c: char| c.is_ascii_digit()) || matches!(*w, "constexpr" | "consteval");
        if told { out.insert((*w).to_owned()); }
    }
    out
}

/// C#: a parameter that an exception names, `nameof(email)`, `ThrowIfNull(email)`: each place has to call it that.
pub fn named_by_exception<'a>(r: &Run<'a>) -> Vec<&'a str> {
    let text = r.text;
    let tree = &text.tree;
    if tree.lang != Lang::CSharp {
        return Vec::new();
    }
    let calls = r.all().filter(|n| tree.node(*n).kind == Kind::Call);
    calls.filter_map(|c| {
        let callee = tree.name(tree.child(c, Role::Callee)?);
        let arg = tree.child(c, Role::Arg)?;
        let root = || tree.subtree(arg).find(|n| tree.node(*n).kind == Kind::Name);
        let plain = tree.node(arg).kind == Kind::Name;
        match callee {
            "nameof" if plain => Some(tree.name(arg)),
            // The compiler writes there what it is given.
            c if c.starts_with("ThrowIf") => root().map(|n| tree.name(n)),
            _ => None,
        }
    }).collect()
}

/// Go: `t.Helper()` among the statements of the run, with what it is called on.
pub fn helper_of<'a>(r: &Run<'a>) -> Option<&'a str> {
    let text = r.text;
    (text.tree.lang == Lang::Go).then(|| r.nodes.iter().map(|n| slice(text, *n).trim().trim_end_matches(';').trim()).find(|s| s.strip_suffix(".Helper()").is_some_and(|t| words(t).next() == Some(t))))?
}

/// Go: the test that the function is given, `t *testing.T`.
pub fn test_of(params: &[String]) -> Option<&str> {
    params.iter().find_map(|p| {
        let (name, ty) = p.split_once(' ')?;
        matches!(ty.trim(), "*testing.T" | "*testing.B" | "*testing.F" | "testing.T" | "testing.B" | "testing.F" | "testing.TB").then_some(name)
    })
}

/// Does the macro `name` of the project keep a value of its own where it is written?
pub fn macro_holds_static(project: &Project, name: &str) -> bool {
    let mut said = HashSet::new();
    spread(project, name, &mut said);
    said.contains("static")
}

/// Rust: does the function of this name, as the project declares it, take what lives for ever?
pub fn static_bound(project: &Project, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let pat = format!("fn {name}");
    let after = |source: &str, at: usize| source[at + pat.len()..].chars().next().is_some_and(|c| !(c.is_alphanumeric() || c == '_'));
    project.holding(name).any(|path| {
        project.beside(path).is_some_and(|source| {
            source.match_indices(&pat).any(|(at, _)| {
                after(&source, at) && {
                    let rest = &source[at..];
                    let end = rest.find('{').map_or(rest.len(), |i| i).min(rest.find(';').map_or(rest.len(), |i| i));
                    rest[..end].contains("'static")
                }
            })
        })
    })
}

/// Go: is the error always nothing after the run, that ends the test when it is not?
pub fn ended(r: &Run, name: &str) -> bool {
    let tree = &r.text.tree;
    let is = |n: NodeId| tree.node(n).kind == Kind::Name && tree.name(n) == name;
    let set = |n: NodeId| matches!(tree.node(n).kind, Kind::Let | Kind::Assign) && tree.with_role(n, Role::Target).flat_map(|t| names(r.text, t)).any(is);
    let all: Vec<NodeId> = r.all().filter(|n| set(*n)).collect();
    let last = |f: &str| f.starts_with("Fatal") || f == "FailNow";
    let stops = |n: NodeId| {
        let node = tree.node(n);
        if node.kind == Kind::Call {
            // `require.NoError(t, err)`
            let first = tree.with_role(n, Role::Arg).nth(1).is_some_and(is);
            return first && slice(r.text, n).starts_with("require.NoError(");
        }
        let asked = tree.child(n, Role::Cond).is_some_and(|c| slice(r.text, c).split_whitespace().collect::<String>() == format!("{name}!=nil"));
        node.kind == Kind::If && asked && tree.child(n, Role::Then).is_some_and(|t| {
            let end = if tree.node(t).kind == Kind::Block { tree.children(t).last() } else { Some(t) };
            end.filter(|e| tree.node(*e).kind == Kind::Call).and_then(|e| tree.child(e, Role::Callee)).is_some_and(|c| last(tree.name(c)))
        })
    };
    !all.is_empty() && all.iter().all(|s| r.nodes.iter().position(|n| n == s).and_then(|i| r.nodes.get(i + 1)).is_some_and(|next| stops(*next)))
}

/// Go: may the run keep the error for itself? After it the name is only found where it is declared
/// again, by `:=` or, once the `=` at this place says so, by `err = f()`.
pub fn renewed(r: &Run, name: &str) -> Option<Option<usize>> {
    let (tree, source) = (&r.text.tree, &r.text.source);
    let has = |n: NodeId| tree.subtree(n).any(|n| tree.node(n).kind == Kind::Name && tree.name(n) == name);
    let sets = |n: NodeId| matches!(tree.node(n).kind, Kind::Let | Kind::Assign) && tree.node(n).op == Op::None
        && tree.with_role(n, Role::Target).flat_map(|t| names(r.text, t)).any(|t| tree.name(t) == name) && !tree.with_role(n, Role::Value).any(has);
    let declares = |n: NodeId| tree.node(n).kind == Kind::Let && sets(n);
    let block = r.text.parents[r.nodes[0] as usize];
    for s in tree.children(block).filter(|s| *s >= r.range().1 && has(*s)) {
        if declares(s) {
            return Some(None);
        }
        if sets(s) {
            // `n, err = f()`: with `:=`, a new `n` too.
            let start = tree.node(s).start as usize;
            return source[start..].strip_prefix(name).filter(|rest| rest.trim_start().starts_with('=')).and_then(|rest| rest.find('=')).map(|at| Some(start + name.len() + at));
        }
        // `if err := f(); err != nil { … }` has its own.
        if !matches!(tree.node(s).kind, Kind::If | Kind::Loop) || !tree.children(s).next().is_some_and(declares) {
            return None;
        }
    }
    Some(None)
}

/// Rust and C: a `static` of the code, filled by the first call with what is read at `place`.
pub fn lasting(text: &sci_engine::pair::Text, place: NodeId) -> bool {
    let tree = &text.tree;
    if !matches!(tree.lang, Lang::Rust | Lang::C | Lang::Cpp) || !text.source.contains("static") {
        return false;
    }
    let node = |n: NodeId| tree.node(n);
    let whole = |n: NodeId| node(n).kind == Kind::Function && !node(n).is(sci_uast::flag::LAMBDA);
    let mut around: Vec<NodeId> = Vec::new();
    let mut at = place;
    while at != NONE && !whole(at) {
        around.push(at);
        at = text.parents[at as usize];
    }
    if at == NONE {
        return false;
    }
    let head = |n: NodeId| &text.source[line_start(&text.source, node(n).start as usize)..node(n).end as usize];
    let statics: Vec<(NodeId, &str)> = tree.subtree(at).filter(|n| node(*n).kind == Kind::Let).map(|n| (n, head(n).split('=').next().unwrap_or(""))).filter(|(_, h)| words(h).any(|w| w == "static")).collect();
    let inside = |n: NodeId| tree.subtree(n).contains(&place);
    if statics.iter().any(|(n, _)| inside(*n)) {
        return true;
    }
    let macros = |n: &NodeId| node(*n).kind == Kind::Call && tree.child(*n, Role::Callee).is_some_and(|c| matches!(tree.name(c).trim_end_matches('!'), "lazy_static" | "thread_local"));
    if around.iter().any(macros) {
        return true;
    }
    // `let make = || …; MEDIA.get_or_init(make)`: filled by a closure bound to a variable.
    let traced: Vec<&str> = statics.iter().flat_map(|(n, said)| {
        let once = tree.lang == Lang::Rust && words(said).any(|w| w.starts_with("Once"));
        if !once {
            return Vec::new();
        }
        let own: Vec<&str> = tree.with_role(*n, Role::Target).flat_map(|t| names(text, t)).map(|x| tree.name(x)).collect();
        tree.subtree(at).filter(|id| node(*id).kind == Kind::Call).flat_map(|id| {
            let Some(callee) = tree.child(id, Role::Callee) else { return Vec::new() };
            let method = tree.name(callee).rsplit('.').next().unwrap_or("");
            let fills = ["get_or", "set", "init", "try_", "call_once"].iter().any(|w| method.starts_with(w))
                && tree.child(callee, Role::Object).is_some_and(|o| node(o).kind == Kind::Name && own.contains(&tree.name(o)));
            if !fills {
                return Vec::new();
            }
            tree.with_role(id, Role::Arg).flat_map(|a| tree.subtree(a)).filter(|x| node(*x).kind == Kind::Name).map(|x| tree.name(x)).collect::<Vec<_>>()
        }).collect::<Vec<_>>()
    }).collect();
    if !traced.is_empty() && around.iter().any(|a| matches!(node(*a).kind, Kind::Let | Kind::Assign) && tree.with_role(*a, Role::Target).flat_map(|t| names(text, t)).any(|t| traced.contains(&tree.name(t)))) {
        return true;
    }
    statics.iter().any(|(n, said)| {
        let once = tree.lang == Lang::Rust && words(said).any(|w| w.starts_with("Once"));
        let open = match tree.lang {
            Lang::Rust => words(said).any(|w| w == "mut" || ["Once", "Mutex", "RwLock", "Atomic", "Cell", "RefCell"].iter().any(|o| w.starts_with(o))),
            _ => said.contains('*') || !words(said).any(|w| matches!(w, "const" | "constexpr")),
        };
        let own: Vec<&str> = tree.with_role(*n, Role::Target).flat_map(|t| names(text, t)).map(|n| tree.name(n)).collect();
        let is = |n: NodeId| node(n).kind == Kind::Name && own.contains(&tree.name(n));
        open && around.iter().any(|a| match node(*a).kind {
            Kind::Assign => tree.with_role(*a, Role::Target).any(|t| tree.subtree(t).any(is)),
            Kind::Call => tree.child(*a, Role::Callee).is_some_and(|c| {
                if once {
                    return ["get_or", "set", "init", "try_", "call_once"].iter().any(|w| tree.name(c).rsplit('.').next().is_some_and(|m| m.starts_with(w))) && tree.child(c, Role::Object).is_some_and(is);
                }
                tree.subtree(c).any(is) || tree.lang != Lang::Rust && tree.with_role(*a, Role::Arg).any(|g| is(g) || node(g).op == Op::Ref && tree.subtree(g).any(is))
            }),
            _ => false,
        })
    })
}

/// The name of a `static` that these texts fill with different values, or of a macro of the
/// project that keeps one and is given different values: `static RE: OnceLock<…>`, filled by
/// `RE.get_or_init(|| …)`, `REAL("cuCtxDetach", …)`. The same values at every place are one value.
pub fn filled_differently(project: &Project, lang: Lang, slices: &[&str]) -> Option<String> {
    if !matches!(lang, Lang::Rust | Lang::C | Lang::Cpp) || slices.len() < 2 {
        return None;
    }
    let norm = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    // `(name, what fills it)` for each `static … = …;` in order.
    let statics = |s: &str| -> Vec<(String, String)> {
        let bytes = s.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < s.len() {
            if s[i..].starts_with("static") && (i == 0 || !word(bytes[i - 1]) && bytes[i - 1] != b'\'') && !word(*bytes.get(i + 6).unwrap_or(&b' ')) {
                if let Some(end) = s[i + 6..].find(';') {
                    let seg = &s[i + 6..i + 6 + end];
                    if let Some(eq) = seg.find('=') {
                        let head = &seg[..eq];
                        if !head.contains('(') && !head.contains('{') {
                            // `static RE: OnceLock<…>`, `static const char *const names[]`.
                            let name = if lang == Lang::Rust { words(head).find(|w| *w != "mut") } else { words(head.split('[').next().unwrap_or(head)).last() }.unwrap_or("static");
                            out.push((name.to_owned(), norm(&seg[eq + 1..])));
                            i += 6 + end + 1;
                            continue;
                        }
                    }
                }
            }
            i += s[i..].chars().next().map_or(1, char::len_utf8);
        }
        out
    };
    let args_of = |s: &str, needle: &str| -> Vec<String> {
        let mut out = Vec::new();
        for (at, _) in s.match_indices(needle) {
            let mut rest = s[at + needle.len()..].trim_start();
            if let Some(stripped) = rest.strip_prefix('(') {
                rest = stripped;
            } else {
                continue;
            }
            let (mut depth, mut end) = (1i32, rest.len());
            for (j, c) in rest.char_indices() {
                match c {
                    '(' | '[' | '{' => depth += 1,
                    ')' | ']' | '}' => {
                        depth -= 1;
                        if depth == 0 {
                            end = j;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            out.push(norm(&rest[..end]));
        }
        out
    };
    let first = statics(slices[0]);
    for (k, (name, init)) in first.iter().enumerate() {
        if slices[1..].iter().any(|s| statics(s).get(k).is_none_or(|(_, t)| t != init)) {
            return Some(name.clone());
        }
        let fills = |s: &str| ["get_or_init", "get_or_try_init", "init", "set"].iter().flat_map(|m| args_of(s, &format!("{name}.{m}"))).collect::<Vec<_>>();
        let given = fills(slices[0]);
        if !given.is_empty() && slices[1..].iter().any(|s| fills(s) != given) {
            return Some(name.clone());
        }
    }
    // A macro of the project that keeps a `static`, given different values at each place.
    let calls: Vec<&str> = words(slices[0]).filter(|w| w.len() > 2 && w.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')).collect();
    let mut seen: Vec<&str> = Vec::new();
    for name in calls {
        if seen.contains(&name) || !macro_holds_static(project, name) {
            continue;
        }
        seen.push(name);
        let given = args_of(slices[0], &format!("{name}("));
        if !given.is_empty() && slices[1..].iter().any(|s| args_of(s, &format!("{name}(")) != given) {
            return Some(name.to_owned());
        }
    }
    None
}
