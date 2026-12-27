//! One function out of two: walk both trees together and turn what differs
//! into parameters.
use crate::interp::{Hole, Prog, Turn};
use crate::text;
use crate::world::Names;
use sci_uast::{flag, Kind, NodeId, Op, Role, Tree};
use std::collections::HashMap;
use std::rc::Rc;

/// A place where the two functions differ.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Parameter {
    pub left: String,
    pub right: String,
    /// The difference is the name of an attribute or method, not a value.
    pub attribute: bool,
    /// What differs is whole statements: the parameter says which are done.
    pub option: bool,
}

#[derive(Default)]
pub struct Aligned {
    pub parameters: Vec<Parameter>,
    /// Expressions of the merged function outside of its parameters, and
    /// places where a parameter is used.
    pub shared: usize,
    pub places: usize,
    pub holes: HashMap<NodeId, Hole>,
    /// Made with options: `turns`, `renamed` and `given` are to be used.
    pub optional: bool,
    /// Blocks of the first function, as the merged one runs them for the second.
    pub turns: HashMap<NodeId, Rc<[Turn]>>,
    /// What the merged function calls the locals of the second one.
    pub renamed: HashMap<NodeId, Rc<str>>,
    /// The parameter of the first function each one of the second stands for.
    pub given: Vec<Option<usize>>,
}

struct Walk<'a, 't> {
    a: &'a mut Prog<'t>,
    b: &'a mut Prog<'t>,
    names: &'a mut Names,
    /// Local names of the first function and what the second one calls them.
    to: HashMap<u32, u32>,
    from: HashMap<u32, u32>,
    out: Aligned,
    /// How many times some statements may be in one function only.
    options: usize,
    /// Nodes in those statements.
    apart: usize,
    /// Functions written inside the two, around this place.
    inner: usize,
}

/// `None` when the functions do not have the same shape. With `options`, that
/// many times one may do some statements the other does not, or does otherwise,
/// provided most of the work is shared.
pub fn align<'t>(a: &mut Prog<'t>, b: &mut Prog<'t>, names: &mut Names, options: usize) -> Option<Aligned> {
    let (ra, rb) = (a.root, b.root);
    let mut walk = Walk {
        a,
        b,
        names,
        to: HashMap::new(),
        from: HashMap::new(),
        out: Aligned::default(),
        options,
        apart: 0,
        inner: 0,
    };
    let (ta, tb) = (walk.a.tree, walk.b.tree);
    let (pa, pb): (Vec<_>, Vec<_>) = (ta.with_role(ra, Role::Param).collect(), tb.with_role(rb, Role::Param).collect());
    if options == 0 && pa.len() != pb.len() || ta.lang != tb.lang {
        return None;
    }
    // Lists of other lengths: the body tells which stands for which.
    for (p, q) in pa.iter().zip(&pb).filter(|_| pa.len() == pb.len()) {
        let (x, y) = (walk.a.sym(*p, walk.names), walk.b.sym(*q, walk.names));
        if ta.node(*p).flags != tb.node(*q).flags || !walk.rename(x, y) {
            return None;
        }
    }
    let (ba, bb) = (ta.child(ra, Role::Body)?, tb.child(rb, Role::Body)?);
    if !walk.node(ba, bb) {
        return None;
    }
    if options > 0 {
        walk.settle(&pa, &pb);
        walk.out.optional = true;
    }
    let apart = walk.apart;
    let mut out = walk.out;
    out.places = out.holes.len() + out.parameters.iter().filter(|p| p.option).count();
    let mut n = ba;
    while n < ba + ta.node(ba).size {
        if let Some(Hole::Value(_)) = out.holes.get(&n) {
            n += ta.node(n).size;
            continue;
        }
        let expression = matches!(ta.node(n).kind, Kind::Call | Kind::Member | Kind::Index | Kind::Binary | Kind::Unary
            | Kind::Literal | Kind::Name | Kind::Template | Kind::This);
        out.shared += (expression && !out.holes.contains_key(&n)) as usize;
        n += 1;
    }
    (apart * APART <= ta.node(ba).size as usize).then_some(out)
}

/// The statements of one function only are this many times smaller than it.
const APART: usize = 3;

fn children(tree: &Tree, id: NodeId) -> Vec<NodeId> {
    let kind = tree.node(id).kind;
    tree.children(id)
        .filter(|c| {
            let n = tree.node(*c);
            // Types and docstrings do not run.
            !(n.role == Role::Type && !matches!(kind, Kind::Catch | Kind::Cast | Kind::Composite))
                && n.role != Role::Decorator
                && !(kind == Kind::Block && n.kind == Kind::Literal && n.op == Op::Str)
        })
        .collect()
}

