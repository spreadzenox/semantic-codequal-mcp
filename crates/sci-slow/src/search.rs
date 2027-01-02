//! Looking for one value among many: every way each language writes it.
use crate::facts::{Cx, Def, How, Shape};
use sci_uast::{Kind, Lang, NodeId, Op, Role};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gives {
    /// Whether it is there.
    Found,
    Item,
    Items,
    Position,
}

#[derive(Clone, Debug)]
pub struct Search {
    /// The expression that is replaced.
    pub whole: NodeId,
    pub list: NodeId,
    /// The value looked for.
    pub what: NodeId,
    /// `not in`, `indexOf(…) < 0`.
    pub negated: bool,
    pub gives: Gives,
    /// Compared through this: name of the element, and an expression on it.
    pub key: Option<(String, NodeId)>,
    /// A loop over the list, kept: only what it goes through changes.
    pub looped: bool,
}

pub fn search(cx: &Cx, id: NodeId) -> Option<Search> {
    let t = cx.t;
    let n = t.node(id);
    let found = |list, what, negated| Some(Search { whole: id, list, what, negated, gives: Gives::Found, key: None, looped: false });
    match n.kind {
        Kind::Binary if matches!(n.op, Op::In | Op::NotIn) && t.lang == Lang::Python => {
            let (l, r) = (t.child(id, Role::Left)?, t.child(id, Role::Right)?);
            (told(cx, r) && cx.place(r).is_some()).then_some(())?;
            found(r, l, n.op == Op::NotIn)
        }
        Kind::Binary if matches!(n.op, Op::In | Op::NotIn) && t.lang == Lang::Kotlin => {
            let (l, r) = (t.child(id, Role::Left)?, t.child(id, Role::Right)?);
            (told(cx, r) && cx.place(r).is_some()).then_some(())?;
            found(r, l, n.op == Op::NotIn)
        }
        Kind::Binary => {
            // `xs.indexOf(x) !== -1`, `std::find(…) != end`
            let (l, r) = (t.child(id, Role::Left)?, t.child(id, Role::Right)?);
            if matches!(t.lang, Lang::Cpp) && matches!(n.op, Op::Eq | Op::Ne) {
                let (list, what) = std_find(cx, l)?;
                let end = cx.called(r).filter(|c| matches!(c.name, "end" | "cend"))?;
                (cx.place(end.recv?)? == cx.place(list)?).then_some(())?;
                return found(list, what, n.op == Op::Eq);
            }
            let c = cx.called(l).filter(|c| matches!(c.name, "indexOf" | "IndexOf" | "findIndex"))?;
            let bound = cx.text(r).replace(' ', "");
            let negated = match (n.op, bound.as_str()) {
                (Op::Ne | Op::Gt, "-1") | (Op::Ge, "0") => false,
                (Op::Eq, "-1") | (Op::Lt, "0") => true,
                _ => return None,
            };
            let list = c.recv?;
            (told(cx, list)).then_some(())?;
            if c.name == "findIndex" {
                let (key, what) = keyed(cx, *c.args.first()?)?;
                return Some(Search { whole: id, list, what, negated, gives: Gives::Found, key: Some(key), looped: false });
            }
            found(list, *c.args.first()?, negated)
        }
        Kind::Call => {
            let c = cx.called(id)?;
            let up = cx.up[id as usize];
            match (t.lang, c.recv, c.name) {
                (Lang::Go, Some(r), "Contains") if cx.text(r) == "slices" && c.args.len() == 2 => return found(c.args[0], c.args[1], false),
                (Lang::Php, None, "in_array") if c.args.len() >= 2 => return found(c.args[1], c.args[0], false),
                (Lang::JavaScript | Lang::TypeScript, Some(r), "includes") if c.args.len() == 1 => return told(cx, r).then(|| found(r, c.args[0], false))?,
                (Lang::Ruby, Some(r), "include?" | "member?") if c.args.len() == 1 => return told(cx, r).then(|| found(r, c.args[0], false))?,
                (Lang::Rust, Some(r), "contains") if c.args.len() == 1 => return told(cx, r).then(|| found(r, cx.bare(c.args[0]), false))?,
                (Lang::Java | Lang::Kotlin, Some(r), "contains") if c.args.len() == 1 => return told(cx, r).then(|| found(r, c.args[0], false))?,
                (Lang::Swift, Some(r), "contains") if c.args.len() == 1 && cx.kind(c.args[0]) != Kind::Function => return told(cx, r).then(|| found(r, c.args[0], false))?,
                (Lang::CSharp, Some(r), "Contains") if c.args.len() == 1 => return told(cx, r).then(|| found(r, c.args[0], false))?,
                _ => {}
            }
            // Python writes it as a comprehension: `next((y for y in ys if y.id == x), None)`.
            if let (Lang::Python, None, "next" | "any") = (t.lang, c.recv, c.name) {
                let comp = *c.args.first()?;
                let (list, elem, test) = comprehension(cx, comp)?;
                let value = t.child(comp, Role::Value)?;
                let (gives, test) = if c.name == "any" {
                    (Gives::Found, if test.is_some() { return None } else { value })
                } else {
                    let none = c.args.len() == 2 && t.node(c.args[1]).op == Op::Null;
                    (none && t.name(value) == elem).then_some(())?;
                    (Gives::Item, test?)
                };
                let (key, what) = equality(cx, test, &elem)?;
                return Some(Search { whole: id, list, what, negated: false, gives, key: Some((elem, key)), looped: false });
            }
            if t.lang == Lang::Java {
                return streamed(cx, id);
            }
            let f = *c.args.last()?;
            (cx.kind(f) == Kind::Function && c.args.len() == 1).then_some(())?;
            let mut list = c.recv?;
            if t.lang == Lang::Rust {
                list = cx.called(list).filter(|i| matches!(i.name, "iter" | "into_iter") && i.args.is_empty())?.recv?;
            }
            let gives = match (t.lang, c.name) {
                (Lang::JavaScript | Lang::TypeScript, "find") => Gives::Item,
                (Lang::JavaScript | Lang::TypeScript, "filter") => Gives::Items,
                (Lang::JavaScript | Lang::TypeScript, "some") => Gives::Found,
                (Lang::JavaScript | Lang::TypeScript, "findIndex") => Gives::Position,
                (Lang::Ruby, "find" | "detect") => Gives::Item,
                (Lang::Ruby, "select" | "filter") => Gives::Items,
                (Lang::Ruby, "any?") => Gives::Found,
                (Lang::CSharp, "FirstOrDefault" | "Find") => Gives::Item,
                (Lang::CSharp, "Where" | "FindAll") => Gives::Items,
                (Lang::Swift, "first") => Gives::Item,
                (Lang::Swift, "filter") => Gives::Items,
                (Lang::Swift, "contains") => Gives::Found,
                (Lang::CSharp, "Any" | "Exists") => Gives::Found,
                (Lang::Kotlin, "find" | "firstOrNull") => Gives::Item,
                (Lang::Kotlin, "filter") if listed(cx, list) => Gives::Items,
                (Lang::Kotlin, "any" | "none") => Gives::Found,
                (Lang::Rust, "find") => Gives::Item,
                (Lang::Rust, "any") => Gives::Found,
                _ => return None,
            };
            if gives == Gives::Position && t.node(up).kind == Kind::Binary {
                return None;
            }
            let (key, what) = keyed(cx, f)?;
            Some(Search { whole: id, list, what, negated: c.name == "none", gives, key: Some(key), looped: false })
        }
        // `[y for y in ys if y.k == x.k]`
        Kind::Comp if t.lang == Lang::Python && matches!(n.op, Op::ListOf) || n.kind == Kind::Comp && t.lang == Lang::Python && n.op == Op::None => {
            let (list, elem, test) = comprehension(cx, id)?;
            let (key, what) = equality(cx, test?, &elem)?;
            Some(Search { whole: list, list, what, negated: false, gives: Gives::Items, key: Some((elem, key)), looped: true })
        }
        // for y in ys { if y.k == x.k { … } }
        Kind::Loop if n.op == Op::ForEach => {
            let list = t.child(id, Role::Iter)?;
            let elem = *t.with_role(id, Role::Target).collect::<Vec<_>>().last()?;
            (cx.kind(elem) == Kind::Name).then_some(())?;
            if t.with_role(id, Role::Target).count() == 2 && !(t.lang == Lang::Go && t.name(t.child(id, Role::Target)?) == "_") {
                return None;
            }
            let body: Vec<NodeId> = t.children(t.child(id, Role::Body)?).collect();
            let [test] = body[..] else { return None };
            (cx.kind(test) == Kind::If && t.child(test, Role::Else).is_none()).then_some(())?;
            let elem = t.name(elem).to_owned();
            let cond = first_equality(cx, t.child(test, Role::Cond)?);
            let (key, what) = equality(cx, cond, &elem)?;
            Some(Search { whole: list, list, what, negated: false, gives: Gives::Items, key: Some((elem, key)), looped: true })
        }
        _ => None,
    }
}

