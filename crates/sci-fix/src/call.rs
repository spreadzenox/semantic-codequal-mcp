//! One copy is kept, the others call it: their body becomes a call, or they go
//! when all that names them is known.
use crate::align::{align, tokens, Side};
use crate::holes::{Values, MOST};
use crate::extract::Run;
use crate::import;
use crate::moved;
use crate::outside;
use crate::swift;
use crate::project::{free, words, Meaning, Project};
use crate::scopes::Scopes;
use crate::steady;
use crate::view::{bound, line_end, line_start, slice, Func, Held};
use crate::Edit;
use sci_engine::pair::Text;
use std::collections::HashSet;
use sci_uast::{cut, flag, Kind, Lang, NodeId, Op, Role, NONE};

/// What the kept function becomes, and what each of the others does.
pub struct Plan {
    pub edits: Vec<Edit>,
    /// Which of the others now use it.
    pub merged: Vec<usize>,
    pub refused: Vec<String>,
    pub how: String,
    /// A function gets a parameter to do what another one is named after.
    pub forced: bool,
}

pub fn plan(project: &Project, kept: &Func, others: &[&Func]) -> Result<Plan, String> {
    plain(kept)?;
    let mut values = Values::new(kept.text);
    let mut merged = Vec::new();
    let mut refused = Vec::new();
    let mut maps = Vec::new();
    for (i, other) in others.iter().enumerate() {
        match aligned(project, kept, other) {
            Ok((map, holes)) if values.fits(&holes, other.text) => {
                values.add(holes.clone(), other.text);
                if kept.facts().typed {
                    values.typed(&holes, |x| project.value(kept.text, &[kept.node], x, 6), |y| project.value(other.text, &[other.node], y, 6));
                }
                merged.push(i);
                maps.push(map);
            }
            Ok(_) => refused.push(format!("{}: more than {MOST} values differ", other.name)),
            Err(why) => refused.push(format!("{}: {why}", other.name)),
        }
    }
    if merged.is_empty() {
        return Err(refused.first().cloned().unwrap_or_default());
    }
    let facts = kept.facts();
    let holes = values.parameters(project, &bound(kept.text, &[kept.node]).into_iter().chain(free(kept.text, &[kept.node], &HashSet::new())).collect::<Vec<_>>())?;
    let mut edits = Vec::new();
    if !holes.is_empty() {
        if !marks(kept.text, kept.node).is_empty() {
            return Err("the mark around it would not take the new parameters".into());
        }
        let default = facts.default.ok_or("the language has no default values")?;
        if kept.is(flag::METHOD) && kept.text.tree.name(kept.node).contains('.') {
            return Err("its declaration is elsewhere".into());
        }
        if facts.named.is_none() && holes.iter().any(|h| h.name.starts_with("number") || h.name.starts_with("enabled")) {
            return Err("a number alone says nothing where it is called".into());
        }
        only_called(project, kept)?;
        if project.on_page(kept.text.tree.lang, &kept.name) {
            return Err("a page calls it by its name".into());
        }
        if matches!(kept.text.tree.lang, Lang::C | Lang::Cpp) && announced(project, kept) {
            return Err("its declaration is elsewhere".into());
        }
        if outside::of_c(kept.text) {
            return Err("its file may be read as C, that has no default values".into());
        }
        let mut list = Vec::new();
        for hole in &holes {
            steady::stands(project, kept, hole.places[0])?;
            let param = hole.written(facts)?;
            list.push(default.replace("{name}", &param).replace("{value}", &hole.values[0]));
            for place in &hole.places {
                edits.push(Edit::node(kept.text, *place, hole.at(kept.text, *place, facts)));
            }
        }
        edits.push(add_params(kept, &list.join(", "))?);
    }
    let mut done = Vec::new();
    for ((nth, i), map) in merged.iter().enumerate().zip(&maps) {
        let other = others[*i];
        let extra: Vec<String> = holes
            .iter()
            .map(|h| match facts.named {
                Some(named) => named.replace("{name}", &h.name).replace("{value}", &h.values[nth + 1]),
                None => h.values[nth + 1].clone(),
            })
            .collect();
        match replace(project, kept, other, map, &extra) {
            Ok(more) => {
                edits.extend(more);
                done.push(*i);
            }
            Err(why) => refused.push(format!("{}: {why}", other.name)),
        }
    }
    if done.is_empty() {
        return Err(refused.first().cloned().unwrap_or_default());
    }
    let how = if holes.is_empty() {
        format!("{} does the work of {}", kept.name, listed(&done, others))
    } else {
        let names: Vec<&str> = holes.iter().map(|h| h.name.as_str()).collect();
        format!("{} takes {} and does the work of {}", kept.name, names.join(", "), listed(&done, others))
    };
    let forced = !holes.is_empty() && done.iter().any(|i| others[*i].name != kept.name);
    Ok(Plan { edits, merged: done, refused, how, forced })
}

fn listed(done: &[usize], others: &[&Func]) -> String {
    let mut names: Vec<&str> = done.iter().map(|i| others[*i].name.as_str()).collect();
    names.dedup();
    names.join(", ")
}

/// A mark that does not change what a call does: one copy may have it without the other.
pub fn passive(lang: Lang, name: &str) -> bool {
    let last = name.rsplit(['.', ':']).next().unwrap_or(name);
    matches!(name, "staticmethod" | "classmethod" | "inline" | "must_use" | "allow" | "doc" | "nodiscard" | "discardableResult" | "inlinable" | "usableFromInline" | "MethodImpl" | "override" | "typing.override")
        || lang == Lang::Rust && last == "cfg"
        || matches!(lang, Lang::Java | Lang::Kotlin) && (matches!(last, "Override" | "Nullable" | "NonNull") || last.starts_with("Suppress"))
}

/// A decorator, attribute or annotation around a declaration, as written.
pub struct Mark {
    /// Its name as written: `shout`, `app.get`, `tokio::test`.
    pub name: String,
    /// The whole mark with its spaces folded: `@shout`, `#[derive(Debug)]`.
    pub text: String,
    /// How it is shown in a sentence: `@shout`, `#[test]`, `[Fact]`.
    pub display: String,
    /// It is called, or reached through an object or a path: `@app.get("/x")`, `@pytest.fixture`.
    pub registered: bool,
}

/// The marks around `node` that change what a call does, in the order written.
pub fn marks(text: &Text, node: NodeId) -> Vec<Mark> {
    let tree = &text.tree;
    tree.with_role(node, Role::Decorator)
        .filter(|d| !passive(tree.lang, tree.name(*d)))
        .map(|d| {
            let name = tree.name(d).to_owned();
            let display = match tree.lang {
                Lang::Rust | Lang::Php => format!("#[{name}]"),
                Lang::CSharp => format!("[{name}]"),
                Lang::C | Lang::Cpp | Lang::Go | Lang::Ruby => name.clone(),
                _ => format!("@{name}"),
            };
            Mark {
                registered: name.contains('.') || name.contains("::") || tree.with_role(d, Role::Arg).next().is_some(),
                text: slice(text, d).split_whitespace().collect::<Vec<_>>().join(" "),
                name,
                display,
            }
        })
        .collect()
}

