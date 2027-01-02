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
    /// The functions and the classes of the file by their name, in its order: asked at each call.
    functions: std::cell::OnceCell<HashMap<&'a str, Vec<NodeId>>>,
    classes: std::cell::OnceCell<HashMap<&'a str, Vec<NodeId>>>,
    /// What `fields` answered, by place.
    fields: RefCell<HashMap<String, Vec<Def>>>,
    /// The classes of the file by the head of their name.
    heads: std::cell::OnceCell<std::collections::HashSet<String>>,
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
    "anyMatch", "allMatch", "noneMatch", "mapToInt", "mapToLong", "mapToDouble", "mapToObj", "removeIf", "replaceAll", "forEachIndexed", "onEach",
    "mapNotNull", "mapIndexed", "mapTo", "filterNot", "filterIndexed", "firstOrNull", "lastOrNull", "associateBy", "associate", "associateWith",
    "groupBy", "sumOf", "maxOf", "minOf", "none", "indexOfFirst", "sortedBy", "sortedByDescending", "distinctBy",
];
/// Those of Swift: `contains { … }` means something else where it takes a value.
const EACH_SWIFT: &[&str] = &["compactMap", "contains", "first", "last", "firstIndex", "lastIndex", "allSatisfy", "sorted", "sort", "removeAll", "mapValues", "compactMapValues", "min", "max", "drop", "prefix"];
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
const CHANGES_SWIFT: &[&str] = &[
    "removeAll", "removeFirst", "removeLast", "popFirst", "popLast", "removeSubrange", "removeValue", "updateValue", "swapAt", "shuffle", "merge", "formUnion",
    "formIntersection", "subtract", "formSymmetricDifference", "addObject", "removeAllObjects",
];
const CHANGES_FN: &[&str] = &[
    "array_push", "array_pop", "array_shift", "array_unshift", "array_splice", "sort", "usort", "ksort", "asort", "rsort", "uasort",
    "shuffle", "delete", "next",
];

impl<'a> Cx<'a> {
    pub fn new(t: &'a Tree, src: &'a str) -> Self {
        Cx { t, src, project: None, up: t.parents(), relations: crate::trips::relations(t, src).into_iter().collect(), vars: RefCell::default(), sizes: RefCell::default(), shapes: RefCell::default(), calls: Default::default(), functions: Default::default(), classes: Default::default(), fields: RefCell::default(), heads: Default::default() }
    }

