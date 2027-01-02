//! What a function gives to those it calls, and how large it is: enough to see,
//! without running anything, that two calls ask for the same thing.
use super::facts::{At, Reader};
use crate::facts::{Def, How};
use crate::size::{self, Level};
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role};

/// Something as large as something else, that another function knows.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Like {
    #[default]
    Nothing,
    /// The parameter of that name.
    Param(String),
    /// What this call answers.
    Call(NodeId),
}

/// What stands for a name in an argument.
#[derive(Clone, Debug, PartialEq)]
pub enum Origin {
    Param(String),
    /// Set once in the function around.
    Here(String),
    /// A part of the object that the function around belongs to.
    Own,
    /// Another value at each turn, or at each look.
    Moves,
}

/// A place outside of the program, as its path is written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Target {
    /// Variables of the function replaced by their value, `<name>` for a parameter.
    pub text: String,
    pub params: Vec<String>,
    /// Another one each time.
    pub moves: bool,
}

/// One argument.
#[derive(Clone, Debug)]
pub struct Given {
    pub at: usize,
    pub key: Option<String>,
    /// As written, `\u{1}` for each of `names`.
    pub text: String,
    pub names: Vec<Origin>,
    pub level: Level,
    pub why: String,
    pub like: Like,
    pub spot: Target,
}

/// The object a method is called on, among the arguments.
pub const OBJECT: usize = usize::MAX;
/// The position of a parameter that takes all that is left.
pub const REST: usize = usize::MAX - 1;

/// One loop over something, its own turns included.
#[derive(Clone, Debug)]
pub struct Round {
    pub at: At,
    /// Keeps only some of what it goes through.
    pub picks: bool,
}

impl Reader<'_, '_> {
    /// What defines the name `id`, in the nearest function that does.
    pub(super) fn origin(&self, id: NodeId) -> Vec<Def> {
        let cx = self.cx;
        let defs = cx.defs(id);
        for scope in cx.above(id).filter(|a| self.of.contains_key(a)).chain([0]) {
            let own: Vec<Def> = defs.iter().filter(|d| {
                // A parameter belongs to its function, found right above it.
                self.scope(d.node) == scope
            }).copied().collect();
            if !own.is_empty() {
                return own;
            }
        }
        Vec::new()
    }

    pub(super) fn scope(&self, id: NodeId) -> NodeId {
        self.cx.above(id).find(|a| self.of.contains_key(a)).unwrap_or(0)
    }

    /// Is this the parameter of a function, or of a lambda that a loop runs?
    fn of_function(&self, d: &Def) -> bool {
        d.how == How::Param && self.of.contains_key(&self.cx.up[d.node as usize])
    }

    pub(super) fn named_origin(&self, id: NodeId) -> Option<Origin> {
        let (cx, t) = (self.cx, self.cx.t);
        let name = t.name(id).to_owned();
        let defs = self.origin(id);
        let Some(first) = defs.first() else {
            // Of another module, or of the language: the same for everybody.
            return None;
        };
        if self.scope(first.node) == 0 && !self.of_function(first) {
            return if defs.len() == 1 { None } else { Some(Origin::Moves) };
        }
        Some(match &defs[..] {
            [d] if self.of_function(d) => Origin::Param(name),
            [d] if matches!(d.how, How::Set | How::Part) && matches!(cx.kind(d.node), Kind::Let | Kind::Assign) && cx.repeats(d.node).is_empty() && !self.changed_here(id) => Origin::Here(name),
            _ => Origin::Moves,
        })
    }

    /// Filled again by the loops around `id`: another value at each turn.
    fn changed_here(&self, id: NodeId) -> bool {
        let cx = self.cx;
        let Some(p) = cx.place(id) else { return false };
        let root = p.split('.').next().unwrap_or(&p);
        cx.repeats(id).iter().any(|r| r.bound.iter().any(|b| b == root) || r.body.iter().any(|b| !cx.changes(&p, b, false).is_empty()))
    }