/// The same marks on both functions, and on the class that holds a method: a mark on
/// one only is part of what it does, and a registration is lost when a copy goes.
pub(crate) fn same_wrapped(project: &Project, kept: &Func, other: &Func) -> Result<(), String> {
    let pair = |a: &Text, b: &Text, ma: &[Mark], mb: &[Mark]| -> Result<(), String> {
        if let Some(i) = (0..ma.len().max(mb.len())).find(|&i| ma.get(i).map(|m| &m.text) != mb.get(i).map(|m| &m.text)) {
            let mark = ma.get(i).or_else(|| mb.get(i)).expect("a mark differs");
            return Err(format!("only one runs under `{}`", mark.text));
        }
        if let Some(mark) = ma.iter().find(|m| m.registered) {
            return Err(format!("`{}` runs around it", mark.name));
        }
        if a.path == b.path {
            return Ok(());
        }
        let top = |t: &Text, seg: &str| {
            t.tree.tops().into_iter().find(|id| t.tree.node(*id).kind == Kind::Function && t.tree.name(*id) == seg)
                .map(|id| slice(t, id).split_whitespace().collect::<Vec<_>>().join(" "))
        };
        for mark in ma {
            let seg = mark.name.split(['.', ':']).next().unwrap_or("");
            if seg.is_empty() {
                continue;
            }
            let (x, y) = (project.meaning(&a.path, seg), project.meaning(&b.path, seg));
            if x == y && x != Meaning::Unknown {
                continue;
            }
            let own = x == Meaning::Of(a.path.clone(), seg.to_owned()) && y == Meaning::Of(b.path.clone(), seg.to_owned());
            if !(own && (twins(a, b, seg) || top(a, seg).is_some_and(|t| top(b, seg).as_deref() == Some(t.as_str())))) {
                return Err(format!("`{seg}` is not the same in both files"));
            }
        }
        Ok(())
    };
    pair(kept.text, other.text, &marks(kept.text, kept.node), &marks(other.text, other.node))?;
    // A nested function's holder is a function: its marks are not its own.
    let held = |f: &Func| if f.text.tree.node(f.scope).kind == Kind::Class { marks(f.text, f.scope) } else { Vec::new() };
    pair(kept.text, other.text, &held(kept), &held(other))
}

/// May another function call it, as it is, its marks apart: those are looked at pair by pair.
fn plain(f: &Func) -> Result<(), String> {
    if f.name.is_empty() {
        return Err("it has no name".into());
    }
    let tree = &f.text.tree;
    if entry(f) {
        return Err("it is a field of an object".into());
    }
    if let Some(holder) = &f.holder {
        return Err(format!("`{holder}` is what holds it, not the function"));
    }
    if f.is(flag::CONSTRUCTOR | flag::ACCESSOR | flag::DECLARATION) {
        return Err("a constructor or a property is not called by name".into());
    }
    if f.held == Held::Class && f.name.starts_with("__") {
        return Err("the language calls it".into());
    }
    if tested(f) {
        return Err("a test is not called by another one".into());
    }
    if f.name == "deinit" && tree.lang == Lang::Swift {
        return Err("the language calls it".into());
    }
    if matches!(f.name.as_str(), "main" | "init") {
        return Err("the program starts there".into());
    }
    Ok(())
}

/// May another function call it, as it is, under no mark that changes what a call does?
pub fn callable(f: &Func) -> Result<(), String> {
    plain(f)?;
    let tree = &f.text.tree;
    for d in tree.with_role(f.node, Role::Decorator) {
        let name = tree.name(d);
        if !passive(tree.lang, name) {
            return Err(format!("`{name}` runs around it"));
        }
    }
    Ok(())
}

/// `{ load: () => … }`: nothing calls it by that name alone, and who has the object may ask for it.
fn entry(f: &Func) -> bool {
    f.text.tree.node(f.text.parents[f.anchor as usize]).kind == Kind::Entry
}

/// Run by the test runner, which knows it by its name.
pub fn tested(f: &Func) -> bool {
    sci_dup::is_test(&f.text.path)
        && ["test", "Test", "Benchmark", "Example", "Fuzz"].iter().any(|p| f.name.starts_with(p))
}

pub type Map = Vec<usize>;

/// Which parameter of `other` each parameter of `kept` is, and what differs.
pub fn aligned(project: &Project, kept: &Func, other: &Func) -> Result<(Map, Vec<(NodeId, NodeId)>), String> {
    if other.name.is_empty() {
        return Err("it has no name".into());
    }
    if kept.held != other.held && !(matches!(kept.held, Held::Free | Held::Static) && matches!(other.held, Held::Free | Held::Static)) {
        return Err("one has an object, the other not".into());
    }
    if let Some(caller) = by_name(project, kept, other) {
        return Err(format!("{caller} gives {} its values by name, all at once", other.name));
    }
    if kept.is(flag::ASYNC) != other.is(flag::ASYNC) || kept.is(flag::GENERATOR) != other.is(flag::GENERATOR) {
        return Err("one is asynchronous, the other not".into());
    }
    if kept.is(flag::ACCESSOR) != other.is(flag::ACCESSOR) || kept.is(flag::CONSTRUCTOR) != other.is(flag::CONSTRUCTOR) {
        return Err("one is a property or a constructor, the other not".into());
    }
    same_wrapped(project, kept, other)?;
    if kept.is(flag::GENERATOR) || kept.has(|k| matches!(k, Kind::Yield | Kind::YieldFrom)) {
        return Err("it yields".into());
    }
    same_heads(kept, other)?;
    if kept.name != other.name && (kept.text.overloaded(kept.node) || other.text.overloaded(other.node)) {
        return Err("each calls another function of its own name".into());
    }
    let (ta, tb) = (&kept.text.tree, &other.text.tree);
    let roots = |f: &Func| f.params.iter().map(|p| p.node).chain([f.body]).collect::<Vec<_>>();
    let (ra, rb) = (roots(kept), roots(other));
    let (ba, bb) = (bound(kept.text, &[kept.node]), bound(other.text, &[other.node]));
    let a = Side { text: kept.text, roots: &ra, bound: &ba, own: &kept.name };
    let b = Side { text: other.text, roots: &rb, bound: &bb, own: &other.name };
    let shaped = align(a, b).filter(|_| kept.params.len() == other.params.len());
    if kept.text.path != other.text.path {
        meanings(project, kept, other)?;
    }
    if let Some(name) = moved::filled_differently(project, kept.text.tree.lang, &[kept.slice(kept.body), other.slice(other.body)]) {
        return Err(format!("its own `static` is filled with different values at each place: `{name}`"));
    }
    comments(kept, other)?;
    Ok(match shaped {
        Some(al) => ((0..kept.params.len()).collect(), al.holes),
        None => {
            // The names of what is local put aside, as `duplicates` does: the
            // other function's parameters given the kept one's names, by place.
            let renamed = renamed_params(kept, other);
            if let Some((text, node)) = &renamed {
                if let Ok(other2) = Func::of(text, *node) {
                    let rb2 = roots(&other2);
                    let bb2 = bound(text, &[*node]);
                    let b2 = Side { text, roots: &rb2, bound: &bb2, own: &other2.name };
                    if let Some(al) = align(a, b2).filter(|_| kept.params.len() == other2.params.len()) {
                        if al.holes.is_empty() {
                            return Ok(((0..kept.params.len()).collect(), al.holes));
                        }
                    }
                }
            }
            // Execution comes last, it is what takes time.
            let map = pairing(kept, other)?;
            let (tb2, node2) = match &renamed {
                Some((text, node)) => (&text.tree, *node),
                None => (tb, other.node),
            };
            let verdict = sci_run::compare((ta, kept.node), (tb2, node2), &sci_run::Budget::default());
            match verdict {
                sci_run::Verdict::Same => {}
                sci_run::Verdict::Equal { assuming, .. } if assuming.is_empty() || assuming.iter().all(|a| a == "the text of an error does not matter") => {}
                sci_run::Verdict::Equal { assuming, .. } => return Err(format!("equal only if {}", assuming[0])),
                _ => return Err("they do not do the same".into()),
            }
            if let Some(w) = types(kept).symmetric_difference(&types(other)).min() {
                return Err(format!("only one says `{w}`"));
            }
            missed(kept, other)?;
            missed(other, kept)?;
            (map, Vec::new())
        }
    })
}

/// The bodies hold the same kinds of nodes in the same order.
fn same_shape(a: &Func, b: &Func) -> bool {
    let (ta, tb) = (&a.text.tree, &b.text.tree);
    let (Some(x), Some(y)) = (ta.child(a.node, Role::Body), tb.child(b.node, Role::Body)) else { return false };
    ta.node(x).size == tb.node(y).size
        && ta.subtree(x).zip(tb.subtree(y)).all(|(m, n)| {
            let (m, n) = (ta.node(m), tb.node(n));
            m.kind == n.kind && m.op == n.op && m.role == n.role
        })
}

