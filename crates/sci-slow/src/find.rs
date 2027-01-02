//! Work a loop repeats and does not need to, with the change that avoids it.
//! Nothing here says the change is worth it: `grow` measures that.
use crate::edit::{fresh, Edits};
use crate::facts::{Cx, How, Repeat, Shape};
use crate::io::{self, Via};
use crate::search::{list_caller, search, Gives, Search};
use crate::size::{self, short, Level, Size};
use crate::trips;
use crate::words;
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum What {
    /// A list is walked at each turn to look for one value.
    Search,
    /// The first element of an array is removed, the others move.
    Front,
    /// A list or a map is copied to add to it.
    Copy,
    /// A text is copied to add to it.
    Text,
    /// A pattern is compiled at each turn.
    Compile,
    /// The same work with the same values, at each turn.
    Again,
    /// One query per element.
    Query,
    /// One row added per trip.
    Insert,
    /// One query per row, hidden behind a relation of its model.
    Relation,
    /// One commit per element.
    Commit,
    /// Requests that wait for one another.
    Wait,
}

#[derive(Clone, Debug)]
pub struct Cand {
    pub what: What,
    /// The costly expression.
    pub at: NodeId,
    /// The loop the work is taken out of.
    pub turn: Repeat,
    /// Turns, and length of what is walked at each one.
    pub sizes: Vec<Size>,
    pub edits: Edits,
    /// What the code does now, and what the change does.
    pub now: String,
    pub then: String,
    /// Holds the change true when the file alone cannot say.
    pub provided: Option<String>,
    /// The call in the loop, when the costly expression is in the called function.
    pub through: Option<NodeId>,
    /// The list that becomes a set.
    pub sized: Option<String>,
    /// Why the cost is there but not worth a line.
    pub minor: Option<&'static str>,
}

pub fn candidates(cx: &Cx) -> Vec<Cand> {
    let mut out = Vec::new();
    for id in 0..cx.t.nodes.len() as NodeId {
        let kind = cx.kind(id);
        if !matches!(kind, Kind::Binary | Kind::Call | Kind::Assign | Kind::Let | Kind::Loop | Kind::Comp | Kind::Map | Kind::List | Kind::Member | Kind::Unary) || cx.held(id) {
            continue;
        }
        let repeats = cx.repeats(id);
        if repeats.is_empty() {
            out.extend(crate::hoist::hoisted(cx, id));
            continue;
        }
        let c = searched(cx, id, &repeats)
            .or_else(|| front(cx, id, &repeats))
            .or_else(|| copied(cx, id, &repeats))
            .or_else(|| text(cx, id, &repeats))
            .or_else(|| query(cx, id, &repeats))
            .or_else(|| trips::commit(cx, id, &repeats))
            .or_else(|| trips::relation(cx, id, &repeats))
            .or_else(|| trips::hung(cx, id, &repeats))
            .or_else(|| trips::through(cx, id, &repeats))
            .or_else(|| trips::method(cx, id, &repeats))
            .or_else(|| trips::wait(cx, id, &repeats))
            .or_else(|| again(cx, id, &repeats));
        out.extend(c.filter(|c| !once(cx, id, &c.turn)));
    }
    out
}

/// Several searches of one container in one function are one finding, at the
/// first line, with the others named in it. The fix is kept whole. Each comes
/// with the places it was made of, for when the whole cannot be checked.
pub fn together(cx: &Cx, all: &[Cand]) -> Vec<(Cand, Vec<Cand>)> {
    let mut seen: Vec<(NodeId, String, usize)> = Vec::new();
    let mut out: Vec<(Cand, Vec<Cand>)> = Vec::new();
    for c in all {
        let list = (c.what == What::Search).then(|| search(cx, c.at)).flatten().map(|s| s.list);
        let Some(list) = list else {
            out.push((c.clone(), Vec::new()));
            continue;
        };
        let home = cx.home(c.at);
        let container = cx.place(list).unwrap_or_else(|| short(cx.text(list)));
        let Some(j) = seen.iter().find(|(h, k, _)| *h == home && *k == container).map(|e| e.2) else {
            seen.push((home, container, out.len()));
            out.push((c.clone(), Vec::new()));
            continue;
        };
        let (whole, parts) = &mut out[j];
        if parts.is_empty() {
            parts.push(whole.clone());
        }
        parts.push(c.clone());
        let (first, line) = (cx.line(cx.t.node(whole.at).start), cx.line(cx.t.node(c.at).start));
        whole.now += &if line == first { ", and again on the same line".to_owned() } else { format!(", and at line {line}") };
        for e in &c.edits.0 {
            if !whole.edits.0.contains(e) {
                whole.edits.0.push(e.clone());
            }
        }
        if let (Some(a), Some(b)) = (&whole.provided, &c.provided) {
            if a != b {
                whole.provided = Some(format!("{a}; {b}"));
            }
        }
    }
    out
}