    /// How large `id` is, and what decides it when that is not known here.
    pub(super) fn like(&self, id: NodeId, depth: u32) -> Like {
        let (cx, t) = (self.cx, self.cx.t);
        let id = cx.bare(id);
        if depth > 12 {
            return Like::Nothing;
        }
        match cx.kind(id) {
            Kind::Name => {
                let defs = self.origin(id);
                let [d] = &defs[..] else { return Like::Nothing };
                if self.of_function(d) {
                    return Like::Param(t.name(id).to_owned());
                }
                let Some(v) = d.value else { return Like::Nothing };
                // `const [rows, setRows] = useState([])`: what the setter is given.
                if cx.called(v).is_some_and(|c| c.name == "useState") {
                    let setter = t.with_role(d.node, Role::Target).flat_map(|x| cx.names_in(x)).nth(1);
                    return setter.map_or(Like::Nothing, |s| self.set_by(&s, depth));
                }
                if d.how == How::Set || d.how == How::Part && t.child(d.node, Role::Target).is_some_and(|x| cx.kind(x) == Kind::Name) { self.like(v, depth + 1) } else { Like::Nothing }
            }
            Kind::Call => {
                let Some(c) = cx.called(id) else { return Like::Nothing };
                if size::same(c.name) {
                    let of = match c.recv {
                        Some(r) if !matches!(cx.text(r), "Array" | "Object" | "maps" | "slices") => Some(r),
                        _ => c.args.first().copied(),
                    };
                    return of.map_or(Like::Nothing, |o| self.like(o, depth + 1));
                }
                if c.name == "useMemo" {
                    let body = c.args.first().and_then(|f| t.child(*f, Role::Body)).filter(|b| cx.kind(*b) != Kind::Block);
                    return body.map_or(Like::Nothing, |b| self.like(b, depth + 1));
                }
                Like::Call(id)
            }
            Kind::Binary | Kind::If => t.children(id).map(|x| self.like(x, depth + 1)).find(|l| *l != Like::Nothing).unwrap_or_default(),
            Kind::List => t.children(id).filter(|c| cx.kind(*c) == Kind::Spread).filter_map(|c| t.child(c, Role::Value)).map(|x| self.like(x, depth + 1)).find(|l| *l != Like::Nothing).unwrap_or_default(),
            Kind::Index if t.child(id, Role::Index).is_some_and(|i| cx.kind(i) == Kind::Slice) => t.child(id, Role::Object).map_or(Like::Nothing, |o| self.like(o, depth + 1)),
            _ => Like::Nothing,
        }
    }

    /// What `setRows(…)` or `.then(setRows)` puts there.
    fn set_by(&self, setter: &str, depth: u32) -> Like {
        let (cx, t) = (self.cx, self.cx.t);
        for call in cx.calls_of(setter) {
            if let Some(a) = t.child(call, Role::Arg) {
                let l = self.like(a, depth + 1);
                if l != Like::Nothing {
                    return l;
                }
            }
        }
        for n in 0..t.nodes.len() as NodeId {
            if cx.kind(n) == Kind::Name && t.name(n) == setter && t.node(n).role == Role::Arg {
                let from = cx.called(cx.up[n as usize]).filter(|c| c.name == "then").and_then(|c| c.recv);
                if let Some(r) = from {
                    return self.like(r, depth + 1);
                }
            }
        }
        Like::Nothing
    }

    pub(super) fn given(&self, call: NodeId) -> Vec<Given> {
        let (cx, t) = (self.cx, self.cx.t);
        let Some(c) = cx.called(call) else { return Vec::new() };
        let mut out = Vec::new();
        let mut one = |at: usize, key: Option<String>, v: NodeId| {
            let s = size::size(cx, v);
            let (text, names) = self.written(v);
            out.push(Given { at, key, text, names, level: s.level, why: s.why, like: self.like(v, 0), spot: self.target(v, 0) });
        };
        for (i, a) in c.args.iter().take(8).enumerate() {
            // The label was taken off for who only reads the value.
            let up = cx.up[*a as usize];
            if t.lang == Lang::Swift && cx.kind(up) == Kind::NamedArg {
                one(i, Some(t.name(up).to_owned()), *a);
                continue;
            }
            match cx.kind(*a) {
                Kind::NamedArg => one(i, Some(t.name(*a).to_owned()), t.child(*a, Role::Value).unwrap_or(*a)),
                Kind::Map if t.children(*a).count() < 12 => {
                    one(i, None, *a);
                    for e in t.children(*a).filter(|e| cx.kind(*e) == Kind::Entry) {
                        if let Some(v) = t.child(e, Role::Value) {
                            one(i, Some(t.name(e).to_owned()), v);
                        }
                    }
                }
                _ => one(i, None, *a),
            }
        }
        if let Some(r) = c.recv {
            one(OBJECT, None, r);
        }
        out
    }