/// The other function read again with its parameters renamed to the kept
/// one's, by their place: their uses in it, and nowhere else.
fn renamed_params(kept: &Func, other: &Func) -> Option<(Text, NodeId)> {
    if kept.params.len() != other.params.len() {
        return None;
    }
    let renames: Vec<(String, String)> = kept
        .params
        .iter()
        .zip(&other.params)
        .filter_map(|(a, b)| (!b.name.is_empty() && a.name != b.name).then(|| (b.name.to_owned(), a.name.to_owned())))
        .collect();
    // Read again only when the names are all that can differ: a whole file is read each time.
    if renames.is_empty() || !same_shape(kept, other) {
        return None;
    }
    let scopes = Scopes::of(other.text, other.node);
    let scope = other.params.first().map(|p| scopes.around(p.node));
    let mut edits: Vec<Edit> = Vec::new();
    for (old, new) in &renames {
        for p in other.params.iter().filter(|p| &p.name == old) {
            let node = other.text.tree.node(p.node);
            let (from, slice) = (node.start as usize, &other.text.source[node.start as usize..node.end as usize]);
            let word = |c: char| c.is_alphanumeric() || c == '_';
            let mut at = 0;
            while let Some(i) = slice[at..].find(old.as_str()) {
                let i = at + i;
                let before = slice[..i].chars().next_back();
                let after = slice[i + old.len()..].chars().next();
                if !before.is_some_and(word) && !after.is_some_and(word) {
                    edits.push(Edit { path: other.text.path.clone(), start: from + i, end: from + i + old.len(), text: new.clone() });
                    break;
                }
                at = i + 1;
            }
        }
    }
    for id in other.text.tree.subtree(other.node).filter(|id| other.text.tree.node(*id).kind == Kind::Name) {
        let name = other.text.tree.name(id);
        let Some((_, new)) = renames.iter().find(|(old, _)| old == name) else { continue };
        let above = other.text.parents[id as usize];
        if above != NONE && other.text.tree.node(above).kind == Kind::Param {
            continue;
        }
        if scopes.holder(id).is_some_and(|s| Some(s) == scope) {
            edits.push(Edit::node(other.text, id, new.clone()));
        }
    }
    let source = crate::apply(&other.text.source, edits.iter().collect()).ok()?;
    let text = Text::read(&other.text.path, source)?;
    let nth = other.text.tree.functions().position(|g| g == other.node)?;
    let node = text.tree.functions().nth(nth)?;
    Some((text, node))
}

/// `rows(**given)`, where the parameters have not the names of those that will be called.
fn by_name(project: &Project, kept: &Func, other: &Func) -> Option<String> {
    let names = |f: &Func| f.params.iter().map(|p| p.name.to_owned()).collect::<HashSet<_>>();
    if !matches!(kept.text.tree.lang, Lang::Python | Lang::Ruby | Lang::Php) || names(other).is_subset(&names(kept)) {
        return None;
    }
    project.holding(&other.name).find(|path| (*project.text(path)).as_ref().is_some_and(|text| {
        let tree = &text.tree;
        (0..tree.nodes.len() as NodeId).any(|id| tree.node(id).kind == Kind::Call
            && tree.child(id, Role::Callee).is_some_and(|c| tree.name(c) == other.name)
            && tree.with_role(id, Role::Arg).any(|a| tree.node(a).kind == Kind::Spread && (tree.node(a).op == Op::MapOf || tree.lang == Lang::Php)))
    })).map(str::to_owned)
}

/// What the execution does not look at: `sum::<f32>()`, `long total`.
fn types(f: &Func) -> HashSet<String> {
    const NUMBERS: [&str; 8] = ["int", "long", "short", "byte", "float", "double", "unsigned", "decimal"];
    let tree = &f.text.tree;
    let n = tree.node(f.body);
    if tree.lang == Lang::Python {
        return HashSet::new();
    }
    let seen: HashSet<&str> = tree.subtree(f.node).filter(|id| tree.node(*id).kind != Kind::Type).flat_map(|id| words(tree.name(id))).collect();
    // The words of the languages are in lower case.
    let typed = |w: &String| NUMBERS.contains(&w.as_str())
        || w.starts_with(char::is_alphabetic) && w.contains(|c: char| c.is_uppercase() || c.is_ascii_digit()) && words(w).eq([w.as_str()]) && !seen.contains(w.as_str());
    tokens(f.text, f.body, (n.start as usize, n.end as usize), &HashSet::new()).into_iter().filter(typed).collect()
}

/// Statements and conditions looked at one by one.
const STATEMENTS: usize = 40;
/// Bytes read again for one of them: a few seconds.
const READ: usize = 2_000_000;

/// Two functions of different shapes are only as equal as their execution
/// shows. Knock out a statement or a condition of one: they must become different, or nothing
/// was seen of what it does. (After "Nanolize Code with Agents", 2612.10354:
/// a check counts only if it notices what is taken away.)
fn missed(f: &Func, other: &Func) -> Result<(), String> {
    let tree = &f.text.tree;
    let nth = tree.functions().position(|g| g == f.node);
    let doc = |n: NodeId| tree.node(n).kind == Kind::Literal;
    let nothing = match tree.lang {
        Lang::Python => "pass",
        Lang::Ruby => "nil",
        _ => "",
    };
    let mut without: Vec<Edit> = Vec::new();
    for id in tree.subtree(f.body).skip(1) {
        let n = tree.node(id);
        if tree.node(f.text.parents[id as usize]).kind == Kind::Block && !doc(id) {
            without.push(Edit::node(f.text, id, nothing.into()));
        }
        // One of two conditions.
        if n.kind == Kind::Binary && matches!(n.op, Op::And | Op::Or) {
            without.extend([Role::Left, Role::Right].iter().filter_map(|r| Some(Edit::node(f.text, id, f.slice(tree.child(id, *r)?).to_owned()))));
        }
    }
    // Each is read again with its whole file.
    if without.len() > STATEMENTS || without.len() * f.text.source.len() > READ {
        return Err("too long to be sure they do the same".into());
    }
    for edit in without {
        let source = crate::apply(&f.text.source, vec![&edit])?;
        let Some(without) = sci_langs::read(&f.text.path, &source) else { continue };
        let Some(g) = nth.and_then(|i| without.functions().nth(i)) else { continue };
        if without.name(g) != tree.name(f.node) {
            continue;
        }
        let verdict = sci_run::compare((&without, g), (&other.text.tree, other.node), &sci_run::Budget::default());
        if matches!(verdict, sci_run::Verdict::Equal { .. } | sci_run::Verdict::Same | sci_run::Verdict::Hollow { .. }) {
            let line = cut(f.text.source[edit.start..edit.end].lines().next().unwrap_or(""), 51);
            return Err(format!("nothing seen of what `{line}` does"));
        }
    }
    Ok(())
}

/// What is written around the parameters: what it returns, `unsafe`, `where`…
/// Nobody but the compiler knows what fits when it is not the same.
fn same_heads(a: &Func, b: &Func) -> Result<(), String> {
    if a.text.tree.lang == Lang::Python {
        return Ok(());
    }
    // Who may call it, which each keeps for itself.
    const OPEN: [&str; 19] = [
        "public", "private", "protected", "internal", "static", "final", "override", "virtual", "sealed", "export", "default", "inline", "extern",
        "readonly", "pub", "crate", "fn", "func", "function",
    ];
    let of = |f: &Func| {
        let tree = &f.text.tree;
        let left: HashSet<NodeId> = f.params.iter().map(|p| p.node).chain(tree.with_role(f.node, Role::Decorator)).collect();
        let span = (tree.node(f.node).start as usize, tree.node(f.body).start as usize);
        let own = f.name.rsplit(['.', ':']).next().unwrap_or("");
        tokens(f.text, f.node, span, &left).into_iter().filter(|w| !OPEN.contains(&w.as_str()) && w != own).collect::<Vec<_>>()
    };
    if of(a) != of(b) {
        return Err("they are not declared the same".into());
    }
    Ok(())
}