/// Is `id` on a path that leaves the loop? Then it runs once.
fn once(cx: &Cx, id: NodeId, turn: &Repeat) -> bool {
    let t = cx.t;
    for p in cx.above(id) {
        if p == turn.node {
            return false;
        }
        match cx.kind(p) {
            Kind::Throw | Kind::Assert => return true,
            Kind::Block => {
                let last = t.children(p).last();
                let leaves = last.is_some_and(|l| match cx.kind(l) {
                    Kind::Throw | Kind::Break => true,
                    // The end of a lambda is only the end of its turn.
                    Kind::Return => !matches!(cx.kind(cx.up[p as usize]), Kind::Function) && cx.kind(turn.node) == Kind::Loop,
                    _ => false,
                });
                if leaves {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// The outermost of `repeats`, from the inside, through which `expr` keeps its value.
fn outermost(cx: &Cx, expr: NodeId, repeats: &[Repeat]) -> usize {
    repeats.iter().take_while(|r| cx.stable(expr, r)).count()
}

/// The loop, and a statement before which something can be computed once.
fn anchor(cx: &Cx, repeats: &[Repeat], reach: usize) -> Option<(Repeat, NodeId)> {
    for r in repeats[..reach].iter().rev() {
        let at = cx.statement(r.node)?;
        // The place must be outside this loop and inside whatever else gives the values.
        let outside = r.body.iter().all(|b| !b.contains(&at)) || cx.kind(r.node) != Kind::Loop && at <= r.node;
        let same = repeats.iter().skip(reach).all(|o| o.body.iter().all(|b| !b.contains(&r.node) || b.contains(&at)));
        if outside && same {
            return Some((r.clone(), at));
        }
    }
    None
}

fn over(cx: &Cx, r: &Repeat) -> String {
    r.over.map_or_else(|| "the loop".into(), |o| if size::number(cx.text(o)) { "the loop".into() } else { format!("the loop over `{}`", short(cx.text(o))) })
}

/// The type a set or a map built for `s` would hold as its keys, as written.
fn key_type(cx: &Cx, s: &Search) -> Option<String> {
    if let Some((_, k)) = &s.key {
        return cx.written_type(*k);
    }
    if let Some(w) = cx.written_type(s.what) {
        return Some(w);
    }
    cx.written_type(s.list)
        .and_then(|w| crate::facts::element_of(&w, cx.t.lang))
        .or_else(|| words::element(cx, s.list))
}

/// Is `head` a type this file declares?
fn project_type(cx: &Cx, head: &str) -> bool {
    let t = cx.t;
    (0..t.nodes.len() as NodeId).any(|n| cx.kind(n) == Kind::Class && crate::facts::type_head(t.name(n)) == head)
}

/// Whether this file gives `head` a `Hash` derive or impl, by its text.
fn rust_hash(cx: &Cx, head: &str) -> bool {
    let src = cx.src;
    for decl in ["struct ", "enum ", "union "] {
        let needle = format!("{decl}{head}");
        let mut at = 0;
        while let Some(i) = src[at..].find(&needle).map(|i| i + at) {
            let window = &src[src.floor_char_boundary(i.saturating_sub(600))..i];
            if let Some(d) = window.rfind("#[derive") {
                let seg = &window[d..];
                if seg.contains(']') && seg.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|w| w == "Hash") && !seg.contains("struct") && !seg.contains("enum") && !seg.contains("impl") {
                    return true;
                }
            }
            at = i + needle.len();
        }
    }
    let mut at = 0;
    while let Some(i) = src[at..].find("impl").map(|i| i + at) {
        let seg = &src[i..src.floor_char_boundary((i + 160).min(src.len()))];
        let header = seg.split('{').next().unwrap_or(seg);
        if header.contains("Hash") && header.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|w| w == head) {
            return true;
        }
        at = i + 4;
    }
    false
}

/// Whether this file gives `head` a `Hashable` conformance, by its text.
fn swift_hashable(cx: &Cx, head: &str) -> bool {
    let t = cx.t;
    for n in 0..t.nodes.len() as NodeId {
        if cx.kind(n) != Kind::Class || crate::facts::type_head(t.name(n)) != head {
            continue;
        }
        let text = cx.text(n);
        let header = text.split('{').next().unwrap_or(text);
        if header.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|w| w == "Hashable") {
            return true;
        }
    }
    let src = cx.src;
    let mut at = 0;
    while let Some(i) = src[at..].find(&format!("extension {head}")).map(|i| i + at) {
        let seg = &src[i..src.floor_char_boundary((i + 160).min(src.len()))];
        if seg.split('{').next().unwrap_or(seg).contains("Hashable") {
            return true;
        }
        at = i + 1;
    }
    false
}

/// Whether a value of the written type `ty` cannot be put in a set: a Rust
/// float, a type of the project with no `Hash` or `Hashable`, a Python
/// list, dict, set or array, a Go slice, map or function.
fn unputtable(cx: &Cx, ty: &str) -> bool {
    let head = crate::facts::type_head(ty);
    match cx.t.lang {
        Lang::Rust => matches!(head.as_str(), "f32" | "f64") || project_type(cx, &head) && !rust_hash(cx, &head),
        Lang::Swift => project_type(cx, &head) && !swift_hashable(cx, &head),
        Lang::Python => matches!(head.as_str(), "list" | "dict" | "set") || ty.to_ascii_lowercase().contains("ndarray"),
        Lang::Go => {
            let s = ty.trim().trim_start_matches(['&', '*', ' ']);
            s.starts_with("[]") || s.starts_with("map[") || s.starts_with("func")
        }
        _ => false,
    }
}

/// The written type a set for `s` would hold, when it cannot be put in one.
fn bad_key(cx: &Cx, s: &Search) -> Option<String> {
    if object_searched(cx, s) {
        return Some(key_type(cx, s).unwrap_or_default());
    }
    let ty = key_type(cx, s);
    if let Some(ty) = &ty {
        if unputtable(cx, ty) {
            return Some(ty.clone());
        }
    }
    if cx.t.lang == Lang::Python {
        let at = s.key.as_ref().map_or(s.what, |(_, k)| *k);
        if matches!(cx.shape(at), Shape::List | Shape::Set | Shape::Map) {
            return Some(ty.unwrap_or_default());
        }
    }
    None
}

/// What to do instead of a set, when the language has an answer for it.
fn float_advice(lang: Lang, ty: &str) -> String {
    let head = crate::facts::type_head(ty);
    if lang == Lang::Rust && matches!(head.as_str(), "f32" | "f64") {
        format!("`{head}` cannot be put in a set: keep it sorted and use `binary_search`, if it is long")
    } else {
        String::new()
    }
}

fn searched(cx: &Cx, id: NodeId, repeats: &[Repeat]) -> Option<Cand> {
    let s = search(cx, id)?;
    // `any(…)` written inside a larger search is seen from the outside.
    let name = short(cx.text(s.list));
    let reach = outermost(cx, s.list, repeats);
    if reach == 0 {
        return seen(cx, &s, repeats);
    }
    // The value must change, or the whole search is the same each time.
    if cx.stable(s.what, &repeats[0]) && reach == 1 {
        return None;
    }
    let (turn, at) = anchor(cx, repeats, reach)?;
    let bad = bad_key(cx, &s);
    // A key that calls something else may answer differently later.
    let mut edits = Edits::default();
    if bad.is_none() {
        let l = words::lookup(cx, &s, &mut edits)?;
        edits.before(cx, at, &l.build);
        if s.looped && cx.t.lang == Lang::Go || s.whole != s.list || s.looped {
            edits.replace(cx, s.whole, l.used);
        }
    }
    let turns = size::turns(cx, &turn);
    let now = match s.gives {
        Gives::Items => format!("`{name}` is walked from end to end to keep what matches `{}`, at each turn of {}", short(cx.text(s.what)), over(cx, &turn)),
        _ => format!("`{name}` is searched from the start for `{}`, at each turn of {}", short(cx.text(s.what)), over(cx, &turn)),
    };
    let now = match list_caller(cx, s.list) {
        Some(by) => format!("{now}. `{by}` passes a list there"),
        None => now,
    };
    let (then, provided) = match &bad {
        // Objects cannot be put in a set of texts or numbers: told, with
        // `SplObjectStorage` only for a strict search, and no other advice.
        Some(ty) if object_searched(cx, &s) => {
            let then = if strict_search(cx, &s) { "an `SplObjectStorage` built once answers directly".to_owned() } else { float_advice(cx.t.lang, ty) };
            (then, None)
        }
        // The keys cannot be put in a set: the place is told, with no set
        // advice and no fix that would not compile.
        Some(ty) => (float_advice(cx.t.lang, ty), None),
        None => {
            let then = match s.gives {
                // The list may be another at each turn of a loop further out.
                Gives::Found if reach < repeats.len() => "a set kept beside, filled when the list is, answers directly".to_owned(),
                Gives::Found => "a set built once answers directly".to_owned(),
                Gives::Item => "a map built once gives the element directly".to_owned(),
                _ => "grouped once by that key, each turn reads only what matches".to_owned(),
            };
            (then, provided_for(cx, &s))
        }
    };
    Some(Cand {
        what: What::Search,
        at: id,
        turn,
        sizes: vec![turns, size::size(cx, s.list)],
        edits,
        now,
        then,
        provided,
        through: None,
        sized: None,
        minor: None,
    })
}

/// What is searched is an object: a set of numbers or texts cannot hold it.
fn object_searched(cx: &Cx, s: &Search) -> bool {
    if cx.t.lang != Lang::Php {
        return false;
    }
    let t = cx.t;
    let what = cx.bare(s.what);
    if cx.kind(what) == Kind::This || cx.text(what) == "$this" || t.node(what).is(flag::NEW) {
        return true;
    }
    // An enum case: `Suit::Hearts`.
    if cx.kind(what) == Kind::Member {
        if let Some(o) = t.child(what, Role::Object) {
            let cls = cx.text(o).trim().trim_start_matches('\\');
            if (0..t.nodes.len() as NodeId).any(|n| cx.kind(n) == Kind::Class && t.node(n).op == Op::Enum && t.name(n) == cls) {
                return true;
            }
        }
    }
    key_type(cx, s).is_some_and(|ty| {
        let head = crate::facts::type_head(&ty);
        head == "object" || (head.chars().next().is_some_and(|c| c.is_uppercase()) && project_type(cx, &head))
    })
}

/// `in_array(..., true)`: only the same object itself answers then.
fn strict_search(cx: &Cx, s: &Search) -> bool {
    cx.t.lang == Lang::Php && cx.called(s.whole).is_some_and(|c| c.name == "in_array" && c.args.get(2).is_some_and(|a| cx.text(*a).trim() == "true"))
}

/// What a set needs of the values searched, said plainly when it is not known.
fn provided_for(cx: &Cx, s: &Search) -> Option<String> {
    if strict_search(cx, s) {
        let unknown = key_type(cx, s).is_none_or(|ty| ty.to_ascii_lowercase().contains("mixed") || ty.contains('|'));
        if unknown {
            return Some(format!("`{}`: if all are texts, or all are numbers", short(cx.text(s.what))));
        }
    }
    hashable(cx.t.lang).map(|h| format!("`{}` {h}", short(cx.text(s.what))))
}

fn hashable(lang: Lang) -> Option<&'static str> {
    match lang {
        Lang::Python => Some("must be hashable"),
        Lang::Php => Some("must be a number or a string"),
        Lang::Swift => Some("must conform to `Hashable`"),
        Lang::Rust => Some("must implement `Hash` and `Eq`"),
        Lang::Cpp => Some("must have a `std::hash`"),
        _ => None,
    }
}

const APPEND: &[&str] = &["append", "push", "Add", "add", "<<", "push_back", "emplace_back"];

/// The value added by a statement that adds to a list, and the nodes to change.
fn added(cx: &Cx, id: NodeId, place: &str) -> Option<NodeId> {
    let t = cx.t;
    match cx.kind(id) {
        Kind::Binary if t.node(id).op == Op::Shl => t.child(id, Role::Right),
        Kind::Call => {
            let c = cx.called(id)?;
            (APPEND.contains(&c.name) && c.args.len() == 1 && cx.place(c.recv?)? == place).then(|| c.args[0])
        }
        Kind::Assign => {
            let target = t.child(id, Role::Target)?;
            let v = t.child(id, Role::Value)?;
            if cx.kind(target) == Kind::Index && t.child(target, Role::Index).is_none() {
                return Some(v);
            }
            let c = cx.called(v)?;
            (t.lang == Lang::Go && c.name == "append" && c.args.len() == 2 && cx.place(c.args[0])? == place && cx.kind(c.args[1]) != Kind::Spread).then(|| c.args[1])
        }
        _ => None,
    }
}

/// `if x not in seen: seen.append(x)`, `seen` made before the loop.
fn seen(cx: &Cx, s: &Search, repeats: &[Repeat]) -> Option<Cand> {
    let t = cx.t;
    if s.key.is_some() || s.gives != Gives::Found {
        return None;
    }
    let place = cx.place(s.list)?;
    if place.contains('.') {
        return None;
    }
    let defs = cx.defs(s.list);
    let made: Vec<_> = defs.iter().filter(|d| d.how != How::Set || !d.value.is_some_and(|v| cx.called(v).is_some_and(|c| c.name == "append" && t.lang == Lang::Go))).collect();
    let [init] = made[..] else { return None };
    if init.how != How::Set || cx.home(init.node) != cx.home(s.whole) {
        return None;
    }
    // The loops it lives through.
    let reach = repeats.iter().take_while(|r| r.body.iter().all(|b| !b.contains(&init.node))).count();
    if reach == 0 {
        return None;
    }
    let turn = repeats[reach - 1].clone();
    let home = cx.home(s.whole);
    let changes: Vec<NodeId> = cx.changes(&place, &t.subtree(home), true).into_iter().filter(|c| *c != init.node).collect();
    let adds: Vec<(NodeId, NodeId)> = changes.iter().filter_map(|c| Some((*c, added(cx, *c, &place)?))).collect();
    let grows = adds.iter().any(|(c, _)| turn.body.iter().any(|b| b.contains(c)));
    // Given to a function it may change, or changed otherwise: the copy would lie.
    let given = |c: NodeId| cx.kind(c) == Kind::Call && adds.iter().any(|a| t.subtree(c).contains(&a.0));
    if !grows || changes.iter().any(|c| !adds.iter().any(|a| a.0 == *c) && !given(*c)) {
        return None;
    }
    // The elements cannot be put in a set: told, with no set advice.
    if let Some(ty) = bad_key(cx, s) {
        let list = short(cx.text(s.list));
        return Some(Cand {
            what: What::Search,
            at: s.whole,
            sizes: vec![size::turns(cx, &turn), size::size(cx, s.list)],
            now: format!("`{list}` grows in {} and is searched from the start at each turn", over(cx, &turn)),
            then: float_advice(t.lang, &ty),
            turn,
            edits: Edits::default(),
            provided: None,
            through: None,
            sized: None,
            minor: None,
        });
    }
    let mut edits = Edits::default();
    // Every search of this list in the function.
    let mut tests = Vec::new();
    for n in t.subtree(home) {
        if let Some(o) = search(cx, n).filter(|o| o.key.is_none() && o.gives == Gives::Found && cx.place(o.list).as_deref() == Some(&place)) {
            tests.push(o);
        }
    }
    // `!xs.includes(x)` is found once; `xs.indexOf(x) < 0` too.
    let vars = cx.vars(home);
    let uses = vars.get(&place)?.uses.iter().filter(|u| !t.subtree(init.node).contains(u)).count();
    // `seen.len()` answers the same on a set that got each value once.
    let mut measured = 0;
    for u in vars.get(&place)?.uses.iter().filter(|u| !t.subtree(init.node).contains(u)) {
        let p = cx.up[*u as usize];
        let sized = |n: &str| matches!(n, "len" | "count" | "size" | "Count" | "length" | "is_empty" | "empty?" | "empty" | "isEmpty" | "isNotEmpty");
        let on = cx.kind(p) == Kind::Member && t.node(*u).role == Role::Object && sized(t.name(p));
        if on || cx.kind(p) == Kind::Call && t.node(*u).role == Role::Arg && cx.called(p).is_some_and(|c| c.recv.is_none() && matches!(c.name, "len" | "count")) {
            measured += 1;
            if on && matches!(t.lang, Lang::JavaScript | Lang::TypeScript) {
                let end = t.node(p).end as usize;
                edits.span(end - t.name(p).len(), end, "size");
            }
        }
    }
    let told: usize = measured + tests.len() + adds.iter().map(|(c, _)| t.subtree(*c).filter(|n| cx.kind(*n) == Kind::Name && t.name(*n) == place).count()).sum::<usize>();
    let alone = uses == told;
    if !alone {
        edits = Edits::default();
    }
    let value = init.value;
    let empty = value.is_none_or(|v| t.children(v).all(|c| cx.kind(c) == Kind::Type) && cx.kind(v) != Kind::Name || cx.called(v).is_some_and(|c| c.args.is_empty() || matches!(c.name, "make" | "with_capacity")));
    let e = words::element(cx, s.list);
    let (n, set_init) = if alone && empty { (place.clone(), true) } else { (fresh(cx, &place, "set").trim_start_matches('$').to_owned(), false) };
    let stmt = init.node;
    let fill = (!empty).then(|| format!("{}{place}", if t.lang == Lang::Php { "$" } else { "" }));
    let from = fill.as_deref().unwrap_or("");
    let line = match t.lang {
        Lang::Python => format!("{n} = set({from})"),
        Lang::JavaScript => format!("const {n} = new Set({from});"),
        Lang::TypeScript => format!("const {n} = new Set{}({from});", e.as_ref().map(|e| format!("<{e}>")).unwrap_or_default()),
        Lang::Go if empty => format!("{n} := make(map[{}]bool)", e?),
        Lang::Php => if empty { format!("${n} = [];") } else { format!("${n} = array_flip({from});") },
        Lang::Ruby => if empty { format!("{n} = Set.new") } else { format!("{n} = {from}.to_set") },
        Lang::CSharp => format!("var {n} = new HashSet<{}>({from});", e?),
        Lang::Java => format!("{}<{}> {n} = new {}<>({from});", words::jvm(cx, "java.util.Set"), e?, words::jvm(cx, "java.util.HashSet")),
        Lang::Kotlin => if empty { format!("val {n} = mutableSetOf<{}>()", e?) } else { format!("val {n} = {from}.toHashSet()") },
        Lang::Swift if empty => format!("var {n} = Set<{}>()", e?),
        Lang::Swift => format!("var {n} = Set({from})"),
        Lang::Rust if empty => format!("let mut {n}: std::collections::HashSet<{}> = std::collections::HashSet::new();", e.unwrap_or_else(|| "_".into())),
        Lang::Cpp if empty => format!("std::unordered_set<{}> {n};", e?),
        _ => return None,
    };
    let line = line.as_str();
    if set_init {
        edits.replace(cx, stmt, if cx.text(stmt).ends_with(';') { line.to_owned() } else { line.trim_end_matches(';').to_owned() });
    } else {
        edits.after(cx, stmt, line)?;
    }
    for o in &tests {
        let what = cx.text(o.what);
        let not = if o.negated { "!" } else { "" };
        let text = match t.lang {
            Lang::Python => format!("{what} {}in {n}", if o.negated { "not " } else { "" }),
            Lang::JavaScript | Lang::TypeScript => format!("{not}{n}.has({what})"),
            Lang::Go => format!("{not}{n}[{what}]"),
            Lang::Php => format!("{not}isset(${n}[{what}])"),
            Lang::Ruby => format!("{not}{n}.include?({what})"),
            Lang::Swift => format!("{not}{n}.contains({what})"),
            Lang::CSharp => format!("{not}{n}.Contains({what})"),
            Lang::Cpp => format!("{n}.count({what}) {} 0", if o.negated { "==" } else { "!=" }),
            Lang::Kotlin if cx.kind(o.whole) == Kind::Binary => format!("{what} {}in {n}", if o.negated { "!" } else { "" }),
            Lang::Java | Lang::Kotlin => format!("{not}{n}.contains({what})"),
            _ => continue,
        };
        edits.replace(cx, o.whole, text);
    }
    for (c, x) in &adds {
        let x = cx.text(*x);
        let end = if cx.text(*c).ends_with(';') { ";" } else { "" };
        let text = match t.lang {
            Lang::Python => format!("{n}.add({x})"),
            Lang::JavaScript | Lang::TypeScript | Lang::Java | Lang::Kotlin => format!("{n}.add({x})"),
            Lang::Go => format!("{n}[{x}] = true"),
            Lang::Php => format!("${n}[{x}] = true"),
            Lang::Ruby => format!("{n} << {x}"),
            Lang::CSharp => format!("{n}.Add({x})"),
            Lang::Swift | Lang::Rust | Lang::Cpp => format!("{n}.insert({x})"),
            Lang::C => return None,
        };
        if set_init {
            edits.replace(cx, *c, text + end);
        } else {
            let stop = if matches!(t.lang, Lang::Python | Lang::Ruby | Lang::Go | Lang::Kotlin | Lang::Swift) { "" } else { ";" };
            let at = cx.statement(*c)?;
            // `seen << x unless …`: the addition is not a statement of its own.
            (cx.text(at).trim_end_matches(';') == cx.text(*c).trim_end_matches(';')).then_some(())?;
            // The list takes the value: only a copy can go to the set too.
            if t.lang == Lang::Rust && !(x.ends_with(".clone()") || x.ends_with(".to_string()") || x.starts_with(['&', '"'])) {
                return None;
            }
            edits.after(cx, at, &format!("{text}{stop}"))?;
        }
    }
    let list = short(cx.text(s.list));
    let grown = size::size(cx, s.list);
    Some(Cand {
        what: What::Search,
        at: s.whole,
        sizes: vec![size::turns(cx, &turn), grown],
        now: format!("`{list}` grows in {} and is searched from the start at each turn", over(cx, &turn)),
        then: if set_init { format!("a set in place of the list `{list}`") } else { format!("a set kept beside `{list}` answers directly") },
        turn,
        edits,
        provided: provided_for(cx, s),
        through: None,
        sized: set_init.then(|| place.clone()),
        minor: None,
    })
}

/// `queue.pop(0)` until it is empty.
fn front(cx: &Cx, id: NodeId, repeats: &[Repeat]) -> Option<Cand> {
    let t = cx.t;
    let c = cx.called(id)?;
    let zero = |a: Option<&NodeId>| a.is_some_and(|a| cx.text(*a) == "0");
    let (list, new) = match (t.lang, c.recv, c.name) {
        (Lang::Python, Some(r), "pop") if c.args.len() == 1 && zero(c.args.first()) => (r, ".popleft()"),
        (Lang::JavaScript | Lang::TypeScript, Some(r), "shift") if c.args.is_empty() => (r, ""),
        (Lang::Rust, Some(r), "remove") if zero(c.args.first()) => (r, ".pop_front().unwrap()"),
        (Lang::Php, None, "array_shift") => (*c.args.first()?, ""),
        (Lang::CSharp, Some(r), "RemoveAt") if zero(c.args.first()) => (r, ".Dequeue()"),
        (Lang::Java, Some(r), "remove") if zero(c.args.first()) => (r, ".removeFirst()"),
        (Lang::Kotlin, Some(r), "removeAt") if zero(c.args.first()) => (r, ""),
        (Lang::Kotlin, Some(r), "removeFirst") if c.args.is_empty() => (r, ""),
        (Lang::Swift, Some(r), "removeFirst") if c.args.is_empty() => (r, ""),
        (Lang::Swift, Some(r), "remove") if zero(c.args.first()) => (r, ""),
        _ => return None,
    };
    let place = cx.place(list)?;
    let defs = cx.defs(list);
    let [init] = defs[..] else { return None };
    let value = init.value?;
    if place.contains('.') || init.how != How::Set || cx.home(init.node) != cx.home(id) || cx.shape(list) != Shape::List {
        return None;
    }
    let reach = repeats.iter().take_while(|r| r.body.iter().all(|b| !b.contains(&init.node))).count();
    let turn = repeats[..reach].last()?.clone();
    // Every use must still work on the new structure.
    let home = cx.home(id);
    let vars = cx.vars(home);
    let mut edits = Edits::default();
    let cursor = fresh(cx, &place, "head");
    let mut fed = false;
    for u in vars.get(&place)?.uses.iter().filter(|u| !t.subtree(init.node).contains(u)) {
        let p = cx.up[*u as usize];
        let call = cx.up[p as usize];
        let method = (cx.kind(p) == Kind::Member && t.node(p).role == Role::Callee).then(|| t.name(p));
        let tested = t.node(*u).role == Role::Cond || cx.kind(p) == Kind::Unary && t.node(p).op == Op::Not;
        match (t.lang, method) {
            (Lang::Python, Some("append" | "extend")) => fed = true,
            (Lang::Python, Some("pop")) if cx.called(call).is_some_and(|c| c.args.is_empty() || zero(c.args.first())) => {
                if cx.called(call).is_some_and(|c| c.args.len() == 1) {
                    let start = t.node(*u).end as usize;
                    edits.span(start, t.node(call).end as usize, new);
                }
            }
            (Lang::Python, None) if tested || cx.called(p).is_some_and(|c| c.name == "len") || t.node(*u).role == Role::Right && matches!(t.node(p).op, Op::In | Op::NotIn) => {}
            (Lang::Python, Some("insert")) if cx.called(call).is_some_and(|c| zero(c.args.first()) && c.args.len() == 2) => {
                let x = cx.called(call)?.args[1];
                edits.replace(cx, call, format!("{}.appendleft({})", cx.text(*u), cx.text(x)));
            }
            (Lang::JavaScript | Lang::TypeScript, Some("push")) => fed = true,
            (Lang::JavaScript | Lang::TypeScript, Some("shift")) => edits.replace(cx, call, format!("{place}[{cursor}++]")),
            (Lang::JavaScript | Lang::TypeScript, None) if t.name(p) == "length" => {
                let cond = cx.above(p).find(|a| t.node(*a).role == Role::Cond).filter(|_| cx.repeats(p).iter().any(|r| r.node == turn.node))?;
                let text = cx.text(cond).replace(' ', "");
                let len = format!("{place}.length");
                if text == len || text == format!("{len}>0") || text == format!("{len}!==0") {
                    edits.replace(cx, cond, format!("{cursor} < {len}"));
                } else {
                    return None;
                }
            }
            (Lang::Rust, Some("push")) => {
                fed = true;
                let m = t.node(p);
                edits.span(m.end as usize - 4, m.end as usize, "push_back");
            }
            (Lang::Rust, Some("remove")) if cx.called(call).is_some_and(|c| zero(c.args.first())) => {
                edits.span(t.node(*u).end as usize, t.node(call).end as usize, new);
            }
            (Lang::Rust, Some("is_empty" | "len")) => {}
            (Lang::Java, Some("add" | "addAll")) => fed = true,
            (Lang::Java, Some("remove")) if cx.called(call).is_some_and(|c| zero(c.args.first())) => edits.span(t.node(*u).end as usize, t.node(call).end as usize, new),
            (Lang::Java, Some("isEmpty" | "size")) => {}
            // This one is a list too: the rest of the function reads it as before.
            (Lang::Kotlin, m) => fed |= matches!(m, Some("add" | "addAll")) || t.node(p).op == Op::Add,
            (Lang::Swift, Some("append")) => fed = true,
            // `let next = queue.removeFirst()`
            (Lang::Swift, Some("removeFirst" | "remove")) => {
                let line = cx.up[call as usize];
                (matches!(cx.kind(line), Kind::Let | Kind::Assign) && cx.statement(call) == Some(line)).then_some(())?;
                edits.replace(cx, call, format!("{place}[{cursor}]"));
                edits.after(cx, line, &format!("{cursor} += 1"))?;
            }
            (Lang::Swift, None) if t.name(p) == "isEmpty" && cx.repeats(p).iter().any(|r| r.node == turn.node) => match cx.kind(call) {
                Kind::Unary if t.node(call).op == Op::Not => edits.replace(cx, call, format!("{cursor} < {place}.count")),
                _ => edits.replace(cx, p, format!("({cursor} == {place}.count)")),
            },
            _ => return None,
        }
    }
    let text = cx.text(value);
    let then = match t.lang {
        Lang::Python => {
            let deque = words::need_deque(cx, &mut edits);
            edits.replace(cx, value, if text == "[]" { format!("{deque}()") } else { format!("{deque}({text})") });
            "a `deque` removes its first element without moving the others"
        }
        Lang::JavaScript | Lang::TypeScript => {
            edits.before(cx, cx.statement(turn.node)?, &format!("let {cursor} = 0;"));
            "an index moves forward instead of the elements"
        }
        Lang::Swift => {
            edits.before(cx, cx.statement(turn.node)?, &format!("var {cursor} = 0"));
            "an index moves forward instead of the elements"
        }
        Lang::Rust => {
            if let Some(ty) = init.ty {
                edits.replace(cx, ty, cx.text(ty).replacen("Vec<", "std::collections::VecDeque<", 1));
            }
            edits.replace(cx, value, format!("std::collections::VecDeque::from({text})"));
            "a `VecDeque` removes its first element without moving the others"
        }
        Lang::Java => {
            let deque = words::jvm(cx, "java.util.ArrayDeque");
            let ty = init.ty?;
            let c = cx.called(value).filter(|c| c.name == "ArrayList" && t.node(value).is(flag::NEW))?;
            if cx.text(ty) != "var" {
                let args = cx.text(ty).find('<').map_or("", |i| &cx.text(ty)[i..]);
                edits.replace(cx, ty, format!("{deque}{args}"));
            }
            let given = c.args.first().map_or("", |a| cx.text(*a));
            edits.replace(cx, value, format!("new {deque}<>({given})"));
            "an `ArrayDeque` removes its first element without moving the others"
        }
        Lang::Kotlin => {
            let c = cx.called(value)?;
            let given = match (c.name, c.recv) {
                ("mutableListOf" | "arrayListOf", None) if c.args.is_empty() => String::new(),
                ("mutableListOf" | "arrayListOf", None) => format!("listOf({})", c.args.iter().map(|a| cx.text(*a)).collect::<Vec<_>>().join(", ")),
                ("toMutableList", Some(r)) => cx.text(r).to_owned(),
                _ => return None,
            };
            let of = t.child(value, Role::Type).map_or(String::new(), |ty| format!("<{}>", cx.text(ty)));
            edits.replace(cx, value, format!("ArrayDeque{of}({given})"));
            "an `ArrayDeque` removes its first element without moving the others"
        }
        _ => return None,
    };
    let mut s = size::size(cx, list);
    if fed && s.level < Level::Many {
        s = Size { level: Level::Unknown, why: format!("`{place}` grows while it is read"), part: false };
    }
    Some(Cand {
        what: What::Front,
        at: id,
        sizes: vec![s],
        now: format!("each removal of the first element of `{place}` moves all the others"),
        then: then.into(),
        turn,
        edits,
        provided: None,
        through: None,
        sized: None,
        minor: None,
    })
}

/// Functions that glue a list of pieces into a new object.
const GLUE: &[&str] = &[
    "pd.concat", "pandas.concat", "np.concatenate", "numpy.concatenate", "np.vstack", "np.hstack", "np.append", "torch.cat", "torch.concat", "tf.concat", "np.row_stack", "np.column_stack", "jnp.concatenate", "pl.concat",
];

/// `acc = [...acc, x]`: a copy of all to add one.
fn copied(cx: &Cx, id: NodeId, repeats: &[Repeat]) -> Option<Cand> {
    let t = cx.t;
    let stmt = id;
    if !matches!(cx.kind(id), Kind::Assign) {
        return reduced(cx, id, repeats);
    }
    let target = t.child(id, Role::Target)?;
    let value = cx.bare(t.child(id, Role::Value)?);
    (cx.kind(target) == Kind::Name && t.with_role(id, Role::Target).count() == 1).then_some(())?;
    let place = cx.place(target)?;
    let acc = |n: NodeId| cx.place(n).as_deref() == Some(&place);
    let defs = cx.defs(target);
    let init = defs.iter().find(|d| d.node != id && d.how == How::Set && d.value.is_some())?;
    let reach = repeats.iter().take_while(|r| r.body.iter().all(|b| !defs.iter().any(|d| d.node != id && b.contains(&d.node)))).count();
    let turn = repeats[..reach].last()?.clone();
    if cx.home(init.node) != cx.home(id) || defs.iter().any(|d| d.how == How::Param) || cx.kind(turn.node) != Kind::Loop {
        return None;
    }
    // Read elsewhere in the loop, the copies may each be kept.
    let home = cx.home(id);
    let vars = cx.vars(home);
    let mut kept = false;
    let mut read = false;
    for u in vars.get(&place)?.uses.iter().filter(|u| turn.body.iter().any(|b| b.contains(u)) && !t.subtree(id).contains(u)) {
        let p = cx.up[*u as usize];
        let look = cx.kind(p) == Kind::Index && t.node(*u).role == Role::Object
            || cx.kind(p) == Kind::Member && (t.node(p).role != Role::Callee || matches!(t.name(p), "has" | "includes" | "get" | "some" | "find" | "include?" | "key?"))
            || matches!(t.node(p).op, Op::In | Op::NotIn)
            || cx.called(p).is_some_and(|c| matches!(c.name, "len" | "count" | "isset"));
        read = true;
        kept |= !look;
    }
    if kept {
        return None;
    }
    let mut edits = Edits::default();
    let full = cx.full(value).unwrap_or_default();
    let add = if t.lang == Lang::Python && GLUE.contains(&full.as_str()) {
        // The pieces wait in a list, glued once.
        if read {
            return None;
        }
        let c = cx.called(value)?;
        let first = *c.args.first()?;
        let parts = fresh(cx, &place, "parts");
        let (new, once) = if matches!(cx.kind(first), Kind::List | Kind::Tuple) {
            let items: Vec<NodeId> = t.children(first).collect();
            let [a, b] = items[..] else { return None };
            (acc(a)).then_some(())?;
            let n = t.node(first);
            let v = t.node(value);
            (b, format!("{}{parts}{}", &cx.src[v.start as usize..n.start as usize], &cx.src[n.end as usize..v.end as usize]))
        } else if full.ends_with("append") && c.args.len() >= 2 && acc(first) {
            (c.args[1], format!("{}concatenate([np.atleast_1d(p) for p in {parts}])", &full[..full.len() - 6]))
        } else {
            return None;
        };
        let at = cx.statement(turn.node)?;
        edits.replace(cx, id, format!("{parts}.append({})", cx.text(new)));
        edits.before(cx, at, &format!("{parts} = [{place}]"));
        edits.after(cx, at, &format!("{place} = {once}"))?;
        String::new()
    } else {
        match (t.lang, cx.kind(value)) {
            (Lang::JavaScript | Lang::TypeScript, Kind::List | Kind::Map) => grow_js(cx, value, &place)?,
            (Lang::JavaScript | Lang::TypeScript, Kind::Call) => {
                let c = cx.called(value)?;
                (c.name == "concat" && acc(c.recv?) && c.args.len() == 1 && cx.shape(c.args[0]) == Shape::List).then_some(())?;
                format!("{place}.push(...{})", spread_arg(cx, c.args[0]))
            }
            (Lang::Python, Kind::Binary) if t.node(value).op == Op::Add => {
                (acc(t.child(value, Role::Left)?)).then_some(())?;
                let r = t.child(value, Role::Right)?;
                (cx.shape(r) == Shape::List || cx.shape(target) == Shape::List).then_some(())?;
                let one = (cx.kind(r) == Kind::List && t.children(r).count() == 1).then(|| t.children(r).next()).flatten().filter(|x| cx.kind(*x) != Kind::Spread);
                match one {
                    Some(x) => format!("{place}.append({})", cx.text(x)),
                    None => format!("{place}.extend({})", cx.text(r)),
                }
            }
            (Lang::Python, Kind::Map) => {
                let items: Vec<NodeId> = t.children(value).collect();
                let (first, rest) = items.split_first()?;
                (cx.kind(*first) == Kind::Spread && acc(t.child(*first, Role::Value)?) && !rest.is_empty()).then_some(())?;
                let from = t.node(rest[0]).start as usize;
                format!("{place}.update({{{}}})", cx.src[from..t.node(value).end as usize - 1].trim().trim_end_matches(','))
            }
            (Lang::Ruby, Kind::Binary) if t.node(value).op == Op::Add && cx.shape(target) == Shape::List => {
                (acc(t.child(value, Role::Left)?)).then_some(())?;
                format!("{place}.concat({})", cx.text(t.child(value, Role::Right)?))
            }
            (Lang::Ruby, Kind::Call) => {
                let c = cx.called(value)?;
                (c.name == "merge" && acc(c.recv?) && c.args.len() == 1).then_some(())?;
                format!("{place}.merge!({})", cx.src[t.node(c.args[0]).start as usize..t.node(value).end as usize].trim_end_matches(')'))
            }
            (Lang::Php, Kind::Call) if matches!(full.as_str(), "array_merge") => {
                let c = cx.called(value)?;
                (c.args.len() == 2 && acc(c.args[0]) && !read && cx.kind(c.args[1]) != Kind::Spread).then_some(())?;
                let parts = fresh(cx, &place, "parts");
                let at = cx.statement(turn.node)?;
                edits.before(cx, at, &format!("{parts} = [${place}];"));
                edits.after(cx, at, &format!("${place} = array_merge(...{parts});"))?;
                format!("{parts}[] = {}", cx.text(c.args[1]))
            }
            (Lang::CSharp, Kind::Call) => {
                let list = cx.called(value).filter(|c| matches!(c.name, "ToList" | "ToArray"))?;
                let c = cx.called(list.recv?).filter(|c| matches!(c.name, "Concat" | "Append" | "Union"))?;
                (list.name == "ToList" && c.name != "Union" && acc(c.recv?)).then_some(())?;
                format!("{place}.{}({})", if c.name == "Concat" { "AddRange" } else { "Add" }, cx.text(*c.args.first()?))
            }
            (Lang::Kotlin, _) => {
                let more = match t.node(id).op {
                    Op::Add => None,
                    Op::None if t.node(value).op == Op::Add && acc(t.child(value, Role::Left)?) => Some(t.child(value, Role::Right)?),
                    _ => return None,
                };
                // Set once, then only added to: the list itself can grow.
                let made = cx.called(init.value?).filter(|c| c.recv.is_none() && defs.len() == 2)?;
                let (was, kind) = match made.name {
                    "listOf" | "emptyList" => ("List", "mutableListOf"),
                    "setOf" | "emptySet" => ("Set", "mutableSetOf"),
                    "mapOf" | "emptyMap" => ("Map", "mutableMapOf"),
                    _ => return None,
                };
                let written = cx.text(init.node).strip_prefix("var ")?;
                let (name, from) = written.split_once('=')?;
                let name = name.replacen(&format!(": {was}<"), &format!(": Mutable{was}<"), 1);
                edits.replace(cx, init.node, format!("val {name}={}", from.replacen(made.name, kind, 1)));
                more.map_or(String::new(), |more| format!("{place} += {}", cx.text(more)))
            }
            _ => return None,
        }
    };
    let glued = matches!(t.lang, Lang::Python | Lang::Php) && !edits.0.is_empty();
    if !add.is_empty() {
        let end = if cx.text(stmt).ends_with(';') { ";" } else { "" };
        edits.replace(cx, stmt, add + end);
    }
    Some(Cand {
        what: What::Copy,
        at: value,
        sizes: vec![size::turns(cx, &turn)],
        now: format!("`{place}` is copied whole to add to it, at each turn of {}", over(cx, &turn)),
        then: if !glued { "added in place, nothing is copied".into() } else { "the pieces are kept in a list and joined once".into() },
        turn,
        edits,
        provided: None,
        through: None,
        sized: None,
        minor: None,
    })
}

fn spread_arg<'a>(cx: &Cx<'a>, id: NodeId) -> &'a str {
    cx.text(id)
}

