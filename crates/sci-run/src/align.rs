//! One function out of two: walk both trees together and turn what differs
//! into parameters.
use crate::interp::{Hole, Prog, Turn};
use crate::text;
use crate::world::Names;
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, Tree};
use std::collections::HashMap;
use std::rc::Rc;

/// What the two values of a parameter are in the source, when that is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ParamKind {
    /// Neither a regular expression nor a list.
    Other,
    /// A regular expression on both sides.
    Regex,
    /// A list on both sides, with the number of entries on each side.
    List(u32, u32),
}

/// A place where the two functions differ.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Parameter {
    pub left: String,
    pub right: String,
    /// The difference is the name of an attribute or method, not a value.
    pub attribute: bool,
    /// What differs is whole statements: the parameter says which are done.
    pub option: bool,
    /// A value of no account on each side, under declared return types that
    /// differ: not one parameter. `left` and `right` are those types.
    pub types: bool,
    /// What the two values are in the source.
    pub kind: ParamKind,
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
                && !(kind == Kind::Block && n.kind == Kind::Literal && n.op == Op::Str && tree.lang != sci_uast::Lang::Swift)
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
                let word = word.map_or("", |n| tree.name(n)).trim_matches('"');
                // The marker of a block that runs on is not a value of the source.
                if word == "goes on after these lines" { "goes on".into() } else { word.to_owned() }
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

/// What two values are in the source: written as lists, or as regular
/// expressions.
fn param_kind(ta: &Tree, x: NodeId, tb: &Tree, y: NodeId) -> ParamKind {
    let list = |t: &Tree, id: NodeId| match t.node(id).kind {
        Kind::List | Kind::Set | Kind::Tuple => Some(t.children(id).count() as u32),
        _ => None,
    };
    if let (Some(a), Some(b)) = (list(ta, x), list(tb, y)) {
        return ParamKind::List(a, b);
    }
    if ta.node(x).op == Op::Regex && tb.node(y).op == Op::Regex {
        return ParamKind::Regex;
    }
    ParamKind::Other
}