fn pairing(kept: &Func, other: &Func) -> Result<Map, String> {
    let find = |p: &crate::view::Param| other.params.iter().position(|q| q.name == p.name && q.rest == p.rest);
    let by_name: Option<Map> = kept.params.iter().map(find).collect();
    let by_place = (kept.params.len() == other.params.len()).then(|| (0..kept.params.len()).collect());
    let map: Map = by_name.or(by_place).ok_or("their parameters do not line up")?;
    // All but its name: `&mut T` is not `&T`.
    let ty = |f: &Func, i: usize| {
        let p = f.params[i].node;
        let n = f.text.tree.node(p);
        tokens(f.text, p, (n.start as usize, n.end as usize), &HashSet::new()).into_iter().filter(|w| *w != f.params[i].name).collect::<Vec<_>>()
    };
    if kept.text.tree.lang != Lang::Python && map.iter().enumerate().any(|(i, j)| ty(kept, i) != ty(other, *j)) {
        return Err("their parameters have other types".into());
    }
    Ok(map)
}

/// Every name from outside must be the same thing in both files.
fn meanings(project: &Project, kept: &Func, other: &Func) -> Result<(), String> {
    for f in [kept, other] {
        project.stands(kept.text.tree.lang, f.slice(f.node), &kept.text.path, &other.text.path)?;
    }
    let known = bound(kept.text, &[kept.node]);
    let mut names = free(kept.text, &[kept.node], &known);
    names.remove(&kept.name);
    same_meanings(project, kept.text, other.text, &names)
}

pub fn same_meanings(project: &Project, kept: &Text, other: &Text, names: &HashSet<String>) -> Result<(), String> {
    // C# writes the packages it uses, not what it takes from them.
    let used = |t: &Text| -> HashSet<String> {
        t.source.lines().map(|l| l.trim_start_matches('\u{feff}').trim()).filter(|l| l.starts_with("using ") || l.starts_with("namespace ")).map(|l| l.trim_end_matches(['{', ' ']).to_owned()).collect()
    };
    if kept.tree.lang == Lang::CSharp {
        let (a, b) = (used(kept), used(other));
        if a.is_subset(&b) || b.is_subset(&a) {
            return Ok(());
        }
    }
    if kept.tree.lang == Lang::Swift {
        return swift::same_meanings(project, kept, other, names);
    }
    if matches!(kept.tree.lang, Lang::Java | Lang::Kotlin) {
        return crate::jvm::same_meanings(project, kept, other, names);
    }
    // A function each file declares for itself: same name is not same work.
    let top_fn = |t: &Text, name: &str| {
        t.tree.tops().into_iter().find(|id| t.tree.node(*id).kind == Kind::Function && t.tree.name(*id) == name)
            .map(|id| slice(t, id).split_whitespace().collect::<Vec<_>>().join(" "))
    };
    for name in names.iter() {
        if let (Some(a), Some(b)) = (top_fn(kept, name), top_fn(other, name)) {
            if a != b {
                return Err(format!("`{name}` is not the same in both files"));
            }
        }
    }
    // A file of a package of Go reads what the others declare.
    let shared = kept.tree.lang == Lang::Go && crate::import::package(kept, other).is_ok();
    // The first that is not the same is the one told: always the same one.
    let mut names: Vec<&String> = names.iter().collect();
    names.sort_unstable();
    for name in names {
        let (a, b) = (project.meaning(&kept.path, name), project.meaning(&other.path, name));
        let own = |m: &Meaning, t: &Text| *m == Meaning::Of(t.path.clone(), name.clone());
        if shared && (own(&a, kept) || a == Meaning::Outside) && (own(&b, other) || b == Meaning::Outside) {
            continue;
        }
        if a == Meaning::Unknown || b == Meaning::Unknown {
            return Err(format!("`{name}` may not be the same in both files"));
        }
        if a != b && !(own(&a, kept) && own(&b, other) && (twins(kept, other, name) || crate::carry::same(project, kept, other, name))) {
            return Err(format!("`{name}` is not the same in both files"));
        }
    }
    Ok(())
}

/// A constant written the same in both files, and that neither changes.
pub fn twins(kept: &Text, other: &Text, name: &str) -> bool {
    if ![kept, other].iter().all(|t| crate::decls::once(t, name)) {
        return false;
    }
    let of = |t: &Text| {
        let tree = &t.tree;
        let id = tree.tops().into_iter().find(|c| {
            matches!(tree.node(*c).kind, Kind::Let | Kind::Assign)
                && tree.child(*c, Role::Target).is_some_and(|t| tree.name(t) == name)
        })?;
        let value = tree.child(id, Role::Value)?;
        let fixed = tree.subtree(value).all(|n| matches!(tree.node(n).kind, Kind::Literal | Kind::Name | Kind::Member | Kind::Binary | Kind::Unary | Kind::Tuple));
        (fixed && sci_uast::tied(tree.lang, slice(t, value)).is_none()).then(|| slice(t, value).to_owned())
    };
    of(kept).is_some_and(|a| of(other) == Some(a))
}

/// What a comment of the copy says must be said by the function kept.
fn comments(kept: &Func, other: &Func) -> Result<(), String> {
    let of = |f: &Func| f.code().map_or("", |(start, end)| &f.text.source[start..end]).to_owned();
    remarks(kept.facts().comment, &of(kept), &of(other))
}

pub fn remarks(mark: &str, kept: &str, other: &str) -> Result<(), String> {
    let of = |code: &str| code.lines().map(|l| l.trim().to_owned()).filter(|l| l.starts_with(mark) || l.starts_with("/*")).collect::<Vec<_>>();
    let known = of(kept);
    match of(other).into_iter().find(|c| !known.contains(c)) {
        Some(c) => Err(format!("the comment `{}` would be lost", cut(&c, 61))),
        None => Ok(()),
    }
}

/// Nothing holds the function without calling it: one more parameter would be
/// filled by whoever calls it back.
fn only_called(project: &Project, f: &Func) -> Result<(), String> {
    for path in project.holding(&f.name) {
        let text = project.text(path);
        let Some(text) = text.as_ref() else { continue };
        let tree = &text.tree;
        for id in 0..tree.nodes.len() as NodeId {
            let n = tree.node(id);
            let named = matches!(n.kind, Kind::Name | Kind::Member) && tree.name(id) == f.name;
            let above = text.parents[id as usize];
            if named && n.role != Role::Callee && n.role != Role::Target && tree.node(above).kind != Kind::ImportName {
                return Err(format!("{} is also given as a value", f.name));
            }
        }
    }
    if project.overridden(&f.owner, &f.name) || !f.owner.is_empty() && project.above(&f.owner).iter().any(|c| project.defines(c, &f.name)) {
        return Err(format!("another class has its own {}", f.name));
    }
    Ok(())
}

/// The list of parameters, with `more` at the end of the plain ones.
pub fn add_params(f: &Func, more: &str) -> Result<Edit, String> {
    let tree = &f.text.tree;
    let plain = f.params.iter().rev().find(|p| !p.rest && tree.node(p.node).op != Op::Ref || f.text.tree.lang == Lang::Php && !p.rest);
    let source = &f.text.source;
    if let Some(last) = plain {
        let at = tree.node(last.node).end as usize;
        return Ok(Edit { path: f.text.path.clone(), start: at, end: at, text: format!(", {more}") });
    }
    let head = tree.node(f.node).start as usize;
    let body = tree.node(f.body).start as usize;
    let name = source[head..body].find(&f.name).map_or(head, |i| head + i + f.name.len());
    let open = source[name..body].find('(').map(|i| name + i + 1).ok_or("it has no list of parameters")?;
    // `int stop(void)`
    if let Some(end) = source[open..body].find(')').filter(|end| matches!(tree.lang, Lang::C | Lang::Cpp) && source[open..open + end].trim() == "void") {
        return Ok(Edit { path: f.text.path.clone(), start: open, end: open + end, text: more.to_owned() });
    }
    let receiver = f.receiver.filter(|_| tree.lang != Lang::Go).is_some();
    let at = if receiver { source[open..].find([',', ')']).map_or(open, |i| open + i) } else { open };
    let text = match (receiver, f.params.is_empty()) {
        (true, _) => format!(", {more}"),
        (false, true) => more.to_owned(),
        (false, false) => format!("{more}, "),
    };
    Ok(Edit { path: f.text.path.clone(), start: at, end: at, text })
}