/// Statements that add to `acc` what `[...acc, x]` or `{...acc, k: v}` would.
fn grow_js(cx: &Cx, value: NodeId, acc: &str) -> Option<String> {
    let t = cx.t;
    let items: Vec<NodeId> = t.children(value).collect();
    let (first, rest) = items.split_first()?;
    let spread = t.child(*first, Role::Value).filter(|_| cx.kind(*first) == Kind::Spread)?;
    (cx.place(spread).as_deref() == Some(acc) && !rest.is_empty()).then_some(())?;
    let text = |a: NodeId, b: NodeId| cx.src[t.node(a).start as usize..t.node(b).end as usize].to_owned();
    if cx.kind(value) == Kind::List {
        return Some(format!("{acc}.push({})", text(rest[0], *rest.last()?)));
    }
    if let [one] = rest {
        if cx.kind(*one) == Kind::Entry {
            let v = cx.text(t.child(*one, Role::Value)?);
            let own = cx.text(*one);
            let key = match t.child(*one, Role::Key) {
                Some(_) if own.starts_with('[') => own[..own.find("]:").or_else(|| own.find("] :"))? + 1].to_owned(),
                Some(k) => format!("[{}]", cx.text(k)),
                None if t.name(*one).is_empty() => return None,
                None => format!(".{}", t.name(*one)),
            };
            return Some(format!("{acc}{key} = {v}"));
        }
    }
    Some(format!("Object.assign({acc}, {{ {} }})", text(rest[0], *rest.last()?)))
}