/// The kind of two statements told by their gist, from what each gives.
fn gist_kind(ta: &Tree, mine: &[NodeId], tb: &Tree, others: &[NodeId]) -> ParamKind {
    match (mine, others) {
        ([a], [b]) => match (ta.child(*a, Role::Value), tb.child(*b, Role::Value)) {
            (Some(x), Some(y)) => param_kind(ta, x, tb, y),
            _ => ParamKind::Other,
        },
        _ => ParamKind::Other,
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

    /// Whether `id` calls the function itself by its own name.
    fn own_call(&mut self, first: bool, id: NodeId) -> bool {
        let (tree, root) = if first { (self.a.tree, self.a.root) } else { (self.b.tree, self.b.root) };
        fn bare(name: &str) -> &str {
            name.rsplit(['.', ':']).next().unwrap_or(name)
        }
        let own = bare(tree.name(root));
        if own.is_empty() || bare(tree.name(id)) != own {
            return false;
        }
        // In a language with overloading, a call by this name may be to another.
        if matches!(tree.lang, Lang::Swift | Lang::Java | Lang::Kotlin | Lang::CSharp | Lang::Cpp)
            && tree.functions().any(|g| g != root && bare(tree.name(g)) == own)
        {
            return false;
        }
        // A bare name in a method is the method itself only where it is called
        // on `this` without saying so.
        let implicit = matches!(tree.lang, Lang::Java | Lang::Kotlin | Lang::CSharp | Lang::Swift | Lang::Ruby | Lang::Cpp);
        implicit || crate::interp::enclosing_class(tree, root).is_none()
    }

    /// Whether `id` is `this.<itself>` on its side.
    fn on_this(&mut self, first: bool, id: NodeId) -> bool {
        let tree = if first { self.a.tree } else { self.b.tree };
        tree.child(id, Role::Object).is_some_and(|o| tree.node(o).kind == Kind::This) && self.own_call(first, id)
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
            Parameter { left: ta.name(x).into(), right: tb.name(y).into(), attribute, option: false, types: false, kind: ParamKind::Other }
        } else {
            let value = |t: &Tree, n: NodeId| {
                let node = t.node(n);
                !matches!(node.role, Role::Target | Role::Type | Role::Body | Role::Then | Role::Else | Role::Catch)
                    || matches!(node.role, Role::Then | Role::Else) && node.kind != Kind::Block && node.kind != Kind::If
            };
            if !value(ta, x) || !value(tb, y) || !self.giveable(true, x) || !self.giveable(false, y) {
                return false;
            }
            let (left, right) = (written(ta, x), written(tb, y));
            // A format whose value has another type on each side is not one
            // parameter: no value of one type formats rightly for both copies.
            let typed = match (formatted_type(ta, self.a.root, x), formatted_type(tb, self.b.root, y)) {
                (Some(a), Some(b)) if a.replace(' ', "") != b.replace(' ', "") => Some((a, b)),
                _ => None,
            };
            // No value of no account can stand for another under another return
            // type: no parameter of a typed language holds both.
            match typed.or_else(|| no_account(&left, &right).then(|| return_types(ta, self.a.root, tb, self.b.root)).flatten()) {
                Some((types_left, types_right)) => Parameter { left: types_left, right: types_right, attribute, option: false, types: true, kind: ParamKind::Other },
                None => Parameter { left, right, attribute, option: false, types: false, kind: param_kind(ta, x, tb, y) },
            }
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
                self.out.parameters.push(Parameter { left: gist(ta, mine), right: gist(tb, others), attribute: false, option: true, types: false, kind: gist_kind(ta, mine, tb, others) });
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
                    // Each side calling itself by its own name is the same call.
                    (false, false) if i != j && !(self.own_call(true, x) && self.own_call(false, y)) => return false,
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
            Kind::Member => attribute = ta.name(x) != tb.name(y) && !(self.on_this(true, x) && self.on_this(false, y)),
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
        let parameter = Parameter { left: ta.name(x).into(), right: tb.name(y).into(), attribute: false, option: false, types: false, kind: ParamKind::Other };
        if !self.out.parameters.contains(&parameter) {
            self.out.parameters.push(parameter);
        }
        true
    }
}

/// Both values are of no account: `0`, `nil`, `None`, `false` or no text.
fn no_account(left: &str, right: &str) -> bool {
    fn blank(text: &str) -> bool {
        let text = text.trim();
        matches!(text, "false" | "nil" | "None" | "null" | "undefined" | "\"\"" | "''") || text.parse::<f64>().is_ok_and(|n| n == 0.0)
    }
    left != right && blank(left) && blank(right)
}

/// The declared return types of two functions when they differ, the first
/// part in which they do when both declare several.
pub(crate) fn return_types(a: &Tree, ra: NodeId, b: &Tree, rb: NodeId) -> Option<(String, String)> {
    let declared = |tree: &Tree, root: NodeId| tree.child(root, Role::Type).map(|t| written(tree, t)).filter(|t| !t.is_empty());
    let (left, right) = (declared(a, ra)?, declared(b, rb)?);
    if left == right {
        return None;
    }
    let parts = |text: &str| -> Option<Vec<String>> {
        let text = text.trim();
        let inner = text.strip_prefix('(')?.strip_suffix(')')?;
        let mut depth = 0i32;
        for (i, c) in text.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 && i < text.len() - 1 {
                        return None;
                    }
                }
                _ => {}
            }
        }
        if depth != 0 {
            return None;
        }
        let (mut parens, mut brackets, mut braces) = (0, 0, 0);
        let mut out = Vec::new();
        let mut cur = String::new();
        for c in inner.chars() {
            match c {
                '(' => parens += 1,
                ')' => parens -= 1,
                '[' => brackets += 1,
                ']' => brackets -= 1,
                '{' => braces += 1,
                '}' => braces -= 1,
                _ => {}
            }
            if c == ',' && parens == 0 && brackets == 0 && braces == 0 {
                out.push(cur.trim().to_owned());
                cur = String::new();
            } else {
                cur.push(c);
            }
        }
        out.push(cur.trim().to_owned());
        Some(out)
    };
    match (parts(&left), parts(&right)) {
        (Some(l), Some(r)) if l.len() == r.len() => l.into_iter().zip(r).find(|(x, y)| x != y),
        _ => Some((left, right)),
    }
}

/// An operator as a reader writes it: `is-not` is two words.
fn op_text(op: Op) -> String {
    op.word().replace('-', " ")
}