/// `int load(int size);` in a header: another parameter would make another function of it.
fn announced(project: &Project, f: &Func) -> bool {
    let paths: Vec<&str> = project.holding(&f.name).chain([f.text.path.as_str()]).collect();
    paths.into_iter().any(|path| project.beside(path).is_some_and(|source| {
        source.match_indices(&f.name).any(|(i, _)| {
            let (before, after) = (&source[..i], &source[i + f.name.len()..]);
            let line = before[line_start(before, i)..].trim_start();
            let typed = line.ends_with(|c: char| c.is_whitespace() || c == '*' || c == '&') && line.trim_end().ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '*' | '&' | '>'))
                && !line.starts_with("//") && !words(line).any(|w| matches!(w, "return" | "else" | "case" | "throw" | "new" | "delete" | "goto"));
            let list = after.trim_start().strip_prefix('(').and_then(|r| r.split_once(')'));
            typed && list.is_some_and(|(_, r)| r.split(['{', '}', '(']).next().is_some_and(|r| r.trim_start_matches(|c: char| c.is_alphanumeric() || c.is_whitespace() || c == '_').starts_with(';')))
        })
    }))
}

/// How `other` names `kept`; what has to be written for that.
struct Reach {
    callee: String,
    edits: Vec<Edit>,
    /// The name of `other` is still there once its declaration is gone.
    alias: bool,
}

/// The names callers write for the parameters of a function, in its order.
fn usable(f: &Func) -> Vec<String> {
    if f.text.tree.lang == Lang::Swift {
        swift::labels(f).into_iter().map(|s| s.to_owned()).collect()
    } else {
        f.params.iter().map(|p| p.name.to_owned()).collect()
    }
}

/// In a language whose calls may give a parameter by its name: the names the
/// copy has, and the ones the function kept has for them.
pub(crate) fn named_pairs(kept: &Func, other: &Func, map: &Map) -> Vec<(String, String)> {
    if !matches!(kept.text.tree.lang, Lang::Python | Lang::Ruby | Lang::Kotlin | Lang::CSharp | Lang::Php | Lang::Swift) {
        return Vec::new();
    }
    let (kept_names, other_names) = (usable(kept), usable(other));
    map.iter()
        .enumerate()
        .filter_map(|(i, j)| {
            let (old, new) = (other_names.get(*j)?, kept_names.get(i)?);
            (!other.params[*j].rest && !kept.params[i].rest && old != new).then(|| (old.clone(), new.clone()))
        })
        .collect()
}

/// Whether a call by the copy's parameter names would not reach the kept function.
fn named_differ(kept: &Func, other: &Func, map: &Map) -> bool {
    matches!(kept.text.tree.lang, Lang::Python | Lang::Ruby | Lang::Kotlin | Lang::CSharp | Lang::Php | Lang::Swift)
        && (!named_pairs(kept, other, map).is_empty()
            || map.len() != kept.params.len()
            || map.len() != other.params.len()
            || map.iter().enumerate().any(|(i, j)| i != *j))
}

/// A call of the project gives a parameter of `other` by its name.
fn called_by_name(project: &Project, other: &Func) -> bool {
    let names: HashSet<String> = usable(other).into_iter().zip(&other.params).filter(|(_, p)| !p.rest).map(|(n, _)| n).collect();
    if names.is_empty() {
        return false;
    }
    project.holding(&other.name).any(|path| {
        let text = project.text(path);
        let Some(text) = (*text).as_ref() else { return false };
        let tree = &text.tree;
        (0..tree.nodes.len() as NodeId).any(|id| {
            tree.node(id).kind == Kind::Call
                && tree.child(id, Role::Callee).is_some_and(|c| tree.name(c) == other.name)
                && tree.with_role(id, Role::Arg).any(|a| tree.node(a).kind == Kind::NamedArg && names.contains(tree.name(a)))
        })
    })
}

/// The named arguments of one call, with the names of the function it now calls.
pub(crate) fn named_edits(text: &Text, call: NodeId, names: &[(String, String)]) -> Result<Vec<Edit>, String> {
    let (tree, source) = (&text.tree, &text.source);
    let mut edits = Vec::new();
    if names.is_empty() || tree.node(call).kind != Kind::Call {
        return Ok(edits);
    }
    for arg in tree.with_role(call, Role::Arg) {
        if tree.node(arg).kind != Kind::NamedArg {
            continue;
        }
        let given = tree.name(arg);
        let Some((_, new)) = names.iter().find(|(old, _)| old == given) else { continue };
        if new == "_" {
            return Err("a call gives it by a name it no longer has".into());
        }
        let node = tree.node(arg);
        let at = source[node.start as usize..node.end as usize].find(given).ok_or("another thing has its name")?;
        edits.push(Edit { path: text.path.clone(), start: node.start as usize + at, end: node.start as usize + at + given.len(), text: new.clone() });
    }
    Ok(edits)
}

/// The marks on `other`, taken off: a copy that stays to call the kept one must not
/// run under the same marks again.
fn unmarked(other: &Func) -> Vec<Edit> {
    let tree = &other.text.tree;
    tree.with_role(other.node, Role::Decorator)
        .filter(|d| !passive(tree.lang, tree.name(*d)))
        .map(|d| Edit::node(other.text, d, String::new()))
        .collect()
}

/// The copy stays, with its own parameters, and hands on to the kept function.
fn kept_by_name(kept: &Func, other: &Func, map: &Map, extra: &[String], reach: Reach) -> Result<Vec<Edit>, String> {
    let lines = |s: &str| s.lines().filter(|l| !l.trim().is_empty()).count() as i64;
    let mut local = kept.name.clone();
    if local == other.name {
        local = format!("_{local}");
        while words(&other.text.source).any(|w| w == local) {
            local = format!("_{local}");
        }
    }
    let mut args = arguments(kept, other, map)?;
    args.extend(extra.iter().cloned());
    let edits = body(other, &format!("{}({})", local, args.join(", ")))?;
    let mut gain: i64 = edits.iter().map(|e| lines(&other.text.source[e.start..e.end]) - lines(&e.text)).sum();
    // The import line is a real line only when the file does not take the name plainly already.
    let imported = reach.edits.iter().filter(|e| e.start == crate::IMPORT && e.path == other.text.path).any(|e| {
        let module = e.text.split('\n').next().unwrap_or("");
        let tree = &other.text.tree;
        tree.tops().iter().any(|id| {
            tree.node(*id).kind == Kind::Import && tree.name(*id) == module
                && tree.children(*id).any(|i| tree.node(i).kind == Kind::ImportName && tree.name(i) == kept.name.as_str() && tree.child(i, Role::Target).is_none_or(|a| tree.name(a) == kept.name.as_str()))
        })
    });
    if !imported {
        gain -= reach.edits.iter().filter(|e| e.path == other.text.path).count() as i64;
    }
    if gain <= 0 {
        return Err("a function kept for its parameter names would not remove lines".into());
    }
    let known = kept.name != other.name;
    let imports: Vec<Edit> = reach
        .edits
        .into_iter()
        .map(|e| {
            if e.start == crate::IMPORT && e.path == other.text.path {
                let module = e.text.split('\n').next().unwrap_or("").to_owned();
                let alias = if local == kept.name { String::new() } else { local.clone() };
                Edit { text: format!("{module}\n{}\n{alias}", kept.name), ..e }
            } else if e.path == other.text.path {
                let mut text = e.text.clone();
                if known {
                    text = text.replace(&format!(" as {}", other.name), "");
                } else {
                    let end = text.ends_with('\n');
                    if end {
                        text.pop();
                    }
                    if let Some(at) = text.rfind(&format!(" as {}", other.name)) {
                        text.truncate(at);
                    }
                    text = format!("{text} as {local}");
                    if end {
                        text.push('\n');
                    }
                }
                Edit { text, ..e }
            } else {
                e
            }
        })
        .collect();
    Ok(imports.into_iter().chain(edits).collect())
}