/// `xs.reduce((acc, x) => ({ ...acc, [x.id]: x }), {})`.
fn reduced(cx: &Cx, id: NodeId, repeats: &[Repeat]) -> Option<Cand> {
    let t = cx.t;
    let turn = repeats.first()?.clone();
    let call = cx.called(turn.node)?;
    let ruby = t.lang == Lang::Ruby && matches!(call.name, "inject" | "reduce");
    if !(ruby || cx.js() && call.name == "reduce") {
        return None;
    }
    let f = cx.above(id).find(|p| cx.kind(*p) == Kind::Function)?;
    (cx.up[f as usize] == turn.node).then_some(())?;
    let acc = t.name(t.child(f, Role::Param)?).to_owned();
    // Starts from something nobody else holds.
    let init = call.args.iter().copied().find(|a| *a != f)?;
    let fresh_start = matches!(cx.kind(cx.bare(init)), Kind::List | Kind::Map) && t.node(cx.bare(init)).size == 1;
    let r = cx.up[id as usize];
    let ret = if cx.kind(r) == Kind::Return { r } else { return None };
    // The callback must not keep `acc` in a closure or return it twice.
    (fresh_start && !acc.is_empty()).then_some(())?;
    let mut edits = Edits::default();
    if ruby {
        let new = match cx.kind(id) {
            Kind::Binary if t.node(id).op == Op::Add && cx.place(t.child(id, Role::Left)?)? == acc => {
                let right = t.child(id, Role::Right)?;
                format!("{acc}.concat({})", cx.text(right))
            }
            Kind::Call => {
                let c = cx.called(id)?;
                (c.name == "merge" && cx.place(c.recv?)? == acc).then_some(())?;
                cx.text(id).replacen(".merge", ".merge!", 1)
            }
            _ => return None,
        };
        edits.replace(cx, id, new);
    } else {
        let add = match cx.kind(id) {
            Kind::List | Kind::Map => grow_js(cx, id, &acc)?,
            Kind::Call => {
                let c = cx.called(id)?;
                if c.name == "concat" && cx.place(c.recv?)? == acc && c.args.len() == 1 && cx.shape(c.args[0]) == Shape::List {
                    format!("{acc}.push(...{})", cx.text(c.args[0]))
                } else if cx.full(id)? == "Object.assign" && c.args.len() >= 3 && cx.text(c.args[0]) == "{}" && cx.place(c.args[1])? == acc {
                    format!("Object.assign({acc}, {})", &cx.src[t.node(c.args[2]).start as usize..t.node(*c.args.last()?).end as usize])
                } else {
                    return None;
                }
            }
            _ => return None,
        };
        let rn = t.node(ret);
        if cx.text(ret).starts_with("return") {
            let end = if cx.text(ret).ends_with(';') { ";" } else { "" };
            edits.replace(cx, ret, format!("{add};\n{}return {acc}{end}", cx.indent(ret)));
        } else {
            // `=> ({ … })`: the parentheses go with the expression.
            let (mut a, mut b) = (rn.start as usize, rn.end as usize);
            while cx.src[..a].trim_end().ends_with('(') && cx.src[b..].trim_start().starts_with(')') && !cx.src[..a].trim_end().ends_with("=>") {
                a = cx.src[..a].trim_end().len() - 1;
                b += cx.src[b..].find(')')? + 1;
            }
            (cx.src[..a].trim_end().ends_with("=>")).then_some(())?;
            edits.span(a, b, format!("{{ {add}; return {acc}; }}"));
        }
    }
    Some(Cand {
        what: What::Copy,
        at: id,
        sizes: vec![size::turns(cx, &turn)],
        now: format!("`{acc}` is copied whole {}", turn.over.map_or_else(|| "for each element".to_owned(), |o| if size::number(cx.text(o)) { "at each turn of a loop".to_owned() } else { format!("for each element of `{}`", short(cx.text(o))) })),
        then: "added in place, nothing is copied".into(),
        turn,
        edits,
        provided: None,
        through: None,
        sized: None,
        minor: None,
    })
}