/// Source-like text of a small expression: built from the tree, as a reader
/// would write it, never the tree itself.
pub fn written(tree: &Tree, id: NodeId) -> String {
    let node = tree.node(id);
    let part = |role| tree.child(id, role).map(|c| written(tree, c)).unwrap_or_default();
    match node.kind {
        Kind::Name | Kind::Template | Kind::Type => tree.name(id).into(),
        Kind::Literal => {
            let name = tree.name(id);
            // A marker a lifted block returns is a way of leaving, not a value.
            if node.is(flag::ADDED) {
                return match name.trim_matches('"') {
                    "goes on after these lines" => "goes on".into(),
                    "break" => "break".into(),
                    "continue" => "continue".into(),
                    _ => name.into(),
                };
            }
            name.into()
        }
        Kind::This | Kind::Super => {
            let name = tree.name(id);
            if name.is_empty() { node.kind.word().into() } else { name.into() }
        }
        Kind::Composite => format!("{} {{ ... }}", part(Role::Type)),
        Kind::Member => {
            let object = part(Role::Object);
            if object.is_empty() { tree.name(id).into() } else { format!("{object}.{}", tree.name(id)) }
        }
        Kind::Call => {
            let args: Vec<String> = tree.with_role(id, Role::Arg).map(|c| written(tree, c)).collect();
            format!("{}({})", part(Role::Callee), args.join(", "))
        }
        Kind::List | Kind::Set => {
            let items: Vec<String> = tree.children(id).map(|c| written(tree, c)).collect();
            format!("[{}]", items.join(", "))
        }
        Kind::Tuple => {
            let items: Vec<String> = tree.children(id).map(|c| written(tree, c)).collect();
            // Only a tuple of one in Python is written with its comma.
            let comma = if items.len() == 1 && tree.lang == Lang::Python { "," } else { "" };
            format!("({}{comma})", items.join(", "))
        }
        Kind::Map => {
            let items: Vec<String> = tree.children(id).map(|c| written(tree, c)).collect();
            format!("{{{}}}", items.join(", "))
        }
        Kind::Entry => {
            let value = part(Role::Value);
            let key = tree.child(id, Role::Key).map_or_else(|| tree.name(id).to_owned(), |k| written(tree, k));
            if key.is_empty() { value } else { format!("{key}: {value}") }
        }
        Kind::Index => {
            let indexes: Vec<String> = tree.with_role(id, Role::Index).map(|c| written(tree, c)).collect();
            format!("{}[{}]", part(Role::Object), indexes.join(", "))
        }
        Kind::Slice => {
            let (lo, hi) = (part(Role::Lo), part(Role::Hi));
            match (lo.is_empty(), hi.is_empty()) {
                (false, false) => format!("{lo}..{hi}"),
                (false, true) => format!("{lo}.."),
                (true, false) => format!("..{hi}"),
                (true, true) => "..".into(),
            }
        }
        Kind::Range => {
            let (lo, hi) = (part(Role::Lo), part(Role::Hi));
            let dots = if node.is(flag::INCLUSIVE) { "..=" } else { ".." };
            match (lo.is_empty(), hi.is_empty()) {
                (false, false) => format!("{lo}{dots}{hi}"),
                (false, true) => format!("{lo}{dots}"),
                (true, false) => format!("{dots}{hi}"),
                (true, true) => dots.into(),
            }
        }
        Kind::Unary => {
            let value = part(Role::Value);
            match node.op {
                Op::Neg => format!("-{value}"),
                Op::Pos => format!("+{value}"),
                Op::BitNot => format!("~{value}"),
                Op::Not if matches!(tree.lang, Lang::Python | Lang::Ruby) => format!("not {value}"),
                Op::Not => format!("!{value}"),
                Op::Deref => format!("*{value}"),
                Op::Ref => format!("&{value}"),
                Op::RefMut => format!("&mut {value}"),
                Op::Await => format!("await {value}"),
                Op::TypeOf => format!("typeof {value}"),
                Op::SizeOf => format!("sizeof {value}"),
                Op::Void => format!("(void){value}"),
                Op::Receive => format!("<-{value}"),
                Op::Defined => format!("defined {value}"),
                Op::Try => format!("{value}?"),
                Op::NonNull => format!("{value}!"),
                op => {
                    let word = op_text(op);
                    if word.is_empty() {
                        value
                    } else if word.chars().all(|c| c.is_alphanumeric() || c == ' ') {
                        format!("{word} {value}")
                    } else {
                        format!("{word}{value}")
                    }
                }
            }
        }
        Kind::Binary => format!("{} {} {}", part(Role::Left), op_text(node.op), part(Role::Right)),
        Kind::Assign | Kind::Let => {
            let targets: Vec<String> = tree.with_role(id, Role::Target).map(|c| written(tree, c)).collect();
            let values: Vec<String> = tree.with_role(id, Role::Value).map(|c| written(tree, c)).collect();
            let targets = targets.join(", ");
            if values.is_empty() {
                targets
            } else if node.op == Op::None {
                format!("{targets} = {}", values.join(", "))
            } else {
                format!("{targets} {}= {}", op_text(node.op), values.join(", "))
            }
        }
        Kind::NamedArg => {
            let value = part(Role::Value);
            if tree.lang == Lang::Python { format!("{}={value}", tree.name(id)) } else { format!("{}: {value}", tree.name(id)) }
        }
        Kind::Spread => format!("*{}", part(Role::Value)),
        Kind::Cast => {
            let (ty, value) = (part(Role::Type), part(Role::Value));
            if ty.is_empty() { value } else { format!("({ty}){value}") }
        }
        Kind::Return => {
            let value = part(Role::Value);
            if value.is_empty() { "return".into() } else { format!("return {value}") }
        }
        Kind::Throw => format!("throw {}", part(Role::Value)),
        Kind::Yield | Kind::YieldFrom => {
            let value = part(Role::Value);
            if value.is_empty() { "yield".into() } else { format!("yield {value}") }
        }
        Kind::Break | Kind::Continue => {
            let name = tree.name(id);
            let word = node.kind.word();
            if name.is_empty() { word.into() } else { format!("{word} {name}") }
        }
        Kind::Goto => {
            let name = tree.name(id);
            if name.is_empty() { "goto".into() } else { format!("goto {name}") }
        }
        Kind::If => format!("if {} ...", part(Role::Cond)),
        Kind::Function => {
            let params: Vec<String> =
                tree.with_role(id, Role::Param).map(|c| if tree.name(c).is_empty() { written(tree, c) } else { tree.name(c).into() }).collect();
            format!("({}) ...", params.join(", "))
        }
        Kind::Block => {
            let mut items: Vec<String> = tree.children(id).take(3).map(|c| written(tree, c)).collect();
            if tree.children(id).count() > items.len() {
                items.push("...".into());
            }
            items.join("; ")
        }
        Kind::Comp => format!("{} ...", part(Role::Value)),
        kind => kind.word().into(),
    }
}