    /// The path that `id` says, through the variables of the function.
    pub(super) fn target(&self, id: NodeId, depth: u32) -> Target {
        let (cx, t) = (self.cx, self.cx.t);
        let id = cx.bare(id);
        let mut out = Target::default();
        if matches!(cx.kind(id), Kind::Map | Kind::Function | Kind::Comp | Kind::List) || t.node(id).size > 60 {
            out.moves = true;
            return out;
        }
        let (text, names) = self.written(id);
        let mut holes = names.iter();
        for c in text.chars() {
            if c != '\u{1}' {
                out.text.push(c);
                continue;
            }
            match holes.next() {
                Some(Origin::Own) => out.text.push_str("this"),
                Some(Origin::Param(n)) if matches!(n.as_str(), "self" | "cls" | "this") => out.text.push_str("this"),
                Some(Origin::Param(n)) => {
                    out.text.push_str(&format!("<{n}>"));
                    out.params.push(n.clone());
                }
                Some(Origin::Here(n)) if depth < 4 => {
                    let value = t.subtree(id).find(|x| cx.kind(*x) == Kind::Name && t.name(*x) == n).and_then(|x| self.origin(x).first().and_then(|d| d.value));
                    let inner = value.map_or(Target { moves: true, ..Target::default() }, |v| self.target(v, depth + 1));
                    out.text.push_str(&inner.text);
                    out.params.extend(inner.params);
                    out.moves |= inner.moves;
                }
                _ => out.moves = true,
            }
        }
        out.moves |= holes.next().is_some() || out.text.len() > 300;
        out
    }

    /// `items` for `self.items`: held by the class around, or by a part of it written in another file.
    fn field(&self, n: NodeId) -> bool {
        let (cx, t) = (self.cx, self.cx.t);
        t.name(n).starts_with(|c: char| c.is_lowercase() || c == '_') && cx.defs(n).iter().all(|d| cx.kind(d.node) == Kind::Let && cx.up.get(d.node as usize).is_some_and(|p| *p != sci_uast::NONE && cx.kind(*p) == Kind::Class))
    }

    /// The text with holes for what the function around decides.
    fn written(&self, id: NodeId) -> (String, Vec<Origin>) {
        let (cx, t) = (self.cx, self.cx.t);
        let from = t.node(id).start as usize;
        let source = cx.text(id);
        let (mut text, mut names, mut done) = (String::new(), Vec::new(), 0usize);
        for n in t.subtree(id) {
            let k = cx.kind(n);
            // Another answer each time.
            if k == Kind::Spread || k == Kind::Call && cx.called(n).is_some_and(|c| changes(c.name)) || t.node(n).is(flag::NEW) && !cx.text(n).contains("Date(") {
                names.push(Origin::Moves);
            }
            // `pushover_key` is `self.pushover_key` where nothing else defines it.
            let bare = t.lang == Lang::Swift && k == Kind::Name && names_a_value(cx, n) && self.field(n);
            let own = bare || k == Kind::This || t.lang == Lang::Ruby && k == Kind::Name && t.name(n).starts_with(|c: char| c.is_lowercase() || c == '@') && cx.defs(n).is_empty();
            if !own && (k != Kind::Name || !names_a_value(cx, n)) {
                continue;
            }
            // The names of a lambda inside the argument are part of what is written.
            if self.cx.vars(cx.home(n)).get(t.name(n)).is_some_and(|v| v.defs.iter().any(|d| t.subtree(id).contains(&d.node))) {
                continue;
            }
            let Some(o) = (if own { Some(Origin::Own) } else { self.named_origin(n) }) else { continue };
            let (a, b) = (t.node(n).start as usize - from, t.node(n).end as usize - from);
            if a < done || b > source.len() || !source.is_char_boundary(a) || !source.is_char_boundary(b) {
                continue;
            }
            text.push_str(&source[done..a]);
            text.push('\u{1}');
            if bare {
                text.push('.');
                text.push_str(t.name(n));
            }
            names.push(o);
            done = b;
        }
        text.push_str(&source[done..]);
        if text.len() > 400 {
            // Two long texts are the same only when they are the same place.
            text = format!("{}#{id}", text.chars().take(200).collect::<String>());
        }
        // A hole that stands for no place in the text comes last: it only says that the value moves.
        (text.split_whitespace().collect::<Vec<_>>().join(" "), names)
    }

