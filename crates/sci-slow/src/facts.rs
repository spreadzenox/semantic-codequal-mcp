//! What a file says of its variables and loops, without running anything.
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, Tree, NONE};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

/// How a value may be held; enough to know what a search costs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    List,
    Set,
    Map,
    Text,
    Number,
    /// A queue or a lazy sequence: neither indexed nor searched.
    Other,
    Unknown,
}

/// Something that runs its body several times.
#[derive(Clone, Debug)]
pub struct Repeat {
    /// The `Loop`, the iterating `Call`, or the `Comp`.
    pub node: NodeId,
    /// What it goes through, when it is a value.
    pub over: Option<NodeId>,
    /// Nodes run at each turn.
    pub body: Vec<Range<NodeId>>,
    /// Names given a new value at each turn by the construct itself.
    pub bound: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// `x = value`.
    Set,
    /// One of several targets, or a pattern.
    Part,
    /// `x += value`.
    Aug,
    Param,
    /// Element of the value.
    Each,
    Other,
}

#[derive(Clone, Copy, Debug)]
pub struct Def {
    pub node: NodeId,
    pub how: How,
    pub value: Option<NodeId>,
    pub ty: Option<NodeId>,
}

/// Every place where a function names a variable.
#[derive(Default)]
pub struct Var {
    pub defs: Vec<Def>,
    pub uses: Vec<NodeId>,
}

type Vars = Rc<HashMap<String, Var>>;

pub struct Cx<'a> {
    pub t: &'a Tree,
    pub src: &'a str,
    pub up: Vec<NodeId>,
    pub project: Option<&'a crate::Calls>,
    /// What the models of this file declare: `(model, relation)`, to many or not.
    pub relations: HashMap<(String, String), bool>,
    vars: RefCell<HashMap<NodeId, Vars>>,
    /// Sizes already read; one being read is unknown to itself.
    pub sizes: RefCell<HashMap<NodeId, crate::size::Size>>,
    shapes: RefCell<HashMap<NodeId, Shape>>,
    calls: std::cell::OnceCell<HashMap<&'a str, Vec<NodeId>>>,
}

/// `obj.name(args)`, `name(args)` or `mod.name(args)`.
#[derive(Clone, Debug)]
pub struct Called<'a> {
    pub recv: Option<NodeId>,
    pub name: &'a str,
    pub args: Vec<NodeId>,
}

/// Methods that run their function once per element.
const EACH: &[&str] = &[
    "each", "forEach", "map", "filter", "reduce", "reduceRight", "some", "every", "find", "findIndex", "flatMap", "findLast",
    "each_with_index", "each_with_object", "inject", "select", "reject", "collect", "any?", "all?", "none?", "sort_by",
    "group_by", "Select", "Where", "Any", "All", "Aggregate", "ForEach", "SelectMany", "for_each", "filter_map", "retain",
    "fold", "find_each", "detect", "flat_map", "partition", "sum_by", "each_slice", "each_pair", "each_value", "each_key",
    "max_by", "min_by", "sum", "count", "any", "all", "position", "First", "FirstOrDefault", "Single", "SingleOrDefault", "Count",
    "Sum", "ToDictionary", "OrderBy", "GroupBy", "transform", "to_h", "index_by",
];
const EACH_FN: &[&str] = &["array_map", "array_filter", "array_walk", "array_reduce", "usort"];

/// The changes of a collection, by name.
const CHANGES: &[&str] = &[
    "append", "push", "push_back", "emplace_back", "Add", "add", "extend", "AddRange", "insert", "Insert", "pop", "pop_back",
    "popleft", "pop_front", "remove", "Remove", "RemoveAt", "RemoveAll", "clear", "Clear", "sort", "Sort", "sort!", "reverse", "Reverse",
    "shift", "unshift", "splice", "prepend", "delete", "delete_at", "delete_if", "discard", "update", "set", "setdefault",
    "popitem", "<<", "concat", "merge!", "map!", "select!", "reject!", "uniq!", "compact!", "fill", "erase", "retain", "drain",
    "truncate", "resize", "assign", "push_front", "appendleft", "put", "store", "swap", "dedup", "sort_by", "sort_unstable", "sort_by_key",
    "Enqueue", "Dequeue", "Push", "Pop", "write", "WriteString", "Append", "push_str", "add_all", "addAll", "UnionWith", "TryAdd", "flatten!",
];
const CHANGES_FN: &[&str] = &[
    "array_push", "array_pop", "array_shift", "array_unshift", "array_splice", "sort", "usort", "ksort", "asort", "rsort", "uasort",
    "shuffle", "delete", "next",
];