/// `s += x` where a text cannot be extended in place.
fn text(cx: &Cx, id: NodeId, repeats: &[Repeat]) -> Option<Cand> {
    let t = cx.t;
    let n = t.node(id);
    if n.kind != Kind::Assign || !matches!(t.lang, Lang::Go | Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Swift | Lang::Ruby | Lang::Cpp) {
        return None;
    }
    let target = t.child(id, Role::Target).filter(|x| cx.kind(*x) == Kind::Name)?;
    let value = t.child(id, Role::Value)?;
    let place = cx.place(target)?;
    let new = match n.op {
        Op::Add | Op::Concat if !matches!(t.lang, Lang::Cpp | Lang::Swift) => cx.text(value).to_owned(),
        Op::None if cx.kind(value) == Kind::Binary && t.node(value).op == Op::Add => {
            let full = cx.text(value);
            let mut l = value;
            while cx.kind(l) == Kind::Binary {
                l = t.child(l, Role::Left)?;
            }
            (cx.place(l).as_deref() == Some(&place)).then_some(())?;
            let rest = full[(t.node(l).end - t.node(value).start) as usize..].trim_start().strip_prefix('+')?;
            rest.trim().to_owned()
        }
        _ => return None,
    };
    if cx.shape(target) != Shape::Text {
        return None;
    }
    let defs = cx.defs(target);
    let grows = |d: &crate::facts::Def| d.how == How::Aug || d.node == id;
    let init = defs.iter().find(|d| !grows(d))?;
    let reach = repeats.iter().take_while(|r| cx.kind(r.node) == Kind::Loop && r.body.iter().all(|b| !defs.iter().any(|d| !grows(d) && b.contains(&d.node)))).count();
    let turn = repeats[..reach].last()?.clone();
    if cx.home(init.node) != cx.home(id) || init.how == How::Param && t.lang == Lang::Ruby {
        return None;
    }
    // Every other use in the loop reads a text that is not there yet.
    let vars = cx.vars(cx.home(id));
    let inside: Vec<NodeId> = vars.get(&place)?.uses.iter().copied().filter(|u| turn.body.iter().any(|b| b.contains(u))).collect();
    let mut edits = Edits::default();
    let mut adds = Vec::new();
    for u in &inside {
        let s = cx.above(*u).find(|p| matches!(cx.kind(*p), Kind::Assign))?;
        if s != id && !(t.node(s).op == Op::Add && t.child(s, Role::Target) == Some(*u)) {
            return None;
        }
        adds.push(s);
    }
    adds.sort_unstable();
    adds.dedup();
    let sb = fresh(cx, &place, "builder");
    let at = cx.statement(turn.node)?;
    for s in &adds {
        let x = if *s == id { new.clone() } else { cx.text(t.child(*s, Role::Value)?).to_owned() };
        let end = if cx.text(*s).ends_with(';') { ";" } else { "" };
        let text = match t.lang {
            Lang::Go => format!("{sb}.WriteString({x})"),
            Lang::CSharp => format!("{sb}.Append({x})"),
            Lang::Java | Lang::Kotlin => format!("{sb}.append({x})"),
            Lang::Ruby => format!("{place} << {x}"),
            _ => format!("{place} += {x}"),
        };
        edits.replace(cx, *s, text + end);
    }
    let then = match t.lang {
        Lang::Go => {
            words::need_go(cx, &mut edits, "strings")?;
            edits.before(cx, at, &format!("var {sb} strings.Builder"));
            edits.after(cx, at, &format!("{place} += {sb}.String()"))?;
            "a `strings.Builder` adds without copying"
        }
        Lang::CSharp => {
            edits.before(cx, at, &format!("var {sb} = new System.Text.StringBuilder();"));
            edits.after(cx, at, &format!("{place} += {sb}.ToString();"))?;
            "a `StringBuilder` adds without copying"
        }
        Lang::Java => {
            edits.before(cx, at, &format!("StringBuilder {sb} = new StringBuilder();"));
            edits.after(cx, at, &format!("{place} += {sb}.toString();"))?;
            "a `StringBuilder` adds without copying"
        }
        Lang::Kotlin => {
            edits.before(cx, at, &format!("val {sb} = StringBuilder()"));
            edits.after(cx, at, &format!("{place} += {sb}.toString()"))?;
            "a `StringBuilder` adds without copying"
        }
        Lang::Ruby => {
            let v = init.value.filter(|v| cx.kind(*v) == Kind::Literal)?;
            edits.replace(cx, v, format!("+{}", cx.text(v)));
            "`<<` adds in place"
        }
        _ => "`+=` adds in place",
    };
    Some(Cand {
        what: What::Text,
        at: id,
        sizes: vec![size::turns(cx, &turn)],
        now: format!("the text `{place}` is copied whole to add to it, at each turn of {}", over(cx, &turn)),
        then: then.into(),
        turn,
        edits,
        provided: None,
        through: None,
        sized: None,
        minor: None,
    })
}