type Saved = (Vec<Parameter>, HashMap<NodeId, Hole>, HashMap<NodeId, Rc<[Turn]>>, HashMap<u32, u32>, HashMap<u32, u32>, usize, usize, usize);

/// Pairs of statements that look like each other, in order, that share the most.
fn twins(a: &Tree, b: &Tree, p: &[NodeId], q: &[NodeId]) -> Vec<(usize, usize)> {
    let words = |t: &Tree, id: NodeId| {
        let mut all: Vec<(Kind, Op, String)> =
            t.subtree(id).take(256).map(|n| (t.node(n).kind, t.node(n).op, t.name(n).to_owned())).collect();
        all.sort_unstable();
        all
    };
    let (left, right): (Vec<_>, Vec<_>) = (p.iter().map(|s| words(a, *s)).collect(), q.iter().map(|s| words(b, *s)).collect());
    let like = |i: usize, j: usize| {
        let (x, y) = (&left[i], &right[j]);
        if a.node(p[i]).kind != b.node(q[j]).kind {
            return 0;
        }
        // Another name or value still counts for a half.
        let common = |key: &dyn Fn(&(Kind, Op, String)) -> String| {
            let mut left: Vec<String> = x.iter().map(key).collect();
            y.iter().filter(|w| left.iter().position(|v| *v == key(w)).map(|i| left.swap_remove(i)).is_some()).count()
        };
        let score = common(&|w| format!("{w:?}")) + common(&|w| format!("{:?}{:?}", w.0, w.1));
        if 2 * score >= x.len() + y.len() { score } else { 0 }
    };
    let (n, m) = (p.len(), q.len());
    if n * m > 4_096 {
        return Vec::new();
    }
    let mut best = vec![vec![0; m + 1]; n + 1];
    let mut pair = vec![vec![0; m]; n];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            pair[i][j] = like(i, j);
            let both = if pair[i][j] > 0 { pair[i][j] + best[i + 1][j + 1] } else { 0 };
            best[i][j] = both.max(best[i + 1][j]).max(best[i][j + 1]);
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < n && j < m {
        if pair[i][j] > 0 && best[i][j] == pair[i][j] + best[i + 1][j + 1] {
            out.push((i, j));
            (i, j) = (i + 1, j + 1);
        } else if best[i][j] == best[i + 1][j] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// A few words for some statements.
fn gist(tree: &Tree, statements: &[NodeId]) -> String {
    let one = |id: NodeId| {
        let node = tree.node(id);
        let part = |role| tree.child(id, role).map(|c| written(tree, c)).unwrap_or_default();
        match node.kind {
            Kind::If => format!("if {} ...", part(Role::Cond)),
            Kind::Let | Kind::Assign => format!("{} = {}", part(Role::Target), part(Role::Value)),
            // A `break` made into a value.
            Kind::Return if tree.subtree(id).take(3).any(|n| tree.node(n).kind == Kind::Literal && tree.node(n).is(flag::ADDED)) => {
                let word = tree.subtree(id).find(|n| tree.node(*n).kind == Kind::Literal);
                word.map_or("", |n| tree.name(n)).trim_matches('"').to_owned()
            }
            Kind::Return => format!("return {}", part(Role::Value)),
            Kind::Call | Kind::Member | Kind::Name => written(tree, id),
            kind => format!("{kind:?}").to_lowercase(),
        }
    };
    match statements {
        [] => "nothing".into(),
        [s] => one(*s),
        [s, ..] => format!("{} and {} more", one(*s), statements.len() - 1),
    }
}

impl Walk<'_, '_> {
    fn rename(&mut self, x: u32, y: u32) -> bool {
        *self.to.entry(x).or_insert(y) == y && *self.from.entry(y).or_insert(x) == x
    }

    /// Is the name bound by the function, so that a caller cannot give it?
    fn local(&mut self, first: bool, id: NodeId) -> bool {
        let p = if first { &mut *self.a } else { &mut *self.b };
        let root = p.root;
        let name = p.sym(id, self.names);
        if p.locals(root, self.names).contains(&name) {
            return true;
        }
        // Names of nested functions and comprehensions.
        p.tree.subtree(root).any(|n| {
            let node = p.tree.node(n);
            node.sym == p.tree.node(id).sym
                && (node.kind == Kind::Param || node.role == Role::Target && node.kind == Kind::Name)
        })
    }

    fn closed(&mut self, first: bool, id: NodeId) -> bool {
        let tree = if first { self.a.tree } else { self.b.tree };
        tree.subtree(id).all(|n| match tree.node(n).kind {
            Kind::Name => !self.local(first, n),
            Kind::This | Kind::Super | Kind::Function | Kind::Yield | Kind::Assign | Kind::Let | Kind::Return
            | Kind::Block | Kind::Opaque | Kind::Unread | Kind::Spread | Kind::NamedArg | Kind::Entry => false,
            Kind::Literal => !tree.node(n).is(flag::ADDED),
            _ => true,
        })
    }

    fn hole(&mut self, x: NodeId, y: NodeId, attribute: bool) -> bool {
        let (ta, tb) = (self.a.tree, self.b.tree);
        let parameter = if attribute {
            Parameter { left: ta.name(x).into(), right: tb.name(y).into(), attribute, option: false }
        } else {
            let value = |t: &Tree, n: NodeId| {
                let node = t.node(n);
                !matches!(node.role, Role::Target | Role::Type | Role::Body | Role::Then | Role::Else | Role::Catch)
                    || matches!(node.role, Role::Then | Role::Else) && node.kind != Kind::Block && node.kind != Kind::If
            };
            if !value(ta, x) || !value(tb, y) || !self.giveable(true, x) || !self.giveable(false, y) {
                return false;
            }
            Parameter { left: written(ta, x), right: written(tb, y), attribute, option: false }
        };
        self.out.holes.insert(x, if attribute { Hole::Attribute(y) } else { Hole::Value(y) });
        if !self.out.parameters.contains(&parameter) {
            self.out.parameters.push(parameter);
        }
        true
    }

    fn node(&mut self, x: NodeId, y: NodeId) -> bool {
        // A failure below may still be one difference here.
        let saved = self.saved();
        if stacker::maybe_grow(256 * 1024, 2 * 1024 * 1024, || self.same(x, y)) {
            return true;
        }
        self.restore(saved);
        if self.options > 0 && self.inner == 0 && self.a.tree.node(x).kind == Kind::Block && self.b.tree.node(y).kind == Kind::Block {
            let saved = self.saved();
            if self.sequence(x, y) {
                return true;
            }
            self.restore(saved);
        }
        self.hole(x, y, false)
    }

    fn saved(&self) -> Saved {
        let out = &self.out;
        (out.parameters.clone(), out.holes.clone(), out.turns.clone(), self.to.clone(), self.from.clone(), self.options, self.apart, self.inner)
    }

    fn restore(&mut self, saved: Saved) {
        let out = &mut self.out;
        (out.parameters, out.holes, out.turns, self.to, self.from, self.options, self.apart, self.inner) = saved;
    }

    /// Two blocks where some statements have no twin.
    fn sequence(&mut self, x: NodeId, y: NodeId) -> bool {
        let (ta, tb) = (self.a.tree, self.b.tree);
        let (p, q) = (children(ta, x), children(tb, y));
        let mut twins = twins(ta, tb, &p, &q).into_iter().peekable();
        let (mut i, mut j) = (0, 0);
        let mut turns = Vec::new();
        while i < p.len() || j < q.len() {
            let (to, from) = (i, j);
            // As far as the next two that become one.
            let next = loop {
                let Some((k, l)) = twins.next() else { break (p.len(), q.len()) };
                let saved = self.saved();
                if self.node(p[k], q[l]) {
                    break (k, l);
                }
                self.restore(saved);
            };
            (i, j) = next;
            let (mine, others) = (&p[to..i], &q[from..j]);
            if !mine.is_empty() || !others.is_empty() {
                let defers = |t: &Tree, l: &[NodeId]| l.iter().any(|s| t.node(*s).kind == Kind::Defer);
                if self.options == 0 || defers(ta, mine) || defers(tb, others) {
                    return false;
                }
                self.options -= 1;
                self.apart += [(ta, mine), (tb, others)].iter().flat_map(|(t, l)| l.iter().map(|s| t.node(*s).size as usize)).sum::<usize>();
                self.out.parameters.push(Parameter { left: gist(ta, mine), right: gist(tb, others), attribute: false, option: true });
                turns.extend(others.iter().map(|s| Turn::Other(*s)));
            }
            if i < p.len() {
                turns.push(Turn::Own(p[i]));
                (i, j) = (i + 1, j + 1);
            }
        }
        self.out.turns.insert(x, turns.into());
        true
    }

    /// Give the locals of the second function their names in the merged one.
    fn settle(&mut self, pa: &[NodeId], pb: &[NodeId]) {
        let root = self.b.root;
        let mine = self.a.locals(self.a.root, self.names);
        for n in self.b.tree.subtree(root).skip(1) {
            if !matches!(self.b.tree.node(n).kind, Kind::Name | Kind::Param | Kind::Function) || !self.local(false, n) {
                continue;
            }
            let name = self.b.sym(n, self.names);
            let new = match self.from.get(&name) {
                Some(new) => *new,
                // A name of its own, which may mean something else in the other.
                None if mine.contains(&name) => self.names.id(&format!("{}'", self.b.tree.name(n))),
                None => name,
            };
            self.out.renamed.insert(n, self.names.text(new));
        }
        let first: Vec<u32> = pa.iter().map(|p| self.a.sym(*p, self.names)).collect();
        for q in pb {
            let name = self.b.sym(*q, self.names);
            let of = self.from.get(&name).and_then(|x| first.iter().position(|p| p == x));
            self.out.given.push(of);
        }
    }

    /// Can the caller give this value? Its own arguments too, when options are.
    fn giveable(&mut self, first: bool, id: NodeId) -> bool {
        if self.closed(first, id) {
            return true;
        }
        let p = if first { &mut *self.a } else { &mut *self.b };
        let name = p.tree.node(id).sym;
        self.options > 0
            && p.tree.node(id).kind == Kind::Name
            && p.tree.with_role(p.root, Role::Param).any(|q| p.tree.node(q).sym == name)
            && !p.tree.subtree(p.root).any(|n| p.tree.node(n).sym == name && p.tree.node(n).role == Role::Target)
    }

    fn same(&mut self, x: NodeId, y: NodeId) -> bool {
        let (ta, tb) = (self.a.tree, self.b.tree);
        let (n, m) = (*ta.node(x), *tb.node(y));
        if n.kind != m.kind || n.op != m.op || n.flags != m.flags || n.role != m.role {
            return false;
        }
        let mut attribute = false;
        match n.kind {
            Kind::Name | Kind::Function | Kind::Param => {
                let (i, j) = (self.a.sym(x, self.names), self.b.sym(y, self.names));
                match (self.local(true, x), self.local(false, y)) {
                    (true, true) if !self.rename(i, j) => return false,
                    (false, false) if i != j => return false,
                    (p, q) if p != q => return false,
                    _ => {}
                }
            }
            Kind::Literal => {
                let text = |t: &Tree, id: NodeId| match n.op {
                    Op::Str | Op::Char | Op::Bytes => text::string(t.name(id), t.lang),
                    _ => t.name(id).to_owned(),
                };
                return text(ta, x) == text(tb, y);
            }
            Kind::Member => attribute = ta.name(x) != tb.name(y),
            Kind::Template => {
                // The text around the holes; the holes are compared below.
                let around = |t: &Tree, id: NodeId| {
                    let node = t.node(id);
                    let holes: Vec<_> = t
                        .with_role(id, Role::Part)
                        .map(|p| t.node(p))
                        .map(|p| ((p.start - node.start) as usize, (p.end - node.start) as usize))
                        .collect();
                    format!("{:?}", text::template(t.name(id), &holes, t.lang))
                };
                if around(ta, x) != around(tb, y) {
                    return self.template(x, y);
                }
            }
            _ if ta.name(x) != tb.name(y) => return false,
            _ => {}
        }
        let (p, q) = (children(ta, x), children(tb, y));
        if p.len() != q.len() {
            return false;
        }
        self.inner += usize::from(n.kind == Kind::Function);
        if !p.into_iter().zip(q).all(|(x, y)| self.node(x, y)) {
            return false;
        }
        self.inner -= usize::from(n.kind == Kind::Function);
        !attribute || self.hole(x, y, true)
    }

    /// `f"[{x}]"` and `f"({x})"`: the text is the parameter.
    fn template(&mut self, x: NodeId, y: NodeId) -> bool {
        let (ta, tb) = (self.a.tree, self.b.tree);
        let (p, q) = (children(ta, x), children(tb, y));
        if p.len() != q.len() || !p.into_iter().zip(q).all(|(x, y)| self.node(x, y)) {
            return false;
        }
        self.out.holes.insert(x, Hole::Template(y));
        let parameter = Parameter { left: ta.name(x).into(), right: tb.name(y).into(), attribute: false, option: false };
        if !self.out.parameters.contains(&parameter) {
            self.out.parameters.push(parameter);
        }
        true
    }
}

/// Source-like text of a small expression.
pub fn written(tree: &Tree, id: NodeId) -> String {
    let node = tree.node(id);
    let part = |role| tree.child(id, role).map(|c| written(tree, c)).unwrap_or_default();
    match node.kind {
        Kind::Name | Kind::Literal | Kind::Template | Kind::Type => tree.name(id).into(),
        Kind::Composite => format!("{} {{ ... }}", part(Role::Type)),
        Kind::Member => format!("{}.{}", part(Role::Object), tree.name(id)),
        Kind::Call => {
            let args: Vec<String> = tree.with_role(id, Role::Arg).map(|c| written(tree, c)).collect();
            format!("{}({})", part(Role::Callee), args.join(", "))
        }
        Kind::List | Kind::Tuple | Kind::Set => {
            let items: Vec<String> = tree.children(id).map(|c| written(tree, c)).collect();
            format!("[{}]", items.join(", "))
        }
        _ => tree.dump(id).chars().take(120).collect(),
    }
}