fn replace(project: &Project, kept: &Func, other: &Func, map: &Map, extra: &[String]) -> Result<Vec<Edit>, String> {
    let paged = project.on_page(other.text.tree.lang, &other.name);
    for n in moved::named_by_exception(&Run::of(kept)) {
        if kept.params.iter().zip(map).any(|(p, j)| p.name == n && other.params[*j].name != n) {
            return Err(format!("an exception names `{n}`, that has another name in the other"));
        }
    }
    // It hides the same function of a class above: without it, that one runs.
    let inherits = !other.owner.is_empty() && kept.name == other.name && project.above(&other.owner).contains(&kept.owner);
    if inherits {
        let between = project.above(&other.owner);
        if between.iter().chain([&other.owner]).any(|c| project.twice(c)) {
            return Err("two classes have the name of its own".into());
        }
        let hidden = between.iter().any(|c| *c != kept.owner && project.above(c).contains(&kept.owner) && project.defines(c, &kept.name));
        let doc = |f: &Func| f.text.source[f.text.tree.node(f.body).start as usize..f.code().map_or(0, |c| c.0).max(f.text.tree.node(f.body).start as usize)].trim().to_owned();
        if !doc(other).is_empty() && doc(kept) != doc(other) {
            return Err("its documentation would be lost".into());
        }
        if hidden || paged || !extra.is_empty() || kept.has(|k| k == Kind::Super) || kept.slice(kept.body).contains("super") {
            return Err("the class above does it another way".into());
        }
        return Ok(vec![remove(other)]);
    }
    if kept.text.tree.lang == Lang::Swift {
        if other.name == "deinit" {
            return Err("its object is going: it may not wait for what calls it".into());
        }
        swift::same_marks(kept, other)?;
        swift::placed(kept.slice(kept.body))?;
        swift::asked(project, kept.text, kept.text.tree.subtree(kept.body))?;
    }
    let reach = reach(project, kept, other)?;
    if kept.name != other.name && kept.code().is_none_or(|(a, b)| kept.text.source[a..b].lines().count() < 3) {
        return Err("too short: its name says more than its code".into());
    }
    if reach.alias {
        let free = kept.name == other.name || !words(&other.text.source).any(|w| w == kept.name);
        let pairs = named_pairs(kept, other, map);
        if let Some(edits) = redirect(project, kept, other, map, &kept.name, extra, &pairs).ok().filter(|_| free) {
            // Under its own name, now that nothing says the other one.
            let own = reach.edits.into_iter().map(|e| if e.start == crate::IMPORT && e.path == other.text.path { Edit { text: format!("{}\n", e.text.rsplit_once('\n').map_or("", |t| t.0)), ..e } } else { e });
            return Ok(own.chain(edits).collect());
        }
        // Its parameters have other names, and the project calls it by them.
        if named_differ(kept, other, map) && called_by_name(project, other) {
            if paged {
                return Err("it is used elsewhere".into());
            }
            return kept_by_name(kept, other, map, extra, reach).map(|mut edits| {
                edits.extend(unmarked(other));
                edits
            });
        }
        if !extra.is_empty() || paged {
            return Err("it is used elsewhere".into());
        }
        let mut edits = reach.edits;
        edits.push(remove(other));
        return Ok(edits);
    }
    // Its calls write the labels of the one that goes.
    let labels = kept.text.tree.lang != Lang::Swift || swift::labels(kept) == swift::labels(other) && !other.slice(other.anchor).contains("@objc");
    if reach.edits.is_empty() && labels {
        let pairs = named_pairs(kept, other, map);
        if let Ok(edits) = redirect(project, kept, other, map, &reach.callee, extra, &pairs) {
            return Ok(edits);
        }
    }
    if itself(kept, other) {
        return Err("it would call itself".into());
    }
    let tree = &kept.text.tree;
    let unsaid = |p: &NodeId| !tree.name(*p).is_empty() && !tree.name(*p).starts_with('\'') && !kept.params.iter().any(|q| words(kept.slice(q.node)).any(|w| w == tree.name(*p)));
    if kept.facts().typed && tree.with_role(kept.node, Role::TypeParam).any(|p| unsaid(&p)) {
        return Err("nothing it is given says which type it is for".into());
    }
    if tree.lang == Lang::Rust {
        let constant = |f: &Func| f.slice(f.node).split("fn ").next().is_some_and(|h| words(h).any(|w| w == "const"));
        if constant(other) && !constant(kept) {
            return Err("a constant function calls only others that are".into());
        }
    }
    let mut args = arguments(kept, other, map)?;
    args.extend(extra.iter().cloned());
    let mut edits = reach.edits;
    edits.extend(body(other, &format!("{}({})", reach.callee, args.join(", ")))?);
    edits.extend(unmarked(other));
    Ok(edits)
}

/// The two halves of an `#if`, a function written again for another system: one name, and
/// nothing in what they take says which one is called.
fn itself(kept: &Func, other: &Func) -> bool {
    let line = |f: &Func| f.text.source[..f.text.tree.node(f.node).start as usize].rsplit('\n').next().unwrap_or("").trim_start().starts_with('#') || f.slice(f.node).starts_with('#');
    let told = matches!(kept.text.tree.lang, Lang::Swift | Lang::Cpp | Lang::CSharp | Lang::Java | Lang::Kotlin) && !line(other);
    let takes = |f: &Func| f.params.iter().map(|p| f.slice(p.node).to_owned()).collect::<Vec<_>>();
    kept.name == other.name && kept.owner == other.owner && (!told || takes(kept) == takes(other))
}

/// Replace what a function does by one expression that gives its value.
pub fn body(f: &Func, call: &str) -> Result<Vec<Edit>, String> {
    let lang = f.text.tree.lang;
    let source = &f.text.source;
    let (start, end) = f.code().ok_or("it is empty")?;
    let waits = f.is(flag::ASYNC);
    let value = f.returns();
    let call = match (waits, lang) {
        (_, Lang::Swift) => swift::announced(f, call),
        (false, _) => call.to_owned(),
        (true, Lang::Rust) => format!("{call}.await"),
        (true, _) => format!("await {call}"),
    };
    let block = source[f.text.tree.node(f.body).start as usize..].starts_with('{') || matches!(lang, Lang::Python | Lang::Ruby);
    let text = if !block {
        call
    } else {
        let end = ending(f.text, f.facts().end);
        match lang {
            Lang::Ruby => call,
            Lang::Rust if value => call,
            _ if value => format!("return {call}{end}"),
            _ => format!("{call}{end}"),
        }
    };
    let mut edits = vec![Edit { path: f.text.path.clone(), start, end, text }];
    if lang == Lang::Rust {
        // Nothing changes it any more.
        for p in &f.params {
            if let Some(rest) = f.slice(p.node).strip_prefix("mut ") {
                edits.push(Edit::node(f.text, p.node, rest.to_owned()));
            }
        }
    }
    Ok(edits)
}