/// `users.stream().filter(u -> u.id == x).findFirst().orElse(null)`, seen from its end.
fn streamed(cx: &Cx, id: NodeId) -> Option<Search> {
    let c = cx.called(id)?;
    let step = |at: NodeId, names: &[&str]| cx.called(cx.bare(at)).filter(|c| names.contains(&c.name));
    let (gives, by) = match (c.name, &c.args[..]) {
        ("anyMatch" | "noneMatch", [_]) => (Gives::Found, c.clone()),
        ("orElse", [none]) if cx.t.node(*none).op == Op::Null => (Gives::Item, step(step(c.recv?, &["findFirst", "findAny"])?.recv?, &["filter"])?),
        ("toList", []) => (Gives::Items, step(c.recv?, &["filter"])?),
        ("collect", [to]) if step(*to, &["toList"]).is_some() => (Gives::Items, step(c.recv?, &["filter"])?),
        _ => return None,
    };
    let list = step(by.recv?, &["stream"])?;
    let list = list.recv.filter(|r| cx.text(*r) != "Arrays").or(list.args.first().copied())?;
    let (key, what) = keyed(cx, *by.args.first()?)?;
    Some(Search { whole: id, list, what, negated: c.name == "noneMatch", gives, key: Some(key), looped: false })
}