    fn named(&self, kind: Kind) -> HashMap<&'a str, Vec<NodeId>> {
        let mut out: HashMap<&'a str, Vec<NodeId>> = HashMap::new();
        for id in (0..self.t.nodes.len() as NodeId).filter(|id| self.kind(*id) == kind) {
            out.entry(self.t.name(id)).or_default().push(id);
        }
        out
    }

    /// The functions of this file named `name`.
    fn functions_named(&self, name: &str) -> &[NodeId] {
        self.functions.get_or_init(|| self.named(Kind::Function)).get(name).map_or(&[], Vec::as_slice)
    }

    /// The classes of this file named `name`.
    fn classes_named(&self, name: &str) -> &[NodeId] {
        self.classes.get_or_init(|| self.named(Kind::Class)).get(name).map_or(&[], Vec::as_slice)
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

    /// `.focused(on: view)`: a value of the type that is expected, no function of the object around.
    pub fn implied(&self, call: NodeId) -> bool {
        self.t.child(call, Role::Callee).is_some_and(|c| self.kind(c) == Kind::Member && self.t.child(c, Role::Object).is_none())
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

    /// Does nothing at `id` run? What stands in an operand that is not
    /// evaluated is never run: `decltype(...)`, `sizeof ...`, a type, a
    /// template argument. A name used there is still used; only `slow`
    /// asks, so only here is it left out.
    pub fn held(&self, id: NodeId) -> bool {
        let t = self.t;
        let lang = t.lang;
        // Nothing below is written in the other languages: asked at each call, it must cost nothing there.
        if !matches!(lang, Lang::C | Lang::Cpp | Lang::CSharp | Lang::TypeScript | Lang::JavaScript) {
            return false;
        }
        let word = |call: NodeId| -> Option<&'a str> {
            let callee = t.child(call, Role::Callee)?;
            Some(match self.kind(callee) {
                Kind::Name | Kind::Member => t.name(callee),
                _ => self.text(callee).trim(),
            })
        };
        // A call whose operand is not run: the compiler's own `alignof`,
        // C#'s `default(...)` and `nameof(...)`, C++'s `noexcept(...)`.
        let silent = |call: NodeId| -> bool {
            let Some(callee) = t.child(call, Role::Callee) else { return false };
            let w = word(call).unwrap_or("");
            let mac = t.node(call).is(flag::MACRO);
            (matches!(lang, Lang::C | Lang::Cpp) && mac && matches!(w, "alignof" | "_Alignof"))
                || (lang == Lang::Cpp && w == "noexcept" && self.kind(callee) != Kind::Member)
                || (lang == Lang::CSharp && ((mac && w == "default") || (w == "nameof" && self.kind(callee) == Kind::Name)))
        };
        if self.kind(id) == Kind::Call && silent(id) {
            return true;
        }
        let mut from = id;
        for p in self.above(id) {
            let pk = self.kind(p);
            if pk == Kind::Unary && matches!(lang, Lang::C | Lang::Cpp | Lang::CSharp) && t.node(p).op == Op::SizeOf {
                return true;
            }
            if pk == Kind::Unary && lang == Lang::CSharp && t.node(p).op == Op::TypeOf {
                return true;
            }
            if pk == Kind::Call && silent(p) {
                return true;
            }
            // `_Generic` runs only what its chosen arm holds, not its first operand.
            if pk == Kind::Call && lang == Lang::C && t.node(p).is(flag::MACRO) && word(p) == Some("_Generic") && t.node(from).role == Role::Arg && self.kind(from) != Kind::NamedArg {
                return true;
            }
            if pk == Kind::Decorator && lang == Lang::Cpp && t.name(p) == "requires" {
                return true;
            }
            if pk == Kind::Type && matches!(lang, Lang::C | Lang::Cpp | Lang::TypeScript | Lang::JavaScript) {
                return true;
            }
            if matches!(lang, Lang::C | Lang::Cpp) && t.node(from).role == Role::Type && matches!(pk, Kind::Call | Kind::Index) {
                return true;
            }
            if pk == Kind::Function {
                return lang == Lang::Cpp && self.lambda(p) && self.text(p).starts_with("requires");
            }
            if pk == Kind::Class {
                return false;
            }
            from = p;
        }
        false
    }

    pub fn called(&self, id: NodeId) -> Option<Called<'a>> {
        if self.kind(id) != Kind::Call || self.held(id) {
            return None;
        }
        // `await x.first<T>()` is read as `(await x.first)<T>()` by the grammar of TypeScript.
        let callee = self.bare(self.t.child(id, Role::Callee)?);
        // `first(where: { … })`: the word is for the reader.
        let bare = |a: NodeId| if self.t.lang == Lang::Swift && self.kind(a) == Kind::NamedArg { self.t.child(a, Role::Value).unwrap_or(a) } else { a };
        let args = self.t.with_role(id, Role::Arg).map(bare).collect();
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
        // `for await message in stream`: one turn for each that comes, not for each of a list.
        let stream = t.lang == Lang::Swift && t.node(n).is(flag::ASYNC);
        Repeat { node: n, over: t.child(n, Role::Iter).filter(|_| !stream).or_else(|| self.counted(n)), body, bound }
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

    /// `date.map { … }` in Swift, where `date` is one value or none: by its declared type.
    fn optional(&self, id: NodeId) -> bool {
        let id = self.bare(id);
        match self.kind(id) {
            Kind::Call => self.declared_return(id).is_some_and(|ty| ty.trim_end().ends_with('?')),
            Kind::Name | Kind::Member => self.defs(id).iter().filter_map(|d| d.ty).any(|ty| self.text(ty).trim_end().ends_with('?')),
            _ => false,
        }
    }

    /// What a call to a function of this file declares it gives back, when every one of that name says the same.
    fn declared_return(&self, id: NodeId) -> Option<String> {
        let c = self.called(id)?;
        let mut seen: Option<String> = None;
        for f in self.functions_named(c.name).iter().copied() {
            let ty = self.t.child(f, Role::Type).map_or("", |ty| self.text(ty).trim());
            if ty.is_empty() {
                return None;
            }
            match &seen {
                None => seen = Some(ty.to_owned()),
                Some(s) if s.as_str() == ty => {}
                Some(_) => return None,
            }
        }
        seen
    }

    /// Something says `id` is a collection: a literal, a declared collection type, a value taken from one, or a step that keeps one (`filter`, `split`, …).
    fn collection(&self, id: NodeId) -> bool {
        let id = self.bare(id);
        match self.kind(id) {
            Kind::List | Kind::Set | Kind::Map | Kind::Tuple => true,
            Kind::Call => {
                let Some(c) = self.called(id) else { return false };
                if matches!(c.name, "filter" | "sorted" | "split" | "components" | "compactMap") {
                    return true;
                }
                self.declared_return(id).is_some_and(|ty| !ty.ends_with('?') && matches!(typed(&ty, self.t.lang), Shape::List | Shape::Set | Shape::Map))
            }
            Kind::Name | Kind::Member | Kind::This => {
                if self.optional(id) {
                    return false;
                }
                let defs = self.defs(id);
                // No type in sight: `spec.shots`, `Kind.allCases`, a name of several things.
                if defs.iter().all(|d| d.ty.is_none()) {
                    let name = self.t.name(id);
                    if name.starts_with("all") || name.ends_with('s') && !["ss", "us", "is"].iter().any(|end| name.ends_with(end)) {
                        return true;
                    }
                }
                defs.iter().any(|d| {
                    d.ty.is_some_and(|ty| {
                        let text = self.text(ty).trim();
                        !text.ends_with('?')
                            && (matches!(typed(text, self.t.lang), Shape::List | Shape::Set | Shape::Map) || crate::size::words(text).iter().any(|w| w.as_str() == "Sequence"))
                    }) || d.value.is_some_and(|v| matches!(self.shape_in(v, 0), Shape::List | Shape::Set | Shape::Map))
                })
            }
            _ => false,
        }
    }

    /// `x?.map { … }` in Kotlin still runs per element when `x` is a collection, nullable or not.
    fn nullable_collection(&self, id: NodeId) -> bool {
        let id = self.bare(id);
        match self.kind(id) {
            Kind::List | Kind::Set | Kind::Map | Kind::Tuple => true,
            Kind::Call => {
                matches!(self.shape_in(id, 0), Shape::List | Shape::Set | Shape::Map)
                    || self.declared_return(id).is_some_and(|ty| matches!(typed(ty.trim_end_matches('?'), self.t.lang), Shape::List | Shape::Set | Shape::Map))
            }
            Kind::Name | Kind::Member | Kind::This => self.defs(id).iter().any(|d| {
                d.ty.is_some_and(|ty| matches!(typed(self.text(ty).trim().trim_end_matches('?'), self.t.lang), Shape::List | Shape::Set | Shape::Map))
                    || d.value.is_some_and(|v| matches!(self.shape_in(v, 0), Shape::List | Shape::Set | Shape::Map))
            }),
            _ => false,
        }
    }

    /// `Option<T>` in Rust, `Optional<T>` in Java: a `map` there runs once.
    fn wrapped(&self, id: NodeId) -> bool {
        let head = |text: &str| {
            let text = text.trim().trim_start_matches(['&', '*', ' ']);
            let head = text.split(['<', '(', '[', ' ']).next().unwrap_or("");
            matches!(head.rsplit(['.', ':']).next().unwrap_or(head), "Option" | "Result" | "Optional")
        };
        let mut at = self.bare(id);
        loop {
            match self.kind(at) {
                Kind::Name | Kind::Member => return self.defs(at).iter().filter_map(|d| d.ty).any(|ty| head(self.text(ty))),
                Kind::Call => {
                    if self.declared_return(at).is_some_and(|ty| head(&ty)) {
                        return true;
                    }
                    let Some(c) = self.called(at) else { return false };
                    if !matches!(c.name, "as_ref" | "as_mut") {
                        return false;
                    }
                    let Some(r) = c.recv else { return false };
                    at = self.bare(r);
                }
                _ => return false,
            }
        }
    }

    /// The call that runs the lambda `f` once per element.
    pub(crate) fn each_of(&self, f: NodeId) -> Option<Repeat> {
        let up = self.up[f as usize];
        let call = if self.t.lang == Lang::Swift && self.kind(up) == Kind::NamedArg { self.up[up as usize] } else { up };
        let c = self.called(call)?;
        if !c.args.contains(&f) {
            return None;
        }
        // `x?.map { … }` in Kotlin on a single nullable value runs once; on a nullable collection, per element.
        let safe_call = self.t.lang == Lang::Kotlin && matches!(c.name, "map" | "flatMap") && self.t.child(call, Role::Callee).is_some_and(|x| self.t.node(x).is(flag::OPTIONAL));
        let over = match c.recv {
            Some(r) if safe_call && !self.nullable_collection(r) => return None,
            Some(r) if self.t.lang == Lang::Swift && matches!(c.name, "map" | "flatMap") && !self.collection(r) => return None,
            Some(r) if matches!(self.t.lang, Lang::Rust | Lang::Java) && self.wrapped(r) => return None,
            Some(r) if EACH.contains(&c.name) || self.t.lang == Lang::Swift && EACH_SWIFT.contains(&c.name) => Some(r),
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
        if let Some(known) = self.fields.borrow().get(place) {
            return known.clone();
        }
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
        self.fields.borrow_mut().insert(place.to_owned(), out.clone());
        out
    }

    /// The class around `id`, by its name.
    fn enclosing(&self, id: NodeId) -> Option<String> {
        self.above(id).find(|a| self.kind(*a) == Kind::Class).map(|c| self.t.name(c).to_owned()).filter(|n| !n.is_empty())
    }

    /// What `cls` declares for `member`: a field, a held parameter, or a getter, with its written type and value.
    fn decl_in(&self, cls: NodeId, member: &str) -> Option<(Option<String>, Option<NodeId>)> {
        let t = self.t;
        let mut spots: Vec<NodeId> = t.children(cls).collect();
        if let Some(body) = t.child(cls, Role::Body) {
            spots.extend(t.children(body));
        }
        for m in spots {
            match self.kind(m) {
                Kind::Let | Kind::Assign => {
                    if t.with_role(m, Role::Target).any(|x| t.name(x).trim_start_matches('$') == member) {
                        return Some((t.child(m, Role::Type).map(|ty| self.text(ty).to_owned()), t.child(m, Role::Value)));
                    }
                }
                Kind::Param => {
                    if t.name(m).trim_start_matches('$') == member {
                        return Some((t.child(m, Role::Type).map(|ty| self.text(ty).to_owned()), t.child(m, Role::Default)));
                    }
                }
                Kind::Function => {
                    if t.name(m) == member {
                        if let Some(ty) = t.child(m, Role::Type) {
                            return Some((Some(self.text(ty).to_owned()), None));
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// What `class`, or a base of it in this file, declares for `member`.
    fn member_decl(&self, class: &str, member: &str) -> Option<(Option<String>, Option<NodeId>)> {
        let mut todo: Vec<String> = vec![class.to_owned()];
        let mut seen: Vec<String> = Vec::new();
        while let Some(c) = todo.pop() {
            if c.is_empty() || seen.contains(&c) {
                continue;
            }
            seen.push(c.clone());
            for cls in self.classes_named(&c).iter().copied() {
                if let Some(d) = self.decl_in(cls, member) {
                    return Some(d);
                }
                for b in self.t.with_role(cls, Role::Base) {
                    todo.push(type_head(self.text(b)));
                }
            }
            if let Some(p) = self.project {
                todo.extend(p.above(&c).iter().map(|b| type_head(b)));
            }
            if seen.len() > 40 {
                break;
            }
        }
        None
    }

    /// The head of the type a value is built as: `State` of `new State()`.
    fn value_head(&self, v: NodeId) -> Option<String> {
        let v = self.bare(v);
        let t = self.t;
        match self.kind(v) {
            Kind::Composite => t.child(v, Role::Type).map(|ty| type_head(self.text(ty))),
            Kind::Call => t.child(v, Role::Type).map(|ty| type_head(self.text(ty))).or_else(|| self.called(v).map(|c| type_head(c.name))),
            _ => None,
        }
    }

    /// The head of the written type of a place: `State` of a `State` parameter.
    fn type_of(&self, id: NodeId) -> Option<String> {
        let id = self.bare(id);
        match self.kind(id) {
            Kind::This => self.enclosing(id),
            Kind::Call => self.declared_return(id).map(|ty| type_head(&ty)).or_else(|| self.value_head(id)),
            Kind::Composite => self.value_head(id),
            Kind::Name | Kind::Member => {
                if matches!(self.place(id).as_deref(), Some("self" | "this")) {
                    return self.enclosing(id);
                }
                for d in self.defs(id) {
                    if let Some(ty) = d.ty {
                        return Some(type_head(self.text(ty)));
                    }
                }
                for d in self.defs(id) {
                    if let Some(v) = d.value {
                        if let Some(h) = self.value_head(v) {
                            return Some(h);
                        }
                    }
                }
                None
            }
            _ => None,
        }
    }

    /// The written type `class` declares for `field`, in this file.
    pub fn declared_field(&self, class: &str, field: &str) -> Option<String> {
        self.member_decl(class, field).and_then(|(ty, value)| ty.or_else(|| value.and_then(|v| self.value_head(v))))
    }

    /// The type as written for the value at `id`, followed where this file
    /// declares it: a parameter or field type, the element type of a loop
    /// or closure variable, a member of a typed value, or the declared
    /// return of a call. `None` when nothing written says it.
    pub fn written_type(&self, id: NodeId) -> Option<String> {
        self.written_in(id, 0)
    }

    fn written_in(&self, id: NodeId, depth: u32) -> Option<String> {
        if depth > 10 {
            return None;
        }
        let t = self.t;
        let id = self.bare(id);
        match self.kind(id) {
            Kind::Name | Kind::Member | Kind::This => {
                if self.kind(id) == Kind::This {
                    return self.enclosing(id);
                }
                if let Some(ty) = self.closure_element(id, depth) {
                    return Some(ty);
                }
                for d in self.defs(id) {
                    if d.how == How::Each {
                        if let Some(w) = d.value.and_then(|v| self.written_in(v, depth + 1)) {
                            if let Some(e) = element_of(&w, t.lang) {
                                return Some(e);
                            }
                        }
                    }
                }
                if let Some(ty) = self.member_type(id, depth) {
                    return Some(ty);
                }
                let mut seen: Option<String> = None;
                for d in self.defs(id) {
                    if let Some(ty) = d.ty {
                        let text = self.text(ty).trim().to_owned();
                        match &seen {
                            None => seen = Some(text),
                            Some(s) if *s == text => {}
                            Some(_) => return None,
                        }
                    }
                }
                if seen.is_some() {
                    return seen;
                }
                // A bare member of the class around, where the language reads it so.
                if self.place(id).is_some_and(|p| !p.contains('.')) && matches!(t.lang, Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Swift | Lang::Cpp) {
                    if let Some(cls) = self.enclosing(id) {
                        if let Some(ty) = self.declared_field(&cls, t.name(id)) {
                            return Some(ty);
                        }
                    }
                }
                // One of several names gets a part of the value, not its type.
                for d in self.defs(id).iter().filter(|d| d.how == How::Set) {
                    if let Some(w) = d.value.and_then(|v| self.written_in(v, depth + 1)) {
                        return Some(w);
                    }
                }
                None
            }
            Kind::Call => self.declared_return(id).or_else(|| {
                // `all.map(…)` makes a list: the name of what is called is no type there.
                if self.called(id).is_some_and(|c| c.name == "map" || c.recv.is_some() && c.name.starts_with(|l: char| l.is_lowercase())) {
                    return None;
                }
                // `String` of `mutableListOf<String>()` is what the list holds, not what is made.
                let held = t.child(id, Role::Callee).zip(t.child(id, Role::Type)).is_some_and(|(c, ty)| t.node(ty).start >= t.node(c).end);
                if held { self.called(id).map(|c| type_head(c.name)) } else { self.value_head(id) }
            }),
            Kind::Composite => t.child(id, Role::Type).map(|ty| self.text(ty).trim().to_owned()),
            Kind::Index => element_of(&self.written_in(t.child(id, Role::Object)?, depth + 1)?, t.lang),
            _ => None,
        }
    }

    /// `$0` of a closure over a typed list has the type of its elements.
    fn closure_element(&self, id: NodeId, depth: u32) -> Option<String> {
        let t = self.t;
        // A member of it, `order.userID`, has a type of its own.
        let root = self.place(id).filter(|p| !p.contains('.'))?;
        let f = self.above(id).find(|a| self.kind(*a) == Kind::Function)?;
        if !self.lambda(f) {
            return None;
        }
        let p = t.with_role(f, Role::Param).find(|p| {
            t.name(*p) == root || t.with_role(*p, Role::Pattern).any(|x| self.names_in(x).iter().any(|n| n == &root))
        })?;
        if let Some(ty) = t.child(p, Role::Type) {
            return Some(self.text(ty).trim().to_owned());
        }
        let mut call = self.up[f as usize];
        if call == NONE {
            return None;
        }
        if self.kind(call) == Kind::NamedArg {
            call = self.up[call as usize];
        }
        let mut recv = self.called(call)?.recv?;
        // `xs.iter().find(…)`: the closure is over the elements of `xs`.
        if let Some(inner) = self.called(recv).filter(|c| matches!(c.name, "iter" | "into_iter")) {
            if let Some(r) = inner.recv {
                recv = r;
            }
        }
        element_of(&self.written_in(recv, depth + 1)?, t.lang)
    }

    /// The written type at the end of a dotted place: `CGRect` of `box.frame`.
    fn member_type(&self, id: NodeId, depth: u32) -> Option<String> {
        let place = self.place(id)?;
        if !place.contains('.') {
            return None;
        }
        let segs: Vec<&str> = place.split('.').collect();
        let (mut class, rest): (String, &[&str]) = if matches!(segs[0], "self" | "this") {
            (self.enclosing(id)?, &segs[1..])
        } else {
            let mut root = id;
            while self.kind(root) == Kind::Member {
                root = self.t.child(root, Role::Object)?;
            }
            (type_head(&self.written_in(root, depth + 1)?), &segs[1..])
        };
        let mut ty: Option<String> = None;
        for seg in rest {
            let (declared, value) = self.member_decl(&class, seg)?;
            ty = declared.clone().or_else(|| value.and_then(|v| self.value_head(v)));
            class = declared.as_deref().map(type_head).or_else(|| value.and_then(|v| self.value_head(v)))?;
        }
        ty
    }

    /// Whether the written type of `id` says it is a list, says it is not
    /// one, or says nothing. A set, a map and a text are not lists; neither
    /// is a range, a rectangle, or a type this file declares (in Rust, one
    /// with a `contains` of its own).
    pub fn list_kind(&self, id: NodeId) -> Option<bool> {
        let t = self.t;
        let text = self.written_type(id)?;
        match typed(&text, t.lang) {
            Shape::List => return Some(true),
            Shape::Set | Shape::Map | Shape::Text => return Some(false),
            _ => {}
        }
        let head = type_head(&text);
        let known = match t.lang {
            Lang::Swift => matches!(
                head.as_str(),
                "CGRect" | "CGPoint" | "CGSize" | "CGVector" | "Range" | "ClosedRange" | "PartialRangeFrom" | "PartialRangeThrough"
                    | "PartialRangeUpTo" | "OptionSet" | "CharacterSet"
            ),
            Lang::Rust => matches!(head.as_str(), "Range" | "RangeInclusive" | "RangeFrom" | "RangeTo" | "RangeToInclusive" | "RangeFull"),
            Lang::Kotlin => matches!(head.as_str(), "IntRange" | "LongRange" | "CharRange" | "UIntRange" | "ULongRange" | "ClosedRange" | "ClosedFloatingPointRange" | "Range"),
            Lang::Java | Lang::CSharp => head == "Range",
            _ => false,
        };
        if known {
            return Some(false);
        }
        let heads = self.heads.get_or_init(|| (0..t.nodes.len() as NodeId).filter(|n| self.kind(*n) == Kind::Class).map(|n| type_head(t.name(n))).collect());
        if !heads.contains(&head) {
            return None;
        }
        match t.lang {
            Lang::Swift => Some(false),
            Lang::Rust => t
                .functions()
                .any(|f| {
                    let name = t.name(f);
                    (name == "contains" || name.ends_with(".contains") || name.ends_with("::contains"))
                        && self
                            .above(f)
                            .find(|a| self.kind(*a) == Kind::Class)
                            .is_some_and(|c| type_head(t.name(c)) == head)
                })
                .then_some(false),
            _ => None,
        }
    }

    /// The shape of a member reached by a typed place: a field or property of the class around, or of a class of the project.
    fn member_shape(&self, id: NodeId, depth: u32) -> Option<Shape> {
        if depth > 20 {
            return None;
        }
        let id = self.bare(id);
        let t = self.t;
        let place = self.place(id)?;
        let segs: Vec<&str> = place.split('.').collect();
        let (mut class, rest): (String, &[&str]) = if segs.len() == 1 {
            // A bare name is a member only where the language reads it so, and no local hides it.
            if !matches!(t.lang, Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Swift | Lang::Cpp) {
                return None;
            }
            let home = self.home(id);
            if self.defs(id).iter().any(|d| self.home(d.node) == home) {
                return None;
            }
            (self.enclosing(id)?, &segs[..])
        } else if matches!(segs[0], "self" | "this") {
            (self.enclosing(id)?, &segs[1..])
        } else {
            let mut root = id;
            while self.kind(root) == Kind::Member {
                root = t.child(root, Role::Object)?;
            }
            (self.type_of(root)?, &segs[1..])
        };
        for (i, seg) in rest.iter().enumerate() {
            let last = i + 1 == rest.len();
            let mut shape: Option<Shape> = None;
            if let Some(p) = self.project {
                for b in std::iter::once(class.as_str()).chain(p.above(&class).iter().copied()) {
                    let key = (b.to_owned(), (*seg).to_owned());
                    if let Some(s) = p.members.get(&key) {
                        if *s != Shape::Unknown {
                            shape = Some(*s);
                        }
                        break;
                    }
                }
            }
            let mut next: Option<String> = None;
            if let Some((ty, value)) = self.member_decl(&class, seg) {
                if shape.is_none() {
                    let from_ty = ty.as_deref().map(|x| typed(x, t.lang)).filter(|s| *s != Shape::Unknown);
                    shape = from_ty.or_else(|| value.map(|v| self.shape_in(v, depth + 1))).filter(|s| *s != Shape::Unknown);
                }
                next = ty.as_deref().map(type_head).or_else(|| value.and_then(|v| self.value_head(v)));
            }
            let shape = shape?;
            if last {
                return Some(shape);
            }
            class = next?;
        }
        None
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
                    if let (Some(p), true) = (&on, CHANGES.contains(&c.name) || self.t.lang == Lang::Swift && CHANGES_SWIFT.contains(&c.name)) {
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

    /// Does `id` run only for the turns of `turn` that reach it?
    pub fn branched(&self, id: NodeId, turn: &Repeat) -> bool {
        let t = self.t;
        let mut from = id;
        for p in self.above(id) {
            if p == turn.node {
                break;
            }
            match self.kind(p) {
                Kind::If if matches!(t.node(from).role, Role::Then | Role::Else) => return true,
                Kind::Case => return true,
                Kind::Binary if matches!(t.node(p).op, Op::And | Op::Or | Op::Nullish) && t.node(from).role == Role::Right => return true,
                Kind::Block => {
                    let at = t.node(from).start;
                    let guarded = t.children(p).filter(|s| t.node(*s).start < at).any(|s| {
                        self.kind(s) == Kind::If
                            && t.child(s, Role::Then).is_some_and(|th| t.subtree(th).any(|n| matches!(self.kind(n), Kind::Continue | Kind::Break | Kind::Return | Kind::Throw)))
                    });
                    if guarded {
                        return true;
                    }
                }
                Kind::Function => break,
                _ => {}
            }
            from = p;
        }
        false
    }

    /// Is `id` on the way of a failure inside `turn`: a catch, or the side of a test that says it failed?
    pub fn failure(&self, id: NodeId, turn: &Repeat) -> bool {
        let t = self.t;
        let mut from = id;
        for p in self.above(id) {
            if p == turn.node {
                break;
            }
            match self.kind(p) {
                Kind::Catch => return true,
                Kind::If if matches!(t.node(from).role, Role::Then | Role::Else) => {
                    if t.child(p, Role::Cond).is_some_and(|c| self.failure_side(c, t.node(from).role == Role::Else)) {
                        return true;
                    }
                }
                Kind::Function => break,
                _ => {}
            }
            from = p;
        }
        false
    }

    /// Does the `els` side of `cond` run for a failure?
    fn failure_side(&self, cond: NodeId, els: bool) -> bool {
        let t = self.t;
        let cond = self.bare(cond);
        if self.kind(cond) == Kind::Binary && t.node(cond).op.compares() {
            let (Some(l), Some(r)) = (t.child(cond, Role::Left), t.child(cond, Role::Right)) else { return false };
            let nullish = |n: NodeId| {
                let n = self.bare(n);
                t.node(n).op == Op::Null || t.node(n).op == Op::Undefined || matches!(self.text(n), "None" | "null" | "nil" | "undefined")
            };
            if nullish(l) ^ nullish(r) {
                // `is not None` holds when the value is there.
                return if matches!(t.node(cond).op, Op::Is | Op::Eq) { !els } else { els };
            }
            let falsy = |n: NodeId| matches!(self.text(self.bare(n)), "False" | "false");
            if falsy(l) ^ falsy(r) {
                let other = if falsy(l) { r } else { l };
                if self.result_like(other) {
                    return if matches!(t.node(cond).op, Op::Eq | Op::Is) { !els } else { els };
                }
                return false;
            }
            let words = crate::size::words(&self.text(cond).to_ascii_lowercase());
            if words.iter().any(|w| matches!(w.as_str(), "fail" | "fails" | "failed" | "failure" | "error" | "errors" | "invalid")) {
                return match t.node(cond).op {
                    Op::Eq | Op::Is => !els,
                    Op::Ne | Op::IsNot => els,
                    _ => false,
                };
            }
            return false;
        }
        let text = self.text(cond).trim().to_ascii_lowercase();
        let negated = text.starts_with("not ") || text.starts_with('!') || text.starts_with("!(");
        let words = crate::size::words(&text);
        if words.iter().any(|w| matches!(w.as_str(), "fail" | "fails" | "failed" | "failure" | "error" | "errors" | "err" | "invalid" | "missing")) {
            return if negated { els } else { !els };
        }
        if words.iter().any(|w| matches!(w.as_str(), "ok" | "success" | "succeeded" | "valid")) {
            return if negated { !els } else { els };
        }
        let inner = if negated && self.kind(cond) == Kind::Unary {
            t.child(cond, Role::Value).unwrap_or(cond)
        } else {
            cond
        };
        // A plain result: the side where it is not there is the failure.
        negated && !els && self.result_like(inner) || !negated && els && self.result_like(cond)
    }

    /// Is `id` a name holding the answer of a call? A call in the test itself
    /// is the guard, not a failure: `if not ask(...): insert...` is work.
    fn result_like(&self, id: NodeId) -> bool {
        let id = self.bare(id);
        matches!(self.kind(id), Kind::Name | Kind::Member)
            && self.defs(id).iter().any(|d| d.how == How::Set && d.value.is_some_and(|v| self.called(self.bare(v)).is_some()))
    }

    /// How often `id` runs in `turn`, in words: a branch is only reached by some.
    pub fn per_element(&self, id: NodeId, turn: &Repeat) -> String {
        match turn.over {
            None => if self.branched(id, turn) { "for each element that reaches it".into() } else { "once per element".into() },
            Some(o) if crate::size::number(self.text(o)) => "at each turn of a loop".into(),
            Some(o) => {
                let over = crate::size::short(self.text(o));
                if self.branched(id, turn) {
                    format!("for each element of `{over}` that reaches it")
                } else {
                    format!("once per element of `{over}`")
                }
            }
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
            Kind::Try => {
                // `try? f()`: the body gives the value, the catch gives `nil`.
                t.child(id, Role::Body).map_or(Shape::Unknown, |x| self.shape_in(x, depth + 1))
            }
            Kind::Block if n.is(flag::VALUED) => {
                // The value of a valued block is its last statement.
                match t.children(id).last() {
                    Some(last) if self.kind(last) == Kind::Return => t.child(last, Role::Value).map_or(Shape::Unknown, |x| self.shape_in(x, depth + 1)),
                    Some(last) => self.shape_in(last, depth + 1),
                    None => Shape::Unknown,
                }
            }
            Kind::Binary if matches!(n.op, Op::Or | Op::Nullish | Op::Add) => {
                // `try? f() ?? []`: the left side says the type, the empty right side takes it.
                let left = t.child(id, Role::Left).map_or(Shape::Unknown, |x| self.shape_in(x, depth + 1));
                if left != Shape::Unknown { left } else { t.child(id, Role::Right).map_or(Shape::Unknown, |x| self.shape_in(x, depth + 1)) }
            }
            Kind::Index => {
                let sliced = t.child(id, Role::Index).is_some_and(|i| matches!(self.kind(i), Kind::Slice | Kind::Range));
                if sliced { t.child(id, Role::Object).map_or(Shape::Unknown, |o| self.shape_in(o, depth + 1)) } else { Shape::Unknown }
            }
            Kind::Call => self.shape_of_call(id, depth),
            Kind::Name | Kind::Member | Kind::This => {
                // The keys of a map answer as the map does.
                if matches!(t.lang, Lang::Swift | Lang::Kotlin | Lang::CSharp)
                    && matches!(t.name(id), "keys" | "Keys")
                    && t.child(id, Role::Object).is_some_and(|o| self.shape_in(o, depth + 1) == Shape::Map)
                {
                    return Shape::Set;
                }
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
                        (_, Shape::Unknown) => return self.member_shape(id, depth).unwrap_or_else(|| self.used_as(id)),
                        (Shape::Unknown, s) => seen = s,
                        (a, b) if a == b => {}
                        _ => return Shape::Unknown,
                    }
                }
                if seen == Shape::Unknown { self.member_shape(id, depth).unwrap_or_else(|| self.used_as(id)) } else { seen }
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

    /// `xs.asSequence().map { … }`: is `id` a step of such a chain?
    fn sequence(&self, id: NodeId) -> bool {
        let mut at = Some(self.bare(id));
        while let Some(c) = at.and_then(|a| self.called(a)) {
            if matches!(c.name, "asSequence" | "sequenceOf" | "generateSequence" | "lineSequence" | "splitToSequence" | "useLines") {
                return true;
            }
            at = c.recv.map(|r| self.bare(r));
        }
        false
    }

    /// The shape a function of this file declares it gives back, for a call on itself.
    fn own_return(&self, c: &Called) -> Shape {
        let own = c.recv.is_none_or(|r| matches!(self.kind(self.bare(r)), Kind::This) || matches!(self.place(r).as_deref(), Some("self" | "this")));
        if !own {
            return Shape::Unknown;
        }
        let mut seen = Shape::Unknown;
        for f in self.functions_named(c.name).iter().copied() {
            let Some(ty) = self.t.child(f, Role::Type) else { return Shape::Unknown };
            let s = typed(self.t.name(ty), self.t.lang);
            match (seen, s) {
                (Shape::Unknown, s) => seen = s,
                (a, b) if a == b => {}
                _ => return Shape::Unknown,
            }
            if seen == Shape::Unknown {
                return Shape::Unknown;
            }
        }
        seen
    }

    fn shape_of_call(&self, id: NodeId, depth: u32) -> Shape {
        let t = self.t;
        let Some(c) = self.called(id) else { return Shape::Unknown };
        let full = self.full(id).unwrap_or_default();
        if t.node(id).is(flag::NEW) || t.child(id, Role::Type).is_some() && c.recv.is_none() {
            // `mutableListOf<String>()` has a type argument and is no constructor.
            let shape = typed(c.name, t.lang);
            if shape != Shape::Unknown || t.lang != Lang::Kotlin {
                return shape;
            }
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
            (Lang::Java, "Arrays.asList" | "List.of" | "List.copyOf" | "Collections.emptyList" | "Lists.newArrayList" | "Files.readAllLines") => return Shape::List,
            (Lang::Java, "Set.of" | "Set.copyOf" | "Collections.emptySet" | "Sets.newHashSet") => return Shape::Set,
            (Lang::Java, "Map.of" | "Map.copyOf" | "Collections.emptyMap") => return Shape::Map,
            (Lang::Java, "String.valueOf" | "String.join" | "String.format") => return Shape::Text,
            (Lang::Kotlin, "listOf" | "mutableListOf" | "arrayListOf" | "emptyList" | "arrayOf" | "listOfNotNull" | "buildList" | "ArrayList" | "MutableList" | "List") => return Shape::List,
            (Lang::Kotlin, "setOf" | "mutableSetOf" | "hashSetOf" | "emptySet" | "linkedSetOf" | "HashSet" | "LinkedHashSet") => return Shape::Set,
            (Lang::Kotlin, "mapOf" | "mutableMapOf" | "hashMapOf" | "emptyMap" | "linkedMapOf" | "HashMap" | "LinkedHashMap") => return Shape::Map,
            (Lang::Swift, "Array" | "ContiguousArray") => return Shape::List,
            (Lang::Swift, "Set") => return Shape::Set,
            (Lang::Swift, "Dictionary") => return Shape::Map,
            (Lang::Swift, "String") => return Shape::Text,
            _ => {}
        }
        let Some(r) = c.recv else { return self.own_return(&c) };
        match (t.lang, c.name) {
            (Lang::Python, "split" | "splitlines" | "readlines" | "tolist" | "rsplit") => Shape::List,
            (Lang::Python, "keys" | "items") => Shape::Set,
            (Lang::Python, "join" | "strip" | "lower" | "upper" | "replace" | "format" | "read_text") => Shape::Text,
            (Lang::JavaScript | Lang::TypeScript, "map" | "filter" | "split" | "flatMap" | "sort" | "flat" | "toArray") => Shape::List,
            (Lang::JavaScript | Lang::TypeScript, "slice" | "concat" | "reverse") => self.shape_in(r, depth + 1),
            (Lang::JavaScript | Lang::TypeScript, "toLowerCase" | "trim" | "toString" | "join" | "replace" | "toUpperCase") => Shape::Text,
            (Lang::Swift, "sorted" | "compactMap" | "flatMap" | "split" | "components" | "shuffled") => Shape::List,
            // An optional has a `map` too.
            (Lang::Swift, "map") => match self.shape_in(r, depth + 1) {
                Shape::List | Shape::Set | Shape::Map => Shape::List,
                _ => Shape::Unknown,
            },
            (Lang::Swift, "filter") => match self.shape_in(r, depth + 1) {
                Shape::Unknown => Shape::List,
                other => other,
            },
            (Lang::Swift, "union" | "intersection" | "subtracting") => Shape::Set,
            (Lang::Swift, "lowercased" | "uppercased" | "joined" | "trimmingCharacters" | "replacingOccurrences") => Shape::Text,
            (Lang::CSharp, "ToList" | "ToArray" | "Split") => Shape::List,
            (Lang::CSharp, "ToHashSet") => Shape::Set,
            (Lang::CSharp, "ToDictionary") => Shape::Map,
            (Lang::CSharp, "ToString" | "Trim" | "ToLower") => Shape::Text,
            (Lang::Ruby, "map" | "select" | "reject" | "sort" | "uniq" | "compact" | "flatten" | "split" | "to_a" | "pluck" | "keys" | "values" | "collect" | "flat_map" | "sort_by" | "lines" | "filter_map" | "ids") => Shape::List,
            (Lang::Ruby, "to_set") => Shape::Set,
            (Lang::Rust, "to_vec") => Shape::List,
            (Lang::Java, "toList" | "split" | "toArray") => Shape::List,
            (Lang::Java, "keySet" | "entrySet") => Shape::Set,
            (Lang::Java, "collect") => match c.args.first().and_then(|a| self.called(*a)).map(|c| c.name) {
                Some("toList" | "toUnmodifiableList") => Shape::List,
                Some("toSet" | "toUnmodifiableSet") => Shape::Set,
                Some("toMap" | "groupingBy" | "partitioningBy") => Shape::Map,
                Some("joining") => Shape::Text,
                _ => Shape::Unknown,
            },
            (Lang::Java | Lang::Kotlin, "toString" | "trim" | "toLowerCase" | "toUpperCase" | "lowercase" | "uppercase" | "substring" | "joinToString" | "strip" | "readText") => Shape::Text,
            // The steps of a sequence keep nothing: they only end with `toList`.
            (Lang::Kotlin, "map" | "filter" | "sorted" | "sortedBy" | "distinct" | "flatMap" | "mapNotNull" | "filterNot" | "filterNotNull" | "reversed" | "sortedByDescending" | "take" | "drop") if self.sequence(r) => Shape::Other,
            (Lang::Kotlin, "toList" | "toMutableList" | "map" | "filter" | "sorted" | "sortedBy" | "distinct" | "flatMap" | "mapNotNull" | "filterNot" | "filterNotNull" | "reversed" | "sortedByDescending" | "take" | "drop" | "split" | "lines" | "toTypedArray" | "readLines") => Shape::List,
            (Lang::Kotlin, "toSet" | "toMutableSet" | "toHashSet") => Shape::Set,
            (Lang::Kotlin, "associateBy" | "groupBy" | "associate" | "associateWith" | "toMap" | "toMutableMap") => Shape::Map,
            (_, "clone" | "copy" | "dup" | "to_owned" | "as_slice" | "freeze" | "as_ref" | "unwrap") => self.shape_in(r, depth + 1),
            _ => self.own_return(&c),
        }
    }
}

/// The head of a written type: `State` of `shop.State[]` or `State?`.
pub(crate) fn type_head(text: &str) -> String {
    let text = text.trim().trim_start_matches(['&', '*', '?', ' ']);
    let head = text.split(['<', '[', '(', ' ']).next().unwrap_or("");
    head.rsplit(['.', ':', '\\']).next().unwrap_or(head).to_owned()
}

/// The first of `s` at the top level, split on a comma or a semicolon.
fn first_part(s: &str) -> &str {
    let (mut angle, mut square, mut round) = (0i32, 0i32, 0i32);
    for (i, c) in s.char_indices() {
        match c {
            '<' => angle += 1,
            '>' => angle -= 1,
            '[' => square += 1,
            ']' => square -= 1,
            '(' => round += 1,
            ')' => round -= 1,
            ',' | ';' if angle <= 0 && square <= 0 && round <= 0 => return s[..i].trim(),
            _ => {}
        }
    }
    s.trim()
}

/// The element type in a written collection type: `CGRect` of `[CGRect]`,
/// `f64` of `&[f64]`, the key of a map.
pub(crate) fn element_of(text: &str, lang: Lang) -> Option<String> {
    let mut s = text.trim();
    for _ in 0..4 {
        let u = s.trim_end_matches('?').trim_start_matches("readonly ").trim_start_matches("const ").trim_start_matches("mut ").trim_start_matches(['&', '*', ' ']);
        if u == s {
            break;
        }
        s = u;
    }
    for head in ["Option", "Optional", "Result", "Box"] {
        if let Some(rest) = s.strip_prefix(head).and_then(|r| r.strip_prefix('<')).and_then(|r| r.strip_suffix('>')) {
            return element_of(first_part(rest), lang);
        }
    }
    if let Some(rest) = s.strip_prefix("[]") {
        return Some(rest.trim().to_owned());
    }
    if let Some(rest) = s.strip_prefix("...") {
        return Some(rest.trim().to_owned());
    }
    if s.starts_with('[') && s.ends_with(']') {
        let inner = &s[1..s.len() - 1];
        // A dictionary `[K: V]` has no single element type here.
        if lang == Lang::Swift && inner.contains(':') {
            return None;
        }
        return Some(first_part(inner).to_owned());
    }
    if let Some(rest) = s.strip_suffix("[]") {
        return Some(rest.trim().to_owned());
    }
    if let Some(at) = s.find('<') {
        if s.ends_with('>') {
            return Some(first_part(&s[at + 1..s.len() - 1]).to_owned());
        }
    }
    if let Some(at) = s.find('[') {
        if s.ends_with(']') {
            return Some(first_part(&s[at + 1..s.len() - 1]).to_owned());
        }
    }
    None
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
    if lang == Lang::Swift && s.starts_with('[') {
        return if s.contains(':') { Shape::Map } else { Shape::List };
    }
    if lang == Lang::Swift && matches!(s, "Int" | "Double" | "Float" | "CGFloat" | "Bool") {
        return Shape::Number;
    }
    if lang == Lang::Swift && matches!(s.split('<').next(), Some("ContiguousArray" | "ArraySlice" | "NSArray" | "NSMutableArray")) {
        return Shape::List;
    }
    if s.starts_with("[]") || s.ends_with("[]") || s.starts_with('[') && lang == Lang::Rust || s.starts_with("...") {
        return Shape::List;
    }
    let head = s.split(['<', '[', '(']).next().unwrap_or("").rsplit(['.', ':', '\\']).next().unwrap_or("");
    match head {
        "map" if lang == Lang::Go => Shape::Map,
        // Read once, from the start.
        "Sequence" | "Stream" if matches!(lang, Lang::Java | Lang::Kotlin) => Shape::Other,
        "List" | "list" | "Vec" | "vector" | "Array" | "ReadonlyArray" | "IList" | "IReadOnlyList" | "Sequence" | "tuple" | "Tuple" | "ArrayList" | "MutableSequence"
        | "IReadOnlyCollection" | "ICollection" | "Collection" | "MutableList" => Shape::List,
        "IEnumerable" => Shape::List,
        "array" => Shape::List,
        "Set" | "HashSet" | "set" | "frozenset" | "BTreeSet" | "ISet" | "unordered_set" | "SortedSet" | "ReadonlySet" | "AbstractSet" | "LinkedHashSet" | "TreeSet"
        | "EnumSet" | "MutableSet" | "ImmutableHashSet" | "FrozenSet" | "IReadOnlySet" => Shape::Set,
        "Dict" | "dict" | "Map" | "HashMap" | "Dictionary" | "IDictionary" | "Mapping" | "BTreeMap" | "unordered_map" | "map" | "Record" | "ConcurrentDictionary"
        | "ReadonlyMap" | "defaultdict" | "OrderedDict" | "Counter" | "LinkedHashMap" | "TreeMap" | "ConcurrentHashMap" | "EnumMap" | "MutableMap" => Shape::Map,
        "str" | "string" | "String" | "string_view" => Shape::Text,
        "int" | "float" | "number" | "usize" | "bool" | "boolean" | "double" | "long" | "Integer" | "Long" | "Int" | "Double" | "Float" | "Boolean" => Shape::Number,
        "Queue" | "Stack" | "VecDeque" | "deque" | "LinkedList" | "Iterator" | "Iterable" | "Generator" | "ConcurrentBag" | "ConcurrentQueue" | "Deque" | "ArrayDeque" | "PriorityQueue" => Shape::Other,
        _ => Shape::Unknown,
    }
}