impl<'a> Cx<'a> {
    pub fn new(t: &'a Tree, src: &'a str) -> Self {
        Cx { t, src, project: None, up: t.parents(), relations: crate::trips::relations(t, src).into_iter().collect(), vars: RefCell::default(), sizes: RefCell::default(), shapes: RefCell::default(), calls: Default::default() }
    }

    /// Calls of this file to something named `name`.
    pub fn calls_of(&self, name: &str) -> Vec<NodeId> {
        let all = self.calls.get_or_init(|| {
            let mut out: HashMap<&'a str, Vec<NodeId>> = HashMap::new();
            for id in 0..self.t.nodes.len() as NodeId {
                if let Some(c) = self.called(id) {
                    out.entry(c.name).or_default().push(id);
                }
            }
            out
        });
        all.get(name).cloned().unwrap_or_default()
    }

    pub fn text(&self, id: NodeId) -> &'a str {
        let n = self.t.node(id);
        self.src.get(n.start as usize..n.end as usize).unwrap_or("")
    }

    pub fn kind(&self, id: NodeId) -> Kind {
        self.t.node(id).kind
    }

    pub fn js(&self) -> bool {
        matches!(self.t.lang, Lang::JavaScript | Lang::TypeScript)
    }

    pub fn above(&self, id: NodeId) -> impl Iterator<Item = NodeId> + use<'_, 'a> {
        let up = |p: NodeId| self.up.get(p as usize).copied().filter(|p| *p != NONE);
        std::iter::successors(up(id), move |p| up(*p))
    }

    /// The named function around `id`, else the module: one namespace.
    pub fn home(&self, id: NodeId) -> NodeId {
        self.above(id)
            .find(|p| self.kind(*p) == Kind::Function && !self.lambda(*p))
            .unwrap_or(0)
    }

    pub fn lambda(&self, f: NodeId) -> bool {
        let n = self.t.node(f);
        n.sym == NONE || self.t.text(n.sym).is_empty() || n.is(flag::LAMBDA)
    }

    /// Parentheses are gone, `await e`, `e?`, `&e` and casts are looked through.
    pub fn bare(&self, mut id: NodeId) -> NodeId {
        loop {
            let n = self.t.node(id);
            let inner = match n.kind {
                Kind::Unary if matches!(n.op, Op::Await | Op::Try | Op::Ref | Op::RefMut | Op::Deref | Op::NonNull) => self.t.child(id, Role::Value),
                Kind::Cast | Kind::NamedArg | Kind::Item => self.t.child(id, Role::Value),
                _ => None,
            };
            match inner {
                Some(i) => id = i,
                None => return id,
            }
        }
    }

    pub fn called(&self, id: NodeId) -> Option<Called<'a>> {
        if self.kind(id) != Kind::Call {
            return None;
        }
        let callee = self.t.child(id, Role::Callee)?;
        let args = self.t.with_role(id, Role::Arg).collect();
        match self.kind(callee) {
            Kind::Name => Some(Called { recv: None, name: self.t.name(callee), args }),
            Kind::Member => Some(Called { recv: self.t.child(callee, Role::Object), name: self.t.name(callee), args }),
            _ => None,
        }
    }

    /// `a.b.c` of a call made on names alone: `slices.Contains`, `Array.from`.
    pub fn full(&self, id: NodeId) -> Option<String> {
        self.place(self.t.child(id, Role::Callee)?)
    }

    /// `x`, `self.x`, `a.b.c`; nothing else names a place.
    pub fn place(&self, id: NodeId) -> Option<String> {
        let id = self.bare(id);
        match self.kind(id) {
            Kind::Name => Some(self.t.name(id).to_owned()),
            Kind::This => Some("this".into()),
            Kind::Member => {
                let object = self.t.child(id, Role::Object)?;
                Some(format!("{}.{}", self.place(object)?, self.t.name(id)))
            }
            _ => None,
        }
    }

    // ---- loops --------------------------------------------------------------

    /// What repeats `id`, the innermost first, inside its function.
    pub fn repeats(&self, id: NodeId) -> Vec<Repeat> {
        let t = self.t;
        let mut out = Vec::new();
        let mut from = id;
        for p in self.above(id) {
            let role = t.node(from).role;
            match self.kind(p) {
                Kind::Loop if matches!(role, Role::Body | Role::Cond | Role::Step) => out.push(self.loop_of(p)),
                Kind::Comp => {
                    // A clause repeats what follows it.
                    let clauses: Vec<NodeId> = t.children(p).filter(|c| self.kind(*c) == Kind::Clause).collect();
                    let at = clauses.iter().position(|c| *c == from);
                    let guard = at.is_some() && t.subtree(from).contains(&id) && t.with_role(from, Role::Guard).any(|g| t.subtree(g).contains(&id));
                    let n = match at {
                        Some(i) => i + guard as usize,
                        None => clauses.len(),
                    };
                    for c in clauses[..n].iter().rev() {
                        out.push(Repeat {
                            node: p,
                            over: t.child(*c, Role::Iter),
                            body: vec![t.subtree(p)],
                            bound: t.with_role(*c, Role::Target).flat_map(|x| self.names_in(x)).collect(),
                        });
                    }
                }
                Kind::Function => {
                    if !self.lambda(p) {
                        break;
                    }
                    match self.each_of(p) {
                        Some(r) => out.push(r),
                        None => break,
                    }
                }
                Kind::Class => break,
                _ => {}
            }
            from = p;
        }
        out
    }

    fn loop_of(&self, n: NodeId) -> Repeat {
        let t = self.t;
        let mut bound: Vec<String> = t.with_role(n, Role::Target).flat_map(|x| self.names_in(x)).collect();
        for i in t.with_role(n, Role::Init) {
            bound.extend(t.with_role(i, Role::Target).flat_map(|x| self.names_in(x)));
        }
        let body = t.children(n).filter(|c| matches!(t.node(*c).role, Role::Body | Role::Cond | Role::Step)).map(|c| t.subtree(c)).collect();
        Repeat { node: n, over: t.child(n, Role::Iter).or_else(|| self.counted(n)), body, bound }
    }

    /// `n` of `i < n`: how far a counting loop goes.
    fn counted(&self, n: NodeId) -> Option<NodeId> {
        let cond = self.t.child(n, Role::Cond)?;
        let node = self.t.node(cond);
        if node.kind != Kind::Binary || self.t.node(n).op != Op::ForC {
            return None;
        }
        match node.op {
            Op::Lt | Op::Le | Op::Ne => self.t.child(cond, Role::Right),
            Op::Gt | Op::Ge => {
                // `for (i = n - 1; i >= 0; i--)`
                let init = self.t.child(n, Role::Init)?;
                self.t.child(init, Role::Value)
            }
            _ => None,
        }
    }

    /// The call that runs the lambda `f` once per element.
    fn each_of(&self, f: NodeId) -> Option<Repeat> {
        let call = self.up[f as usize];
        let c = self.called(call)?;
        if !c.args.contains(&f) {
            return None;
        }
        let over = match c.recv {
            Some(r) if EACH.contains(&c.name) => Some(r),
            Some(r) if matches!(c.name, "times" | "step" | "upto" | "downto") => Some(r),
            None if EACH_FN.contains(&c.name) => c.args.iter().copied().find(|a| *a != f),
            _ => return None,
        };
        let bound = self.t.with_role(f, Role::Param).flat_map(|p| {
            let mut v = vec![self.t.name(p).to_owned()];
            v.extend(self.t.with_role(p, Role::Pattern).flat_map(|x| self.names_in(x)));
            v
        });
        Some(Repeat { node: call, over, body: vec![self.t.subtree(f)], bound: bound.collect() })
    }

    pub fn names_in(&self, id: NodeId) -> Vec<String> {
        self.t.subtree(id).filter(|n| self.kind(*n) == Kind::Name).map(|n| self.t.name(n).to_owned()).collect()
    }

    // ---- variables ----------------------------------------------------------

    pub fn vars(&self, home: NodeId) -> Vars {
        if let Some(v) = self.vars.borrow().get(&home) {
            return v.clone();
        }
        let t = self.t;
        let mut out: HashMap<String, Var> = HashMap::new();
        let mut def = |name: &str, d: Def| out.entry(name.to_owned()).or_default().defs.push(d);
        let mut at = home + 1;
        let end = home + t.node(home).size;
        let mut uses = Vec::new();
        while at < end {
            let n = t.node(at);
            match n.kind {
                // The module sees only what is outside its functions.
                Kind::Function if home == 0 && !self.lambda(at) => {
                    at += n.size;
                    continue;
                }
                Kind::Let | Kind::Assign => {
                    let targets: Vec<NodeId> = t.with_role(at, Role::Target).collect();
                    let values: Vec<NodeId> = t.with_role(at, Role::Value).collect();
                    let ty = t.child(at, Role::Type);
                    for (i, target) in targets.iter().enumerate() {
                        let whole = matches!(self.kind(*target), Kind::Name | Kind::Member);
                        let value = if targets.len() == values.len() { values.get(i) } else { values.first() }.copied();
                        let how = match () {
                            _ if n.op != Op::None => How::Aug,
                            _ if whole && targets.len() == values.len().max(1) => How::Set,
                            _ => How::Part,
                        };
                        let d = Def { node: at, how, value, ty };
                        match self.place(*target) {
                            Some(p) if whole => def(&p, d),
                            _ if self.kind(*target) == Kind::Index => {}
                            _ => self.names_in(*target).iter().for_each(|p| def(p, d)),
                        }
                    }
                }
                Kind::Param => {
                    let d = Def { node: at, how: How::Param, value: t.child(at, Role::Default), ty: t.child(at, Role::Type) };
                    def(t.name(at), d);
                    for p in t.with_role(at, Role::Pattern) {
                        self.names_in(p).iter().for_each(|x| def(x, Def { value: None, ty: None, ..d }));
                    }
                }
                Kind::Loop | Kind::Clause => {
                    let targets: Vec<NodeId> = t.with_role(at, Role::Target).collect();
                    let how = if targets.len() == 1 && self.kind(targets[0]) == Kind::Name { How::Each } else { How::Part };
                    let d = Def { node: at, how, value: t.child(at, Role::Iter), ty: t.child(at, Role::Type) };
                    for x in targets {
                        self.names_in(x).iter().for_each(|p| def(p, d));
                    }
                }
                Kind::Item | Kind::Catch => {
                    let d = Def { node: at, how: How::Other, value: t.child(at, Role::Value), ty: None };
                    for x in t.with_role(at, Role::Target) {
                        self.names_in(x).iter().for_each(|p| def(p, d));
                    }
                }
                Kind::Name | Kind::Member => uses.push(at),
                _ => {}
            }
            at += 1;
        }
        for u in uses {
            // `a.b.c` is a use of `a.b.c`, of `a.b` and of `a`.
            if let Some(p) = self.place(u) {
                out.entry(p).or_default().uses.push(u);
            }
        }
        let out = Rc::new(out);
        self.vars.borrow_mut().insert(home, out.clone());
        out
    }

    /// Definitions of the variable `id` reads, in its function or its module.
    pub fn defs(&self, id: NodeId) -> Vec<Def> {
        let Some(p) = self.place(id) else { return Vec::new() };
        let home = self.home(id);
        let local = self.vars(home).get(&p).map(|v| v.defs.clone()).unwrap_or_default();
        if !local.is_empty() || home == 0 {
            return local;
        }
        if p.contains('.') {
            return self.fields(&p);
        }
        self.vars(0).get(&p).map(|v| v.defs.clone()).unwrap_or_default()
    }

    /// `self.x` where the other methods of the file set it.
    fn fields(&self, place: &str) -> Vec<Def> {
        let mut out = Vec::new();
        if let Some(field) = place.strip_prefix("this.").or_else(|| place.strip_prefix("self.")) {
            for f in self.t.functions().filter(|f| !self.lambda(*f)) {
                if let Some(v) = self.vars(f).get(place) {
                    out.extend(v.defs.iter().copied());
                }
            }
            for n in 0..self.t.nodes.len() as NodeId {
                if self.kind(n) == Kind::Let && self.up[n as usize] != NONE && self.home(n) == 0 {
                    let target = self.t.child(n, Role::Target).filter(|x| self.t.name(*x) == field);
                    if target.is_some() {
                        out.push(Def { node: n, how: How::Set, value: self.t.child(n, Role::Value), ty: self.t.child(n, Role::Type) });
                    }
                }
            }
        }
        out
    }

    /// Nodes of `range` that give `place` another value, whole or in part.
    /// `unknown` also counts the calls it is given to.
    pub fn changes(&self, place: &str, range: &Range<NodeId>, unknown: bool) -> Vec<NodeId> {
        let t = self.t;
        let mut out = Vec::new();
        let touches = |p: &str| p == place || place.strip_prefix(p).is_some_and(|r| r.starts_with('.'));
        for id in range.clone() {
            let n = t.node(id);
            match n.kind {
                Kind::Let | Kind::Assign => {
                    for target in t.with_role(id, Role::Target) {
                        let root = if self.kind(target) == Kind::Index { t.child(target, Role::Object).unwrap_or(target) } else { target };
                        let hit = match self.place(root) {
                            Some(p) => touches(&p),
                            None => self.names_in(target).iter().any(|p| touches(p)),
                        };
                        if hit {
                            out.push(id);
                        }
                    }
                }
                Kind::Delete => {
                    if t.children(id).any(|v| self.names_in(v).iter().any(|p| touches(p))) {
                        out.push(id);
                    }
                }
                Kind::Loop | Kind::Clause | Kind::Item => {
                    if t.with_role(id, Role::Target).any(|x| self.names_in(x).iter().any(|p| touches(p))) {
                        out.push(id);
                    }
                }
                Kind::Param => {
                    if touches(t.name(id)) {
                        out.push(id);
                    }
                }
                Kind::Binary if n.op == Op::Shl && matches!(t.lang, Lang::Ruby) => {
                    if t.child(id, Role::Left).and_then(|l| self.place(l)).is_some_and(|p| touches(&p)) {
                        out.push(id);
                    }
                }
                Kind::Call => {
                    let Some(c) = self.called(id) else { continue };
                    let on = c.recv.and_then(|r| self.place(r));
                    if let (Some(p), true) = (&on, CHANGES.contains(&c.name)) {
                        if touches(p) {
                            out.push(id);
                            continue;
                        }
                    }
                    let given = c.args.iter().any(|a| self.place(*a).is_some_and(|p| touches(&p)));
                    if given && (c.recv.is_none() && CHANGES_FN.contains(&c.name) && t.lang == Lang::Php || unknown && !self.harmless(&c)) {
                        out.push(id);
                    }
                }
                Kind::Unary if n.op == Op::RefMut => {
                    if t.child(id, Role::Value).and_then(|v| self.place(v)).is_some_and(|p| touches(&p)) {
                        out.push(id);
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Calls that read their arguments and keep nothing.
    fn harmless(&self, c: &Called) -> bool {
        matches!(
            c.name,
            "len" | "str" | "print" | "isinstance" | "enumerate" | "zip" | "sorted" | "min" | "max" | "sum" | "any" | "all" | "list" | "set" | "tuple"
                | "dict" | "range" | "repr" | "map" | "filter" | "reversed" | "iter" | "in_array" | "count" | "implode" | "array_merge" | "array_keys"
                | "array_values" | "isset" | "empty" | "Contains" | "Index" | "append" | "Join" | "join" | "log" | "debug" | "info" | "warn" | "warning"
                | "error" | "Printf" | "Println" | "Sprintf" | "Errorf" | "stringify" | "keys" | "values" | "entries" | "isArray" | "from" | "String" | "Number"
                | "println" | "format" | "includes" | "indexOf" | "concat" | "has" | "get" | "find" | "strlen" | "memcmp" | "strcmp" | "cap" | "copy"
        )
    }

    /// Nothing in `r` changes what `expr` evaluates to.
    pub fn stable(&self, expr: NodeId, r: &Repeat) -> bool {
        let t = self.t;
        for id in t.subtree(expr) {
            let n = t.node(id);
            match n.kind {
                Kind::Name | Kind::Member | Kind::This => {
                    // The callee of a call and the inner parts of a path are judged with it.
                    let parent = self.up[id as usize];
                    let within = t.subtree(expr).contains(&parent);
                    if within && self.kind(parent) == Kind::Member && t.node(id).role == Role::Object && self.place(parent).is_some() {
                        continue;
                    }
                    let mut id = id;
                    if t.node(id).role == Role::Callee {
                        match t.child(id, Role::Object) {
                            Some(o) => id = o,
                            None => continue,
                        }
                    }
                    let Some(p) = self.place(id) else { continue };
                    let root = p.split('.').next().unwrap_or("");
                    if r.bound.iter().any(|b| b == root) && !self.own_param(id, expr) {
                        return false;
                    }
                    if self.own_param(id, expr) {
                        continue;
                    }
                    if r.body.iter().any(|b| !self.changes(&p, b, true).is_empty()) {
                        return false;
                    }
                }
                Kind::Yield | Kind::YieldFrom | Kind::Assign => return false,
                _ => {}
            }
        }
        true
    }

    /// A name bound by a lambda or a comprehension that is part of `expr`.
    fn own_param(&self, id: NodeId, expr: NodeId) -> bool {
        let Some(p) = self.place(id) else { return false };
        let root = p.split('.').next().unwrap_or("").to_owned();
        let inside = self.t.subtree(expr);
        self.above(id).take_while(|a| inside.contains(a)).any(|a| match self.kind(a) {
            Kind::Function => self.t.with_role(a, Role::Param).any(|q| self.t.name(q) == root || self.t.with_role(q, Role::Pattern).any(|x| self.names_in(x).contains(&root))),
            Kind::Comp => self.t.children(a).any(|c| self.t.with_role(c, Role::Target).any(|x| self.names_in(x).contains(&root))),
            _ => false,
        })
    }

    /// The statement `id` belongs to, inside the nearest block written as one.
    pub fn statement(&self, id: NodeId) -> Option<NodeId> {
        let mut at = id;
        loop {
            let p = self.up[at as usize];
            if p == NONE {
                return None;
            }
            if matches!(self.kind(p), Kind::Block | Kind::Module) && self.written(p) {
                return Some(at);
            }
            at = p;
        }
    }

    /// Can a statement be added to this block?
    fn written(&self, block: NodeId) -> bool {
        let text = self.text(block);
        match self.t.lang {
            _ if self.kind(block) == Kind::Module => true,
            Lang::Python | Lang::Ruby => {
                // `if x: return y` on one line, and the body of a lambda, take no other statement.
                let first = self.t.children(block).next().map_or(self.t.node(block).start, |c| self.t.node(c).start) as usize;
                let line = self.src[..first.min(self.src.len())].rfind('\n').map_or(0, |i| i + 1);
                self.src[line..first].trim().is_empty()
            }
            _ => text.starts_with('{') || self.src[..self.t.node(block).start as usize].trim_end().ends_with(['{', ':']),
        }
    }

    pub fn indent(&self, at: NodeId) -> &'a str {
        let start = self.t.node(at).start as usize;
        let line = self.src[..start].rfind('\n').map_or(0, |i| i + 1);
        let before = &self.src[line..start];
        &before[..before.len() - before.trim_start().len()]
    }

    pub fn line(&self, at: u32) -> u32 {
        self.src.as_bytes()[..(at as usize).min(self.src.len())].iter().filter(|b| **b == b'\n').count() as u32 + 1
    }

    // ---- shapes -------------------------------------------------------------

    pub fn shape(&self, id: NodeId) -> Shape {
        self.shape_in(id, 0)
    }

    fn shape_in(&self, id: NodeId, depth: u32) -> Shape {
        let id = self.bare(id);
        if let Some(s) = self.shapes.borrow().get(&id) {
            return *s;
        }
        self.shapes.borrow_mut().insert(id, Shape::Unknown);
        let s = self.shape_of(id, depth);
        self.shapes.borrow_mut().insert(id, s);
        s
    }

    fn shape_of(&self, id: NodeId, depth: u32) -> Shape {
        if depth > 20 {
            return Shape::Unknown;
        }
        let t = self.t;
        let n = t.node(id);
        match n.kind {
            Kind::List | Kind::Tuple => Shape::List,
            Kind::Set => Shape::Set,
            Kind::Map => Shape::Map,
            Kind::Template => Shape::Text,
            Kind::Literal => match n.op {
                Op::Str => Shape::Text,
                Op::Int | Op::Float => Shape::Number,
                _ => Shape::Unknown,
            },
            Kind::Composite => t.child(id, Role::Type).map_or(Shape::Unknown, |x| typed(t.name(x), t.lang)),
            Kind::Comp => match n.op {
                Op::SetOf => Shape::Set,
                Op::MapOf => Shape::Map,
                Op::Generator => Shape::Other,
                _ => Shape::List,
            },
            Kind::If => {
                let (a, b) = (t.child(id, Role::Then), t.child(id, Role::Else));
                a.or(b).map_or(Shape::Unknown, |x| self.shape_in(x, depth + 1))
            }
            Kind::Binary if matches!(n.op, Op::Or | Op::Nullish | Op::Add) => {
                let sides = [Role::Right, Role::Left].map(|r| t.child(id, r).map_or(Shape::Unknown, |x| self.shape_in(x, depth + 1)));
                if sides[0] != Shape::Unknown { sides[0] } else { sides[1] }
            }
            Kind::Index => {
                let sliced = t.child(id, Role::Index).is_some_and(|i| matches!(self.kind(i), Kind::Slice | Kind::Range));
                if sliced { t.child(id, Role::Object).map_or(Shape::Unknown, |o| self.shape_in(o, depth + 1)) } else { Shape::Unknown }
            }
            Kind::Call => self.shape_of_call(id, depth),
            Kind::Name | Kind::Member | Kind::This => {
                let defs = self.defs(id);
                let mut seen = Shape::Unknown;
                for d in &defs {
                    let s = match (d.ty, d.how, d.value) {
                        (Some(ty), How::Set | How::Param, _) if typed(t.name(ty), t.lang) != Shape::Unknown => typed(t.name(ty), t.lang),
                        (_, How::Set, Some(v)) if !matches!(t.node(v).op, Op::Null | Op::Undefined) => self.shape_in(v, depth + 1),
                        (_, How::Param, _) => Shape::Unknown,
                        _ => continue,
                    };
                    match (seen, s) {
                        (_, Shape::Unknown) => return self.used_as(id),
                        (Shape::Unknown, s) => seen = s,
                        (a, b) if a == b => {}
                        _ => return Shape::Unknown,
                    }
                }
                if seen == Shape::Unknown { self.used_as(id) } else { seen }
            }
            _ => Shape::Unknown,
        }
    }

    /// What the other uses of an unknown value say it is.
    fn used_as(&self, id: NodeId) -> Shape {
        let Some(p) = self.place(id) else { return Shape::Unknown };
        let vars = self.vars(self.home(id));
        let Some(v) = vars.get(&p) else { return Shape::Unknown };
        let (mut list, mut other) = (false, false);
        for u in &v.uses {
            let up = self.up[*u as usize];
            if self.kind(up) != Kind::Member || self.kind(self.up[up as usize]) != Kind::Call || self.t.node(up).role != Role::Callee {
                continue;
            }
            match (self.t.name(up), self.t.lang) {
                ("append" | "extend" | "sort", Lang::Python) => list = true,
                ("push" | "map" | "filter" | "forEach" | "some" | "every" | "find" | "findIndex" | "join" | "reduce" | "flatMap" | "splice" | "sort" | "unshift", Lang::JavaScript | Lang::TypeScript) => list = true,
                ("items" | "keys" | "add" | "has" | "get" | "update" | "charAt" | "toLowerCase" | "startsWith" | "trim" | "strip" | "lower" | "values", _) => other = true,
                _ => {}
            }
        }
        if list && !other { Shape::List } else { Shape::Unknown }
    }

    fn shape_of_call(&self, id: NodeId, depth: u32) -> Shape {
        let t = self.t;
        let Some(c) = self.called(id) else { return Shape::Unknown };
        let full = self.full(id).unwrap_or_default();
        if t.node(id).is(flag::NEW) || t.child(id, Role::Type).is_some() && c.recv.is_none() {
            return typed(c.name, t.lang);
        }
        match (t.lang, full.as_str()) {
            (Lang::Python, "list" | "sorted" | "tuple" | "re.findall" | "os.listdir" | "glob.glob" | "shlex.split") => return Shape::List,
            (Lang::Python, "set" | "frozenset") => return Shape::Set,
            (Lang::Python, "dict" | "defaultdict" | "collections.defaultdict" | "Counter" | "collections.Counter" | "OrderedDict") => return Shape::Map,
            (Lang::Python, "str") => return Shape::Text,
            (Lang::Python, "map" | "filter" | "range" | "deque" | "collections.deque" | "zip" | "iter") => return Shape::Other,
            (Lang::JavaScript | Lang::TypeScript, "Array.from" | "Object.keys" | "Object.values" | "Object.entries" | "Array.of" | "Array") => return Shape::List,
            (Lang::JavaScript | Lang::TypeScript, "String" | "JSON.stringify") => return Shape::Text,
            (Lang::Go, "append" | "strings.Split" | "strings.Fields" | "maps.Keys") => return Shape::List,
            (Lang::Go, "make") => return c.args.first().map_or(Shape::Unknown, |a| typed(t.name(*a), t.lang)),
            (Lang::Php, "array_keys" | "array_values" | "array_merge" | "array_map" | "array_filter" | "array_unique" | "explode" | "array_column" | "array_diff" | "range" | "scandir" | "glob" | "array_slice") => return Shape::List,
            (Lang::Ruby, "Set.new" | "SortedSet.new") => return Shape::Set,
            (Lang::Ruby, "Array.new" | "Array" | "Dir.glob" | "Dir.entries") => return Shape::List,
            (Lang::Ruby, "Hash.new") => return Shape::Map,
            (Lang::Rust, "Vec.new" | "Vec.with_capacity" | "vec") => return Shape::List,
            (Lang::Rust, "HashSet.new" | "BTreeSet.new") => return Shape::Set,
            (Lang::Rust, "HashMap.new" | "BTreeMap.new") => return Shape::Map,
            (Lang::Rust, "String.new") => return Shape::Text,
            _ => {}
        }
        let Some(r) = c.recv else { return Shape::Unknown };
        match (t.lang, c.name) {
            (Lang::Python, "split" | "splitlines" | "readlines" | "tolist" | "rsplit") => Shape::List,
            (Lang::Python, "keys" | "items") => Shape::Set,
            (Lang::Python, "join" | "strip" | "lower" | "upper" | "replace" | "format" | "read_text") => Shape::Text,
            (Lang::JavaScript | Lang::TypeScript, "map" | "filter" | "split" | "flatMap" | "sort" | "flat" | "toArray") => Shape::List,
            (Lang::JavaScript | Lang::TypeScript, "slice" | "concat" | "reverse") => self.shape_in(r, depth + 1),
            (Lang::JavaScript | Lang::TypeScript, "toLowerCase" | "trim" | "toString" | "join" | "replace" | "toUpperCase") => Shape::Text,
            (Lang::CSharp, "ToList" | "ToArray" | "Split") => Shape::List,
            (Lang::CSharp, "ToHashSet") => Shape::Set,
            (Lang::CSharp, "ToDictionary") => Shape::Map,
            (Lang::CSharp, "ToString" | "Trim" | "ToLower") => Shape::Text,
            (Lang::Ruby, "map" | "select" | "reject" | "sort" | "uniq" | "compact" | "flatten" | "split" | "to_a" | "pluck" | "keys" | "values" | "collect" | "flat_map" | "sort_by" | "lines" | "filter_map" | "ids") => Shape::List,
            (Lang::Ruby, "to_set") => Shape::Set,
            (Lang::Rust, "to_vec") => Shape::List,
            (_, "clone" | "copy" | "dup" | "to_owned" | "as_slice" | "freeze" | "as_ref" | "unwrap") => self.shape_in(r, depth + 1),
            _ => Shape::Unknown,
        }
    }
}

/// The shape a written type gives.
pub fn typed(text: &str, lang: Lang) -> Shape {
    let mut s = text.trim_start_matches(['&', '*', '?']);
    loop {
        let before = s;
        for p in ["const", "mut", "readonly", "'a", "Optional[", "typing.", "std::", "&", "collections.", "System.Collections.Generic."] {
            s = s.strip_prefix(p).unwrap_or(s).trim_start();
        }
        if s == before {
            break;
        }
    }
    let s = s.split('|').find(|p| !matches!(*p, "null" | "undefined" | "None")).unwrap_or(s);
    let s = s.trim_end_matches(['&', '?']);
    if s.starts_with("[]") || s.ends_with("[]") || s.starts_with('[') && lang == Lang::Rust || s.starts_with("...") {
        return Shape::List;
    }
    let head = s.split(['<', '[', '(']).next().unwrap_or("").rsplit(['.', ':', '\\']).next().unwrap_or("");
    match head {
        "map" if lang == Lang::Go => Shape::Map,
        "List" | "list" | "Vec" | "vector" | "Array" | "ReadonlyArray" | "IList" | "IReadOnlyList" | "Sequence" | "tuple" | "Tuple" | "ArrayList" | "MutableSequence"
        | "IReadOnlyCollection" | "ICollection" | "Collection" => Shape::List,
        "IEnumerable" => Shape::List,
        "array" => Shape::List,
        "Set" | "HashSet" | "set" | "frozenset" | "BTreeSet" | "ISet" | "unordered_set" | "SortedSet" | "ReadonlySet" | "AbstractSet" => Shape::Set,
        "Dict" | "dict" | "Map" | "HashMap" | "Dictionary" | "IDictionary" | "Mapping" | "BTreeMap" | "unordered_map" | "map" | "Record" | "ConcurrentDictionary"
        | "ReadonlyMap" | "defaultdict" | "OrderedDict" | "Counter" => Shape::Map,
        "str" | "string" | "String" | "string_view" => Shape::Text,
        "int" | "float" | "number" | "usize" | "bool" | "boolean" | "double" | "long" => Shape::Number,
        "Queue" | "Stack" | "VecDeque" | "deque" | "LinkedList" | "Iterator" | "Iterable" | "Generator" | "ConcurrentBag" | "ConcurrentQueue" | "ImmutableHashSet" => Shape::Other,
        _ => Shape::Unknown,
    }
}