/// Building one of these reads a pattern or a schema: thousands of steps.
pub fn compiles(cx: &Cx, id: NodeId) -> bool {
    let Some(c) = cx.called(id) else { return false };
    let full = cx.full(id).unwrap_or_default();
    let new = cx.t.node(id).is(flag::NEW);
    match cx.t.lang {
        Lang::Go => matches!(full.as_str(), "regexp.MustCompile" | "regexp.Compile" | "regexp.MustCompilePOSIX"),
        Lang::Rust => matches!(full.as_str(), "Regex.new" | "regex.Regex.new" | "RegexBuilder.new" | "regex.bytes.Regex.new"),
        // A formatter reads the data of its locale: more than a pattern does.
        Lang::Swift => c.recv.is_none() && matches!(c.name, "Regex" | "NSRegularExpression" | "DateFormatter" | "NumberFormatter" | "ISO8601DateFormatter" | "RelativeDateTimeFormatter" | "DateComponentsFormatter"),
        Lang::CSharp => new && c.name == "Regex",
        Lang::Java => full.ends_with("Pattern.compile"),
        Lang::Kotlin => full.ends_with("Pattern.compile") || c.recv.is_none() && c.name == "Regex" || c.name == "toRegex" && c.recv.is_some_and(|r| cx.kind(r) == Kind::Literal),
        Lang::Cpp => matches!(full.as_str(), "std.regex") || new && c.name == "regex",
        Lang::JavaScript | Lang::TypeScript => matches!(full.as_str(), "Intl.NumberFormat" | "Intl.DateTimeFormat" | "Intl.Collator") && new || matches!(c.name, "compile") && matches!(full.as_str(), "ajv.compile" | "Handlebars.compile" | "handlebars.compile"),
        _ => false,
    }
}

