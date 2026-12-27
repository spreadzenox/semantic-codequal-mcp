//! Looking for one value among many: every way the ten languages write it.
use crate::facts::{Cx, Shape};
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
            (cx.shape(r) == Shape::List && cx.place(r).is_some()).then_some(())?;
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
            (listed(cx, list)).then_some(())?;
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
                (Lang::Php, None, "in_array") if c.args.len() >= 2 => return (cx.shape(c.args[1]) != Shape::Map).then(|| found(c.args[1], c.args[0], false))?,
                (Lang::JavaScript | Lang::TypeScript, Some(r), "includes") if c.args.len() == 1 => return listed(cx, r).then(|| found(r, c.args[0], false))?,
                (Lang::Ruby, Some(r), "include?" | "member?") if c.args.len() == 1 => return listed(cx, r).then(|| found(r, c.args[0], false))?,
                (Lang::Rust, Some(r), "contains") if c.args.len() == 1 => return listed(cx, r).then(|| found(r, cx.bare(c.args[0]), false))?,
                (Lang::CSharp, Some(r), "Contains") if c.args.len() == 1 => return listed(cx, r).then(|| found(r, c.args[0], false))?,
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
                (Lang::CSharp, "Any" | "Exists") => Gives::Found,
                (Lang::Rust, "find") => Gives::Item,
                (Lang::Rust, "any") => Gives::Found,
                _ => return None,
            };
            if gives == Gives::Position && t.node(up).kind == Kind::Binary {
                return None;
            }
            let (key, what) = keyed(cx, f)?;
            Some(Search { whole: id, list, what, negated: false, gives, key: Some(key), looped: false })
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
    (n.kind == Kind::Binary && n.op == Op::Eq).then_some(())?;
    if cx.js() && !cx.text(id).contains("===") {
        return None;
    }
    let (l, r) = (t.child(id, Role::Left)?, t.child(id, Role::Right)?);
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