/// `a == b && more`: the group of `b` is enough, the rest is still tested.
fn first_equality(cx: &Cx, id: NodeId) -> NodeId {
    let n = cx.t.node(id);
    if n.kind == Kind::Binary && n.op == Op::And {
        if let Some(l) = cx.t.child(id, Role::Left) {
            return first_equality(cx, l);
        }
    }
    id
}

fn listed(cx: &Cx, id: NodeId) -> bool {
    cx.shape(id) == Shape::List
}

/// A search of a list is told, unless the list is a parameter declared by an
/// interface that may hold a set, and every caller seen gives it one: then
/// the search is a lookup in that set, not a walk from the start. A parameter
/// whose type says nothing of the sort, `Collection` or `Container`, is not
/// told when no caller was read; one caller giving a list keeps the finding.
fn told(cx: &Cx, r: NodeId) -> bool {
    if cx.list_kind(r) == Some(false) {
        return false;
    }
    match broad(cx, r) {
        Some(head) => {
            let v = callers(cx, r);
            if !v.any {
                listed(cx, r) && !matches!(head.as_str(), "Collection" | "Container")
            } else if v.any_list {
                true
            } else if v.all_set {
                false
            } else {
                listed(cx, r)
            }
        }
        None => listed(cx, r),
    }
}

/// The caller that gives a list where a set was hoped for, when one was seen.
pub fn list_caller(cx: &Cx, r: NodeId) -> Option<String> {
    broad(cx, r)?;
    callers(cx, r).list_by
}