/// Work that reads a whole collection or text and changes nothing.
fn reads_all(cx: &Cx, id: NodeId) -> Option<NodeId> {
    let t = cx.t;
    let c = cx.called(id)?;
    let full = cx.full(id).unwrap_or_default();
    let first = c.args.first().copied();
    let lambda_free = c.args.iter().all(|a| cx.kind(*a) != Kind::Function);
    match (t.lang, full.as_str()) {
        (Lang::Python, "sorted" | "set" | "sum" | "min" | "max" | "Counter" | "collections.Counter" | "json.dumps" | "json.loads" | "frozenset") if c.args.len() == 1 => return first,
        (Lang::JavaScript | Lang::TypeScript, "Object.keys" | "Object.values" | "Object.entries" | "JSON.stringify" | "JSON.parse") => return first,
        (Lang::Php, "array_keys" | "array_values" | "array_sum" | "array_unique" | "array_flip" | "json_encode" | "json_decode" | "max" | "min") if c.args.len() == 1 => return first,
        (Lang::C | Lang::Cpp, "strlen" | "std.strlen") => return first,
        (Lang::Java, "Collections.max" | "Collections.min" | "String.join") => return c.args.last().copied(),
        (Lang::Swift, "Set" | "Array") if c.args.len() == 1 => return first.filter(|f| cx.shape(*f) == Shape::List),
        _ => {}
    }
    let r = c.recv?;
    let ok = match (t.lang, c.name) {
        (Lang::JavaScript | Lang::TypeScript, "filter" | "map" | "reduce" | "join") => cx.shape(r) == Shape::List,
        (Lang::Ruby, "max" | "min" | "sum" | "sort" | "uniq" | "to_set" | "map" | "select") => cx.shape(r) == Shape::List && lambda_free,
        (Lang::Swift, "min" | "max" | "sorted" | "joined") => lambda_free && cx.shape(r) == Shape::List,
        (Lang::CSharp, "Max" | "Min" | "Sum" | "OrderBy" | "Distinct" | "Count") => c.args.len() <= 1 && cx.shape(r) == Shape::List,
        (Lang::Kotlin, "max" | "min" | "maxOrNull" | "minOrNull" | "sum" | "average" | "sorted" | "distinct" | "toSet" | "toHashSet" | "joinToString") => cx.shape(r) == Shape::List && lambda_free,
        _ => false,
    };
    ok.then_some(r)
}

/// Can the value be shared between turns? A copy made to be changed cannot.
fn only_read(cx: &Cx, id: NodeId, turn: &Repeat) -> bool {
    let t = cx.t;
    let p = cx.up[id as usize];
    match cx.kind(p) {
        Kind::Let | Kind::Assign => {
            let Some(target) = t.child(p, Role::Target).filter(|x| cx.kind(*x) == Kind::Name) else { return false };
            let name = t.name(target);
            t.node(p).op == Op::None && turn.body.iter().all(|b| cx.changes(name, b, true).iter().all(|c| *c == p))
        }
        Kind::Binary | Kind::Loop | Kind::Clause | Kind::Index | Kind::If | Kind::Template => true,
        Kind::Unary => t.node(p).op == Op::Not,
        Kind::Member => {
            let call = cx.up[p as usize];
            // `sorted(xs)[0]`, `keys.length`, `keys.includes(x)`
            let swift = t.lang == Lang::Swift && matches!(t.name(p), "contains" | "firstIndex" | "first" | "firstMatch" | "matches" | "numberOfMatches" | "stringByReplacingMatches" | "string" | "date" | "enumerated" | "sorted");
            swift || t.node(p).role != Role::Callee || cx.called(call).is_some_and(|c| matches!(c.name, "includes" | "indexOf" | "has" | "get" | "contains" | "equals" | "matcher" | "matches" | "containsMatchIn" | "matchEntire" | "forEach" | "map" | "join" | "find" | "index" | "count" | "some" | "every" | "include?" | "Contains" | "filter" | "MatchString" | "is_match" | "format"))
        }
        Kind::Call => cx.called(p).is_some_and(|c| c.recv.is_none() && matches!(c.name, "len" | "min" | "max" | "sum" | "enumerate" | "zip" | "str" | "float" | "int" | "count" | "in_array" | "isset")),
        _ => false,
    }
}

/// Calls nobody should assume to answer the same twice.
fn impure(cx: &Cx, expr: NodeId, from: NodeId) -> bool {
    let t = cx.t;
    t.subtree(expr).any(|n| {
        n != from
            && match cx.kind(n) {
                Kind::Call => cx.called(n).is_none_or(|c| {
                    let known = crate::size::words(c.name);
                    !matches!(known.last().map(String::as_str), Some("keys" | "values" | "items" | "entries" | "lower" | "upper" | "len" | "map" | "filter" | "strip" | "trim" | "split" | "case" | "unwrap" | "length" | "size" | "count" | "sort" | "sorted" | "join" | "replace" | "slice" | "list" | "set" | "range" | "iter" | "select" | "where" | "distinct" | "stringify" | "string" | "includes" | "number"))
                }),
                Kind::Yield | Kind::Assign => true,
                Kind::Unary => t.node(n).op == Op::Await,
                _ => false,
            }
    })
}

/// The same work at each turn: compute it once before the loop.
fn again(cx: &Cx, id: NodeId, repeats: &[Repeat]) -> Option<Cand> {
    let t = cx.t;
    let compile = compiles(cx, id);
    let of = if compile { None } else { Some(reads_all(cx, id)?) };
    let mut reach = outermost(cx, id, repeats);
    if reach == 0 || impure(cx, id, id) {
        return None;
    }
    // Take the whole of `Regex::new(p).unwrap()`.
    let mut whole = id;
    while matches!(t.lang, Lang::Rust | Lang::Go | Lang::Cpp) && compile {
        let p = cx.up[whole as usize];
        let next = match cx.kind(p) {
            Kind::Member if t.node(p).role == Role::Callee && matches!(t.name(p), "unwrap" | "expect" | "build") => cx.up[p as usize],
            Kind::Unary if t.node(p).op == Op::Try => p,
            _ => break,
        };
        whole = next;
    }
    let tried = t.lang == Lang::Swift && cx.src[..t.node(id).start as usize].trim_end().ends_with("try");
    if t.lang == Lang::Swift && compile {
        // `try!` and `try?` go with it.
        let p = cx.up[whole as usize];
        let above = cx.up.get(p as usize).copied().unwrap_or(0);
        if cx.text(p).starts_with("try!") {
            whole = p;
        } else if cx.text(above).starts_with("try?") {
            whole = above;
        }
    }
    reach = reach.min(outermost(cx, whole, repeats));
    let (turn, at) = anchor(cx, repeats, reach)?;
    // `re, err := regexp.Compile(p)` does not become one name.
    let up = cx.up[whole as usize];
    if compile && matches!(cx.kind(up), Kind::Let | Kind::Assign) && t.with_role(up, Role::Target).count() > 1 {
        return None;
    }
    if !compile && !only_read(cx, whole, &turn) {
        return None;
    }
    if tried {
        // What it throws must reach the same place.
        let caught = cx.above(id).take_while(|a| *a != turn.node).any(|a| cx.kind(a) == Kind::Try);
        let own = cx.kind(up) == Kind::Let && cx.statement(up) == Some(up);
        (!caught && own).then_some(())?;
    }
    let expr = cx.text(whole);
    let mut edits = Edits::default();
    let own_line = cx.kind(up) == Kind::Let && t.node(up).op == Op::None && t.with_role(up, Role::Target).count() == 1 && cx.statement(up) == Some(up) && {
        let name = t.name(t.child(up, Role::Target)?);
        turn.body.iter().all(|b| cx.changes(name, b, false).iter().all(|c| *c == up))
    };
    if own_line {
        edits.before(cx, at, cx.text(up).trim_end_matches(';').to_owned().as_str().trim_end());
        if let Some(e) = edits.0.last_mut() {
            if !matches!(t.lang, Lang::Go | Lang::Python | Lang::Ruby | Lang::Kotlin | Lang::Swift) {
                let cut = e.text.rfind('\n')?;
                e.text.insert(cut, ';');
            }
        }
        edits.drop_line(cx, up);
    } else {
        let base = if compile { "pattern" } else { cx.called(id)?.name };
        let n = fresh(cx, base, if compile { "re" } else { "once" });
        let line = match t.lang {
            Lang::Python | Lang::Ruby => format!("{n} = {expr}"),
            Lang::Go => format!("{n} := {expr}"),
            Lang::JavaScript | Lang::TypeScript => format!("const {n} = {expr};"),
            Lang::Swift => format!("let {n} = {expr}"),
            Lang::Rust => format!("let {n} = {expr};"),
            Lang::Php => format!("{n} = {expr};"),
            Lang::CSharp => format!("var {n} = {expr};"),
            Lang::Java if compile => format!("{} {n} = {expr};", words::jvm(cx, "java.util.regex.Pattern")),
            Lang::Java => format!("var {n} = {expr};"),
            Lang::Kotlin => format!("val {n} = {expr}"),
            Lang::C => format!("const size_t {n} = {expr};"),
            Lang::Cpp => format!("const auto {n} = {expr};"),
        };
        edits.before(cx, at, &line);
        for b in &turn.body {
            let mut x = b.start;
            while x < b.end {
                if cx.kind(x) == cx.kind(whole) && cx.text(x) == expr {
                    edits.replace(cx, x, n.clone());
                    x += t.node(x).size;
                } else {
                    x += 1;
                }
            }
        }
    }
    let mut sizes = vec![size::turns(cx, &turn)];
    sizes.extend(of.map(|o| size::size(cx, o)));
    Some(Cand {
        what: if compile { What::Compile } else { What::Again },
        at: id,
        now: if compile {
            format!("the same pattern is compiled at each turn of {}", over(cx, &turn))
        } else {
            format!("`{}` gives the same answer at each turn of {}", short(expr), over(cx, &turn))
        },
        then: "computed once before the loop".into(),
        turn,
        sizes,
        edits,
        provided: None,
        through: None,
        sized: None,
        minor: None,
    })
}