/// `;`, unless the file does without.
pub fn ending(text: &Text, usual: &'static str) -> &'static str {
    let script = matches!(text.tree.lang, Lang::TypeScript | Lang::JavaScript);
    // As most of its lines end.
    let plain = |l: &&str| l.ends_with([')', ']', '\'', '"', '`']) && !l.trim_start().starts_with(['/', '*']);
    let without = text.source.lines().map(str::trim_end).filter(plain).count();
    if script && text.source.lines().filter(|l| l.trim_end().ends_with(';')).count() <= without / 4 {
        ""
    } else {
        usual
    }
}

fn arguments(kept: &Func, other: &Func, map: &Map) -> Result<Vec<String>, String> {
    let lang = kept.text.tree.lang;
    let mut out = Vec::new();
    for (nth, (p, j)) in kept.params.iter().zip(map).enumerate() {
        let q = &other.params[*j];
        if q.name.is_empty() || q.name == "_" {
            return Err("a parameter has no name".into());
        }
        let written = other.slice(q.node);
        if written.contains("&&") || written.contains("unique_ptr") {
            return Err("a parameter is moved".into());
        }
        let map = other.text.tree.node(q.node).op == Op::MapOf;
        let name = match (lang, q.rest) {
            (Lang::Swift, _) => swift::argument(kept, nth, q.name, written)?,
            (Lang::Php, false) => format!("${}", q.name),
            (Lang::Php, true) => format!("...${}", q.name),
            (Lang::Go, true) => format!("{}...", q.name),
            (Lang::TypeScript | Lang::JavaScript, true) => format!("...{}", q.name),
            (Lang::CSharp | Lang::Java | Lang::Go, _) => q.name.to_owned(),
            (_, true) if map => format!("**{}", q.name),
            (Lang::Python | Lang::Ruby | Lang::Kotlin, true) => format!("*{}", q.name),
            (_, true) => return Err("it takes any number of arguments".into()),
            (Lang::Ruby, _) if written.starts_with('&') => format!("&{}", q.name),
            _ => q.name.to_owned(),
        };
        let modifier = ["ref ", "out ", "in "].into_iter().find(|m| lang == Lang::CSharp && written.starts_with(m));
        out.push(match (p.keyword, lang) {
            (true, Lang::Ruby) => format!("{}: {name}", p.name),
            (true, _) => format!("{}={name}", p.name),
            _ => format!("{}{name}", modifier.unwrap_or("")),
        });
    }
    Ok(out)
}

/// The nearest block around a function that is declared inside of another one.
fn room(f: &Func) -> Option<NodeId> {
    let (tree, parents) = (&f.text.tree, &f.text.parents);
    let mut at = f.anchor;
    while tree.node(at).kind != Kind::Function || at == f.anchor || at == f.node {
        at = parents[at as usize];
        if at == NONE || tree.node(at).kind == Kind::Class { return None; }
        if matches!(tree.node(at).kind, Kind::Block | Kind::Case) { return Some(at); }
    }
    Some(at)
}

/// Where a name used in a function that is inside of another one is declared.
fn declared_around(f: &Func, name: &str) -> Option<NodeId> {
    let (tree, parents) = (&f.text.tree, &f.text.parents);
    let mut at = f.anchor;
    while parents[at as usize] != NONE && parents[at as usize] != 0 {
        let up = parents[at as usize];
        let names = |c: NodeId| match tree.node(c).kind {
            Kind::Param => tree.name(c) == name,
            Kind::Let => tree.with_role(c, Role::Target).any(|t| tree.subtree(t).any(|n| tree.node(n).kind == Kind::Name && tree.name(n) == name)),
            _ => false,
        };
        if let Some(found) = tree.children(up).filter(|c| *c != at).filter(|c| names(*c)).last() {
            return Some(found);
        }
        at = up;
    }
    None
}

/// Languages where a function declared in a block is known in this block only.
fn by_block(lang: Lang) -> bool {
    matches!(lang, Lang::Swift | Lang::Rust | Lang::Kotlin | Lang::CSharp | Lang::JavaScript | Lang::TypeScript | Lang::Go)
}

/// `#if` keeps one and leaves the other out.
fn built_together(kept: &Func, other: &Func) -> bool {
    if !matches!(kept.text.tree.lang, Lang::C | Lang::Cpp | Lang::CSharp | Lang::Swift) { return true; }
    let of = |f: &Func| crate::extract::conditions(&f.text.source, f.text.tree.node(f.anchor).start as usize);
    let (ours, theirs) = (of(kept), of(other));
    if kept.text.path == other.text.path { return theirs.starts_with(&ours); }
    // `#ifndef CODE_H` around a whole header is no condition.
    let guard = |c: &String| c.strip_prefix("#ifndef ").is_some_and(|n| kept.text.source.contains(&format!("#define {}", n.trim())));
    ours.iter().all(|c| guard(c) || theirs.contains(c))
}

fn reach(project: &Project, kept: &Func, other: &Func) -> Result<Reach, String> {
    if !built_together(kept, other) {
        return Err("`#if` does not build them together".into());
    }
    let facts = kept.facts();
    let lang = kept.text.tree.lang;
    let here = |callee: String| Ok(Reach { callee, edits: Vec::new(), alias: false });
    let same = kept.text.path == other.text.path;
    if kept.held == Held::Free {
        if kept.has(|k| k == Kind::This) {
            return Err("it needs an object it is not given".into());
        }
        if !same {
            if crate::place::shares(lang) && !project.loads(&other.text.path, &kept.text.path) && crate::place::acts(kept.text) {
                return Err(format!("{} is a program: it would run in who takes it", kept.text.path));
            }
            return match import::name(project, kept, other)? {
                import::Named::Here => here(kept.name.clone()),
                import::Named::Alias(edits) => Ok(Reach { callee: other.name.clone(), edits, alias: true }),
            };
        }
        let tree = &kept.text.tree;
        let around = kept.scope <= other.node && other.node < kept.scope + tree.node(kept.scope).size;
        if !around || lang == Lang::Rust && kept.scope != other.scope {
            return Err("it is not visible from there".into());
        }
        if let Some(room) = room(kept).filter(|_| kept.scope != 0) {
            if by_block(lang) && !tree.subtree(room).contains(&other.node) {
                return Err("it is not visible from there".into());
            }
            if let Some(n) = free(kept.text, &[kept.node], &bound(kept.text, &[kept.node])).into_iter().filter(|n| declared_around(kept, n) != declared_around(other, n)).min() {
                return Err(format!("`{n}` is another thing there"));
            }
        }
        if bound(other.text, &[other.node]).contains(&kept.name) && kept.name != other.name {
            return Err(format!("{} is another thing there", kept.name));
        }
        if !facts.hoisted && kept.node > other.node && matches!(lang, Lang::C | Lang::Cpp) {
            return Err("it is declared below".into());
        }
        return here(kept.name.clone());
    }
    let one_class = if lang == Lang::Go {
        kept.owner == other.owner && import::same_package(kept, other)
    } else if lang == Lang::Swift {
        swift::one_type(project, kept, other)
    } else {
        same && kept.owner == other.owner && kept.scope == other.scope
    };
    let taken = !one_class && inherited(project, kept, other);
    if !one_class && !taken {
        if kept.held == Held::Static && (lang == Lang::CSharp && import::csharp(project, kept, other) || lang == Lang::Java && import::java(project, kept, other)) {
            return here(format!("{}.{}", kept.owner, kept.name));
        }
        if kept.held == Held::Static && lang == Lang::Swift && swift::from_another_type(project, kept, other) {
            return here(format!("{}.{}", kept.owner, kept.name));
        }
        if kept.held == Held::Static && matches!(other.held, Held::Free | Held::Static) && matches!(lang, Lang::Python | Lang::JavaScript | Lang::TypeScript) {
            return static_free(project, kept, other);
        }
        return Err("they belong to two classes".into());
    }
    if project.overridden(&kept.owner, &kept.name) {
        return Err(format!("a class below has its own {}", kept.name));
    }
    let member = &kept.name;
    here(match (kept.held, lang) {
        (Held::Object | Held::Class, Lang::Python | Lang::Go | Lang::Rust) => {
            format!("{}.{member}", other.receiver.filter(|r| !r.is_empty() && *r != "_").ok_or("its object has no name")?)
        }
        (Held::Object, _) => format!("{}{member}", facts.this),
        (_, Lang::Python | Lang::JavaScript | Lang::TypeScript) => format!("{}.{member}", kept.owner),
        _ => format!("{}{member}", facts.class),
    })
}

/// A static method called where a free function is: by its class name.
fn static_free(project: &Project, kept: &Func, other: &Func) -> Result<Reach, String> {
    if kept.owner.is_empty() {
        return Err("they belong to two classes".into());
    }
    let callee = format!("{}.{}", kept.owner, kept.name);
    if kept.text.tree.lang == Lang::Python {
        if kept.name.starts_with("__") && !kept.name.ends_with("__") {
            return Err("its name is mangled outside its class".into());
        }
        if kept.text.path == other.text.path {
            return Ok(Reach { callee, edits: Vec::new(), alias: false });
        }
        let module = import::python_module(project, kept.text, other.text)?;
        let top = kept.owner.split('.').next().unwrap_or(&kept.owner);
        return Ok(Reach { callee, edits: vec![import::taken(other.text, &module, top, None)], alias: false });
    }
    if kept.name.starts_with('#') {
        return Err("it is private to its class".into());
    }
    let head = kept.slice(kept.anchor).split(['{', '=']).next().unwrap_or("");
    if words(head).any(|w| matches!(w, "private" | "protected")) {
        return Err("it is private to its class".into());
    }
    if kept.text.path == other.text.path {
        return Ok(Reach { callee, edits: Vec::new(), alias: false });
    }
    let module = import::script_module(project, kept.text, other.text)?;
    let top = kept.owner.split('.').next().unwrap_or(&kept.owner);
    let mut edits = vec![import::taken(other.text, &module, top, None)];
    let owner = kept.owner.rsplit('.').next().unwrap_or(&kept.owner);
    let listed = kept.text.source.contains("export {") || kept.text.source.contains("export default {");
    let given = kept.text.source.lines().any(|l| {
        let l = l.trim_start();
        l.starts_with("export ") && words(l.trim_start_matches("export ")).any(|w| w == owner)
    }) || kept.text.source.split("export {").skip(1).any(|p| words(p.split('}').next().unwrap_or("")).any(|w| w == owner));
    if !given {
        if listed {
            return Err("its file lists what it exports".into());
        }
        let at = kept.text.tree.node(kept.scope).start as usize;
        edits.push(Edit { path: kept.text.path.clone(), start: at, end: at, text: "export ".into() });
    }
    Ok(Reach { callee, edits, alias: false })
}

/// A method of a class above, that its objects already have.
fn inherited(project: &Project, kept: &Func, other: &Func) -> bool {
    let lang = kept.text.tree.lang;
    let has = matches!(lang, Lang::Python | Lang::JavaScript | Lang::TypeScript | Lang::Php | Lang::Ruby | Lang::Java | Lang::Kotlin | Lang::CSharp);
    let above = project.above(&other.owner);
    // There `_load` is private by custom: those below have it.
    let hidden = kept.is(flag::PRIVATE) && lang != Lang::Python || lang == Lang::Python && kept.name.starts_with("__") || words(kept.slice(kept.anchor).split(['{', '=']).next().unwrap_or("")).any(|w| w == "private");
    has && !hidden && kept.held == Held::Object && other.held == Held::Object && above.contains(&kept.owner)
        && !above.iter().chain([&other.owner]).any(|c| project.twice(c))
}

/// The lines of a function, with what is attached above them.
pub fn remove(f: &Func) -> Edit {
    let source = &f.text.source;
    let n = f.text.tree.node(f.anchor);
    let start = above(source, line_start(source, n.start as usize));
    let mut end = line_end(source, n.end as usize);
    // One of the two gaps goes with it.
    let before = &source[..start];
    if before.is_empty() || before.ends_with("\n\n") || before.trim_end().ends_with(['{', ':']) {
        while end < source.len() && source[end..line_end(source, end)].trim().is_empty() {
            end = line_end(source, end);
        }
    }
    Edit { path: f.text.path.clone(), start, end, text: String::new() }
}

/// Up over the comments and attributes that touch the line at `at`.
pub fn above(source: &str, mut at: usize) -> usize {
    while at > 0 {
        let up = line_start(source, at - 1);
        let line = source[up..at].trim();
        // The lines of a comment may start with anything.
        if line.ends_with("*/") && !line.contains("/*") {
            if let Some(start) = source[..up].rfind("/*").filter(|i| !source[*i..up].contains("*/")) {
                at = line_start(source, start);
                continue;
            }
        }
        let attached = ["//", "/*", "*", "#[", "# ", "@", "["].iter().any(|m| line.starts_with(m)) || line == "#";
        // `@Suite struct Tests {` is around it, not of it.
        let around = line.starts_with('@') && line.ends_with(['{', '}']) && !line.ends_with("({");
        if !attached || around || line.starts_with("#!") {
            break;
        }
        at = up;
    }
    at
}

/// Every use of a private function now names the one kept.
fn redirect(project: &Project, kept: &Func, other: &Func, map: &Map, callee: &str, extra: &[String], names: &[(String, String)]) -> Result<Vec<Edit>, String> {
    let (text, tree) = (other.text, &other.text.tree);
    let source = &text.source;
    let script = matches!(tree.lang, Lang::TypeScript | Lang::JavaScript);
    let nested = tree.node(other.scope).kind == Kind::Function;
    let head = source[tree.node(other.anchor).start as usize..].trim_start();
    let hidden = nested || other.is(flag::PRIVATE) || script && other.held == Held::Free && !head.starts_with("export");
    if entry(other) {
        return Err("who has the object may ask for it".into());
    }
    if project.on_page(tree.lang, &other.name) {
        return Err("a page calls it by its name".into());
    }
    let straight = map.iter().enumerate().all(|(i, j)| i == *j) && kept.params.len() == other.params.len();
    if !hidden || !straight || tree.lang == Lang::Go && other.held == Held::Free && project.holding(&other.name).count() > 1 {
        return Err("it is used elsewhere".into());
    }
    // Another file may have its own of that name.
    let declares = |p: &str| other.held == Held::Free && project.unit(p).is_some_and(|u| u.functions.iter().any(|f| *f.name == *other.name && f.within.is_none()));
    if project.holding(&other.name).any(|p| p != text.path && !declares(p)) && !nested || !project.links().users(&text.path, &other.name).is_empty() {
        return Err("it is used elsewhere".into());
    }
    renamed(other, callee, extra, names)
}

/// The function goes, and each use of it in its file names `callee`, with `extra` after what it is given.
pub fn renamed(other: &Func, callee: &str, extra: &[String], names: &[(String, String)]) -> Result<Vec<Edit>, String> {
    let (text, tree) = (other.text, &other.text.tree);
    let source = &text.source;
    let gone = remove(other);
    let inside = gone.start..gone.end;
    let mut expected = words(&source[..gone.start]).chain(words(&source[gone.end..])).filter(|w| *w == other.name).count();
    let mut edits = vec![gone];
    let last = callee.rsplit(['.', '>', ':']).next().unwrap_or(callee);
    for id in 0..tree.nodes.len() as NodeId {
        let n = tree.node(id);
        if !matches!(n.kind, Kind::Name | Kind::Member) || tree.name(id) != other.name || inside.contains(&(n.start as usize)) {
            continue;
        }
        if (n.kind == Kind::Member) != (other.held != Held::Free) && !callee.eq(last) {
            return Err("another thing has its name".into());
        }
        let written = &source[n.start as usize..n.end as usize];
        if !written.ends_with(&other.name) || n.role == Role::Target {
            return Err("another thing has its name".into());
        }
        let above = text.parents[id as usize];
        let statement = &source[line_start(source, n.start as usize)..n.start as usize];
        if statement.contains("export") || matches!(tree.node(above).kind, Kind::ImportName | Kind::Entry) {
            return Err("it is used elsewhere".into());
        }
        let end = n.end as usize;
        edits.push(Edit { path: text.path.clone(), start: end - other.name.len(), end, text: last.to_owned() });
        if n.role == Role::Callee {
            edits.extend(named_edits(text, above, names)?);
        }
        if !extra.is_empty() {
            let call = tree.node(above);
            if n.role != Role::Callee || !source[..call.end as usize].ends_with(')') {
                return Err("it is given as a value".into());
            }
            let at = call.end as usize - 1;
            let more = extra.join(", ");
            let empty = tree.child(above, Role::Arg).is_none();
            let text_ = if empty { more } else { format!(", {more}") };
            // A trailing comma or an argument on its own line.
            if source[..at].trim_end().ends_with(',') || source[..at].ends_with(char::is_whitespace) {
                return Err("its calls are written on several lines".into());
            }
            if tree.with_role(above, Role::Arg).count() != other.params.len() {
                return Err("some calls leave parameters out".into());
            }
            edits.push(Edit { path: text.path.clone(), start: at, end: at, text: text_ });
        }
        expected = expected.checked_sub(1).ok_or("another thing has its name")?;
    }
    // Under the same name and with the same arguments, what a text says stays true.
    if expected > 0 && (last != other.name || !extra.is_empty()) {
        return Err("a comment or a text names it".into());
    }
    Ok(edits)
}