/// The parameter `r` is, when it is one.
fn param(cx: &Cx, r: NodeId) -> Option<Def> {
    cx.defs(cx.bare(r)).iter().find(|d| d.how == How::Param).copied()
}

/// Declared as an interface that a set may fill, by the head of its type.
fn broad(cx: &Cx, r: NodeId) -> Option<String> {
    let ty = param(cx, r).and_then(|d| cx.t.child(d.node, Role::Type))?;
    let head = cx.text(ty).split(['<', '[', '(']).next().unwrap_or("").rsplit(['.', ':', '\\']).next().unwrap_or("");
    matches!(head, "ICollection" | "IEnumerable" | "IReadOnlyCollection" | "Collection" | "Container" | "Iterable").then(|| head.to_owned())
}

/// What a caller gives that already answers a search at once: a set, a
/// frozenset, a map, a view of one, a set built in a comprehension, or nothing.
pub(crate) fn set_like(cx: &Cx, a: NodeId) -> bool {
    matches!(cx.shape(a), Shape::Set | Shape::Map) || empty_tuple(cx, a)
}

/// What a caller gives that a search walks from the start.
pub(crate) fn list_like(cx: &Cx, a: NodeId) -> bool {
    cx.shape(a) == Shape::List && !empty_tuple(cx, a)
}

fn empty_tuple(cx: &Cx, a: NodeId) -> bool {
    let a = cx.bare(a);
    (cx.t.lang == Lang::Python && cx.text(a).trim() == "()")
        || cx.kind(a) == Kind::Tuple && cx.t.children(a).all(|c| cx.kind(c) == Kind::Type)
        || cx.t.lang == Lang::Python && cx.called(a).is_some_and(|c| c.recv.is_none() && c.name == "tuple" && c.args.is_empty())
}

/// What the callers of the function that takes `r` give at its place: whether
/// any was read, whether each one answers at once, and who gives a list.
struct Given {
    any: bool,
    all_set: bool,
    any_list: bool,
    list_by: Option<String>,
}

fn callers(cx: &Cx, r: NodeId) -> Given {
    let t = cx.t;
    let mut v = Given { any: false, all_set: true, any_list: false, list_by: None };
    let Some(d) = param(cx, r) else { return v };
    let Some(home) = cx.above(d.node).find(|a| cx.kind(*a) == Kind::Function) else { return v };
    let Some(pos) = t.with_role(home, Role::Param).position(|p| p == d.node) else { return v };
    let pos = if t.with_role(home, Role::Param).next().is_some_and(|p| matches!(t.name(p), "self" | "cls" | "this")) {
        match pos.checked_sub(1) {
            Some(p) => p,
            None => return v,
        }
    } else {
        pos
    };
    if cx.project.is_some() {
        if let Some((any, all, list, by)) = cx.project.and_then(|p| p.given.get(&(t.name(home).to_owned(), pos))) {
            v.any = *any;
            v.all_set = *all;
            v.any_list = *list;
            v.list_by = by.clone();
        }
        return v;
    }
    for call in cx.calls_of(t.name(home)) {
        // Its own calls may hand this very parameter on: they say nothing of
        // what the callers of the project give.
        if t.subtree(home).contains(&call) {
            continue;
        }
        let Some(c) = cx.called(call) else { continue };
        let named = c.args.iter().copied().find(|a| cx.kind(*a) == Kind::NamedArg && t.name(*a) == t.name(r));
        let arg = named.and_then(|a| t.child(a, Role::Value)).or_else(|| c.args.get(pos).copied().filter(|a| cx.kind(*a) != Kind::NamedArg));
        let Some(a) = arg else { continue };
        v.any = true;
        v.all_set &= set_like(cx, a);
        if list_like(cx, a) {
            v.any_list = true;
            if v.list_by.is_none() {
                let h = cx.home(call);
                if h != 0 && !t.name(h).is_empty() {
                    v.list_by = Some(t.name(h).to_owned());
                }
            }
        }
    }
    v
}