/// One trip to the database per element.
fn query(cx: &Cx, id: NodeId, repeats: &[Repeat]) -> Option<Cand> {
    let t = cx.t;
    let q = io::query(cx, id)?;
    let turn = repeats.first()?.clone();
    turn.over?;
    if cx.failure(id, &turn) {
        return None;
    }
    // `rows.Where(r => db.Other.Any(…))` is one query for the database.
    let inside = t.lang == Lang::CSharp && cx.kind(turn.node) != Kind::Loop;
    if q.via == Via::Http || inside || crate::trips::by_lots(cx, &turn) {
        return None;
    }
    let insert = q.write && crate::batch::inserts(cx, id, &q);
    if considered(cx, &turn, id) {
        return None;
    }
    // Chosen by the element, or the same for all.
    let key = if insert { None } else { Some(io::chosen(cx, id, &q, &|v| !cx.stable(v, &turn)).filter(|_| !q.write)?) };
    // The keys must be known before the loop.
    if key.as_ref().is_some_and(|(k, _)| !ready(cx, k.value, &turn, 0)) {
        return None;
    }
    let (then, edits) = match crate::batch::rewrite(cx, id, &q, key.as_ref(), &turn) {
        Some((line, edits)) => (format!("one query for all of them: `{}`", short(&line)), edits),
        None => (crate::batch::batch(cx, id, &q, key.as_ref(), Some(&turn))?, Edits::default()),
    };
    let n = short(cx.text(id));
    let rare = minor(cx, &turn, id, &q);
    Some(Cand {
        what: if insert { What::Insert } else { What::Query },
        at: id,
        sizes: vec![size::turns(cx, &turn)],
        now: format!("`{n}` runs {}", cx.per_element(id, &turn)),
        then,
        turn,
        edits,
        provided: None,
        through: None,
        sized: None,
        minor: rare,
    })
}

/// Is `v` known from the element alone, without the work of the turn?
pub fn ready(cx: &Cx, v: NodeId, turn: &Repeat, depth: u32) -> bool {
    let t = cx.t;
    const PURE: &[&str] = &["get", "str", "int", "strip", "lower", "trim", "fetch", "dig", "to_s", "to_i", "String", "Number", "parseInt", "toString", "ToString", "intval", "trim_end", "toLowerCase", "downcase", "upper", "upcase", "first", "Trim", "ToLower"];
    if depth > 4 {
        return false;
    }
    t.subtree(v).all(|n| match cx.kind(n) {
        Kind::Call => cx.called(n).is_some_and(|c| PURE.contains(&c.name)) || cx.stable(n, turn),
        Kind::Name if t.node(n).role != Role::Callee => {
            let name = t.name(n);
            if turn.bound.iter().any(|b| b == name) || cx.stable(n, turn) {
                return true;
            }
            let within = |d: NodeId| turn.body.iter().any(|b| b.contains(&d));
            let defs = cx.defs(n);
            let mut inner = defs.iter().filter(|d| within(d.node)).peekable();
            inner.peek().is_none() || inner.all(|d| d.how == How::Set && d.value.is_some_and(|x| ready(cx, x, turn, depth + 1)))
        }
        Kind::Unary => t.node(n).op != Op::Await,
        _ => true,
    })
}

/// The author says why it is done one by one.
pub fn considered(cx: &Cx, turn: &Repeat, id: NodeId) -> bool {
    let start = cx.t.node(turn.node).start as usize;
    let end = cx.t.node(id).end as usize;
    let before = cx.src[..start].rmatch_indices('\n').nth(3).map_or(0, |(i, _)| i);
    let said = |l: &str| {
        let l = l.trim_start();
        ["#", "//", "*", "/*"].iter().any(|m| l.starts_with(m)) && crate::size::words(l).iter().any(|w| matches!(w.as_str(), "bulk" | "signal" | "signals" | "again" | "fresh" | "stale" | "race" | "lock" | "callbacks" | "still" | "deliberately" | "intentionally" | "sequentially"))
    };
    cx.src.get(before..end).is_some_and(|s| s.lines().any(said))
}

/// Does the loop look for one element? Few turns are run, then. To leave
/// because something is missing or wrong is another matter.
fn first_found(cx: &Cx, turn: &Repeat, id: NodeId) -> bool {
    let t = cx.t;
    let mut out = false;
    let mut todo: Vec<NodeId> = t.child(turn.node, Role::Body).filter(|_| cx.kind(turn.node) == Kind::Loop).into_iter().collect();
    while let Some(n) = todo.pop() {
        match cx.kind(n) {
            Kind::Function | Kind::Loop | Kind::Class => continue,
            Kind::Break if n > id => out = true,
            Kind::Return if n > id => {
                let v = t.child(n, Role::Value);
                let l = v.map_or(String::new(), |v| cx.text(v).to_lowercase());
                out |= v.is_some_and(|v| cx.kind(v) != Kind::Literal) && !["err", "null", "none", "nil", "invalid", "fail", "false"].iter().any(|w| l.contains(w));
            }
            _ => {}
        }
        todo.extend(t.children(n));
    }
    out
}

/// Words of calls that wait longer than a query.
const SLOW: &[&str] = &["fetch", "upload", "download", "send", "request", "requests", "pdf", "http", "api", "email", "mail", "s3", "openai", "llm", "webhook", "render", "sleep"];

/// Calls that write one row.
pub const WRITES: &[&str] = &[
    "save", "save!", "update", "update!", "update_column", "update_columns", "update_attribute", "delete", "destroy", "destroy!", "create", "create!", "forceDelete", "upsert", "Save", "Delete", "Update", "Updates", "Create",
    "SaveChanges", "SaveChangesAsync", "deleteMany", "updateMany", "logAndSave", "get_or_create", "update_or_create", "bulk_create", "update_all", "delete_all",
];

/// Why the query is not what the loop waits for.
pub fn minor(cx: &Cx, turn: &Repeat, id: NodeId, q: &io::Query) -> Option<&'static str> {
    let t = cx.t;
    if q.via == Via::Sql {
        let marks = t.lang == Lang::Python && cx.called(id).and_then(|c| io::statement(cx, &c)).is_some_and(|s| s.contains('?'));
        if marks || cx.src.contains("sqlite") || cx.src.contains("SQLite") || cx.src.contains("Sqlite") {
            return Some("a database in the process answers in microseconds");
        }
    }
    if ["select_for_update", "lockForUpdate", ".lock(", "with_lock", "FOR UPDATE"].iter().any(|w| cx.text(id).contains(w)) {
        return Some("each row is locked by itself");
    }
    if turn.over.is_some() && t.lang == Lang::Python && cx.above(id).take_while(|n| *n != turn.node).any(|n| cx.text(n).starts_with("with ") && cx.text(n).contains("open(")) {
        return Some("each turn reads a file");
    }
    if turn.over.is_some() && first_found(cx, turn, id) {
        return Some("the loop ends at the first one found");
    }
    let busy = |n: NodeId| cx.called(n).is_some_and(|c| cx.project.is_some_and(|p| p.busy.contains(c.name))) && !t.subtree(n).contains(&id);
    if turn.over.is_some() && turn.body.iter().flat_map(|b| b.clone()).any(busy) {
        return Some("the rest of each turn asks for more");
    }
    let own = |n: NodeId| t.subtree(n).any(|m| io::query(cx, m).is_some_and(|q| q.via != Via::Http));
    let other = turn.body.iter().flat_map(|b| b.clone()).any(|n| match cx.kind(n) {
        Kind::Call if io::query(cx, n).is_some_and(|q| q.via == Via::Http) => true,
        Kind::Call if !own(n) => cx.called(n).is_some_and(|c| crate::size::words(c.name).iter().any(|w| SLOW.contains(&w.as_str()))),
        _ => false,
    });
    // `cache.set(key, …)`: paid in advance so that nobody waits.
    let kept = turn.body.iter().flat_map(|b| b.clone()).filter_map(|n| cx.called(n)).any(|c| {
        matches!(c.name, "set" | "put" | "write" | "forever" | "setex") && c.recv.is_some_and(|r| crate::size::words(cx.text(r)).iter().any(|w| w == "cache" || w == "redis"))
    });
    if kept {
        return Some("the loop fills a cache");
    }
    if other {
        return Some("something else waits at each turn");
    }
    let writes = turn.body.iter().flat_map(|b| b.clone()).filter(|n| cx.called(*n).is_some_and(|c| c.recv.is_some() && WRITES.contains(&c.name))).count();
    (writes > 1 && !q.write).then_some("the writes of each turn remain")
}