    /// Every loop over something, and every sort.
    pub(super) fn rounds(&mut self) {
        let (cx, t) = (self.cx, self.cx.t);
        for id in 0..t.nodes.len() as NodeId {
            let (body, picks) = match cx.kind(id) {
                Kind::Loop => (t.child(id, Role::Body), false),
                Kind::Comp => (t.children(id).find(|c| cx.kind(*c) != Kind::Clause), t.children(id).any(|c| t.child(c, Role::Guard).is_some())),
                Kind::Function if cx.each_of(id).is_some() => (t.child(id, Role::Body), cx.called(cx.up[id as usize]).is_some_and(|c| matches!(c.name, "filter" | "find" | "select" | "Where" | "findIndex" | "detect" | "some" | "Any" | "any?" | "findLast"))),
                _ => continue,
            };
            let Some(body) = body else { continue };
            let at = self.at(body);
            if at.turns.iter().all(|x| x.over.is_empty()) || at.pace.is_some() && at.turns.is_empty() {
                continue;
            }
            self.out.rounds.push(Round { at, picks });
        }
    }

    /// How much each function gives back.
    pub(super) fn gives(&mut self) {
        let (cx, t) = (self.cx, self.cx.t);
        for f in 1..self.out.funs.len() {
            let node = self.out.funs[f].node;
            if cx.kind(node) != Kind::Function {
                continue;
            }
            let mut values: Vec<NodeId> = Vec::new();
            match t.child(node, Role::Body) {
                Some(b) if cx.kind(b) != Kind::Block => values.push(b),
                Some(b) => values.extend(t.subtree(b).filter(|n| cx.kind(*n) == Kind::Return && self.scope(*n) == node).filter_map(|n| t.child(n, Role::Value))),
                None => {}
            }
            // `new Promise((resolve) => … resolve(rows))`
            let promised: Vec<NodeId> = values.iter().filter(|v| cx.called(**v).is_some_and(|c| c.name == "Promise")).flat_map(|v| t.subtree(*v)).filter(|n| cx.called(*n).is_some_and(|c| c.name == "resolve" && c.recv.is_none())).filter_map(|n| t.child(n, Role::Arg)).collect();
            values.extend(promised);
            let best = values.iter().map(|v| (size::size(cx, *v), *v)).max_by_key(|s| s.0.level);
            if let Some((s, v)) = best {
                let like = self.like(v, 0);
                let fun = &mut self.out.funs[f];
                fun.gives = Some((s.level, s.why, like));
            }
        }
    }
}

fn names_a_value(cx: &crate::facts::Cx, n: NodeId) -> bool {
    let r = cx.t.node(n).role;
    r != Role::Callee && r != Role::Type || cx.t.node(n).op != Op::None
}

/// Calls that never answer the same twice.
fn changes(n: &str) -> bool {
    matches!(n, "random" | "randint" | "uuid4" | "uuid" | "randomUUID" | "now" | "time" | "nanoid" | "next" | "pop" | "shift" | "read" | "recv" | "perf_counter" | "monotonic" | "utcnow" | "getTime")
}