fn std_find(cx: &Cx, id: NodeId) -> Option<(NodeId, NodeId)> {
    let c = cx.called(id).filter(|c| c.name == "find" && c.args.len() == 3)?;
    let list = cx.called(c.args[0]).filter(|b| matches!(b.name, "begin" | "cbegin"))?.recv?;
    Some((list, c.args[2]))
}

/// `(list, element, test)` of a comprehension with one plain clause.
fn comprehension(cx: &Cx, id: NodeId) -> Option<(NodeId, String, Option<NodeId>)> {
    let t = cx.t;
    (cx.kind(id) == Kind::Comp).then_some(())?;
    let clauses: Vec<NodeId> = t.children(id).filter(|c| cx.kind(*c) == Kind::Clause).collect();
    let [c] = clauses[..] else { return None };
    let target = t.child(c, Role::Target).filter(|x| cx.kind(*x) == Kind::Name)?;
    let guards: Vec<NodeId> = t.with_role(c, Role::Guard).collect();
    (guards.len() <= 1 && t.with_role(c, Role::Target).count() == 1).then_some(())?;
    Some((t.child(c, Role::Iter)?, t.name(target).to_owned(), guards.first().map(|g| first_equality(cx, *g))))
}

/// `y => y.k === x.k`: the key of `y`, and the other side.
pub fn keyed(cx: &Cx, f: NodeId) -> Option<((String, NodeId), NodeId)> {
    let t = cx.t;
    let params: Vec<NodeId> = t.with_role(f, Role::Param).collect();
    let [p] = params[..] else { return None };
    (t.child(p, Role::Pattern).is_none()).then_some(())?;
    let body: Vec<NodeId> = t.children(t.child(f, Role::Body)?).collect();
    let [r] = body[..] else { return None };
    let value = if cx.kind(r) == Kind::Return { t.child(r, Role::Value)? } else { r };
    let elem = t.name(p).to_owned();
    let (key, what) = equality(cx, value, &elem)?;
    Some(((elem, key), what))
}

/// Splits `y.k == x.k` between the side of `elem` and the other one.
fn equality(cx: &Cx, id: NodeId, elem: &str) -> Option<(NodeId, NodeId)> {
    let t = cx.t;
    let n = t.node(id);
    // `a.equals(b)`, `Objects.equals(a, b)`
    if let Some(c) = cx.called(id).filter(|c| c.name == "equals" && matches!(t.lang, Lang::Java | Lang::Kotlin)) {
        let sides = match (c.recv, &c.args[..]) {
            (Some(l), [r]) => (l, *r),
            (Some(o), [l, r]) if cx.text(o) == "Objects" => (*l, *r),
            _ => return None,
        };
        return split(cx, sides, elem);
    }
    (n.kind == Kind::Binary && n.op == Op::Eq).then_some(())?;
    if cx.js() && !cx.text(id).contains("===") {
        return None;
    }
    split(cx, (t.child(id, Role::Left)?, t.child(id, Role::Right)?), elem)
}

fn split(cx: &Cx, (l, r): (NodeId, NodeId), elem: &str) -> Option<(NodeId, NodeId)> {
    let t = cx.t;
    let (on_l, on_r) = (cx.names_in(l).iter().any(|x| x == elem), cx.names_in(r).iter().any(|x| x == elem));
    let (key, what) = match (on_l, on_r) {
        (true, false) => (l, r),
        (false, true) => (r, l),
        _ => return None,
    };
    // The key depends on nothing else, and the value looked for is not a constant.
    let own = cx.names_in(key).iter().all(|x| x == elem || t.subtree(key).any(|k| t.node(k).role == Role::Callee && t.name(k) == x));
    let constant = matches!(cx.kind(what), Kind::Literal | Kind::Template);
    (own && !constant).then_some((key, what))
}