/// Whether the text holds a conversion: `%lld`, `%.3f`, a bare `%` does not.
fn has_conversion(text: &str) -> bool {
    let mut rest = text;
    while let Some(at) = rest.find('%') {
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix('%') {
            rest = after;
            continue;
        }
        let rest = rest.trim_start_matches(|c: char| matches!(c, '-' | '+' | '#' | ' ' | '0'..='9' | '.' | '*' | 'h' | 'l' | 'L' | 'z' | 'j' | 't' | 'q'));
        if rest.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
            return true;
        }
    }
    false
}

/// The declared type of the value a format literal formats, when the literal
/// is the format of a printf-like call and the value is a parameter.
fn formatted_type(tree: &Tree, root: NodeId, literal: NodeId) -> Option<String> {
    let node = tree.node(literal);
    if node.kind != Kind::Literal || node.op != Op::Str || !has_conversion(tree.name(literal)) {
        return None;
    }
    let call = tree.parents()[literal as usize];
    if call == sci_uast::NONE || tree.node(call).kind != Kind::Call {
        return None;
    }
    let callee = tree.child(call, Role::Callee)?;
    if !tree.name(callee).ends_with("printf") {
        return None;
    }
    let args: Vec<NodeId> = tree.with_role(call, Role::Arg).collect();
    let at = args.iter().position(|&a| a == literal)?;
    let value = *args.get(at + 1)?;
    if tree.node(value).kind != Kind::Name {
        return None;
    }
    let name = tree.name(value);
    let param = tree.with_role(root, Role::Param).find(|&p| tree.name(p) == name)?;
    let text = written(tree, tree.child(param, Role::Type)?);
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(tree: &Tree, kind: Kind) -> NodeId {
        tree.subtree(0).find(|id| tree.node(*id).kind == kind).expect("a node of this kind")
    }

    #[test]
    fn an_expression_is_shown_as_written_not_as_a_tree() {
        let tree = sci_langs::read("a.c", "unsigned f(const unsigned char *p) { *out = rd(p, 8); return a[2]; }\n").expect("c");
        assert_eq!(written(&tree, find(&tree, Kind::Unary)), "*out");
        assert!(!written(&tree, find(&tree, Kind::Assign)).contains("unary"), "{}", written(&tree, find(&tree, Kind::Assign)));
        assert_eq!(written(&tree, find(&tree, Kind::Index)), "a[2]");
        let tree = sci_langs::read("a.py", "def f(a, i):\n    return a[i] + 1\n").expect("python");
        assert_eq!(written(&tree, find(&tree, Kind::Binary)), "a[i] + 1");
        let tree = sci_langs::read("a.py", "def f(g):\n    return g(lambda x: x + 1)\n").expect("python");
        let lambda = tree.subtree(0).rev().find(|id| tree.node(*id).kind == Kind::Function).expect("a lambda");
        let said = written(&tree, lambda);
        assert!(said.contains("x") && !said.contains("param:"), "{said}");
    }

    #[test]
    fn lists_and_patterns_are_known_from_the_source() {
        let (ta, tb) = (sci_langs::read("a.py", "x = [1, 2]\n").expect("python"), sci_langs::read("b.py", "x = [1, 2, 3]\n").expect("python"));
        assert_eq!(param_kind(&ta, find(&ta, Kind::List), &tb, find(&tb, Kind::List)), ParamKind::List(2, 3));
        let (ta, tb) = (sci_langs::read("a.js", "const r = /[0-9]+/;\n").expect("js"), sci_langs::read("b.js", "const r = /[a-z]+/;\n").expect("js"));
        let re = |t: &Tree| t.subtree(0).find(|id| t.node(*id).op == Op::Regex).expect("a pattern");
        assert_eq!(param_kind(&ta, re(&ta), &tb, re(&tb)), ParamKind::Regex);
    }

    #[test]
    fn no_account_values_under_different_return_types_are_no_parameter() {
        assert!(no_account("0", "nil") && no_account("None", "\"\"") && no_account("false", "0"));
        assert!(!no_account("0", "1") && !no_account("x", "nil") && !no_account("0", "0"));
        let go = |ret: &str, zero: &str| {
            format!("package g\n\ntype Store struct {{ waiting int }}\n\nfunc (s *Store) Wait(count int, timeout int) {ret} {{\nif s.waiting >= 10 {{\nreturn {zero}, false, nil\n}}\ns.waiting++\nreturn {zero}, false, nil\n}}\n")
        };
        let aligned = |a: &str, b: &str| {
            let (ta, tb) = (sci_langs::read("a.go", a).expect("go"), sci_langs::read("b.go", b).expect("go"));
            let (fa, fb) = (find(&ta, Kind::Function), find(&tb, Kind::Function));
            let mut names = crate::world::Names::default();
            let (mut pa, mut pb) = (crate::interp::Prog::new(&ta, fa, &mut names), crate::interp::Prog::new(&tb, fb, &mut names));
            align(&mut pa, &mut pb, &mut names, 1).expect("aligned")
        };
        let parameters = aligned(&go("(int, bool, error)", "0"), &go("([]string, bool, error)", "nil").replace("Wait(count int, timeout int)", "Wait(timeout int)")).parameters;
        assert!(parameters.iter().any(|p| p.types && p.left == "int" && p.right == "[]string"), "{parameters:?}");
        // Under one return type, the same pair of values is a parameter.
        let parameters = aligned(&go("(int, bool, error)", "0"), &go("(int, bool, error)", "nil").replace("Wait(count int, timeout int)", "Wait(timeout int)")).parameters;
        assert!(parameters.iter().any(|p| !p.types && p.left == "0" && p.right == "nil"), "{parameters:?}");
        assert!(!parameters.iter().any(|p| p.types), "{parameters:?}");
    }
}
