//! What one file says of the work it does, small enough to keep for every file
//! of a project: who calls what, inside which loops, and what costs.
use super::flow::{Given, Like, Origin, Round, Target};
use super::starts::{self, Passed, Start};
use super::work::{self, Work};
use super::text;
use crate::base::sql::{self, Define, Statement};
use crate::base::Engine;
use crate::facts::{Called, Cx, How, Repeat, Shape};
use crate::size::{self, Level};
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, Tree};
use std::collections::HashMap;

/// The file itself, among the files that a call leads to.
pub const HERE: u32 = u32::MAX;
/// The object of a call written on the type that is expected: `.focused(on: view)`.
pub const IMPLIED: &str = ".";

/// A function, a lambda that somebody else runs, or a constant that holds some.
#[derive(Clone, Debug, Default)]
pub struct Fun {
    pub name: String,
    /// `Class.name`
    pub full: String,
    pub node: NodeId,
    pub line: u32,
    pub end: u32,
    pub params: Vec<String>,
    pub starts: Vec<Start>,
    /// Its answer is kept: by a decorator, or in a place outside of it.
    pub kept: bool,
    /// The key it is kept under does not depend on its parameters: asked once.
    pub fixed_key: bool,
    /// Kept, but let go when its age is over: asked again then, not once.
    pub aged: bool,
    /// Its work is done at most once, behind a flag it sets.
    pub once: bool,
    pub constant: bool,
    pub lambda: bool,
    /// What it is given: `{ a, b: c }` is two at one position.
    pub takes: Vec<Takes>,
    /// How much it gives back.
    pub gives: Option<(Level, String, Like)>,
    /// Gives back the object it is called on: one step of a longer sentence.
    pub step: bool,
    /// Puts one more element in something.
    pub adds: bool,
    /// Called on its type, not on an object.
    pub statik: bool,
    /// The function it is written in.
    pub inside: Option<usize>,
    /// What it reads from the function around it: a parameter of it, its own object, or a value that changes.
    pub caps: Vec<Origin>,
    /// It reads a state that is set for each turn (`getStore()`, a `ContextVar`, a `threading.local`).
    pub state: bool,
    /// A `ResizeObserver` runs it.
    pub ro: bool,
    /// Where it changes the page: a style, a class, the text, a child.
    pub writes: Vec<NodeId>,
}

/// A name that a function is given.
#[derive(Clone, Debug)]
pub struct Takes {
    pub at: usize,
    /// Its name inside.
    pub name: String,
    /// Its name for who calls: `days` of `{ days: known }`.
    pub key: String,
}

/// One loop around a place.
#[derive(Clone, Debug)]
pub struct Turn {
    /// What it goes through, as written; empty for a condition.
    pub over: String,
    pub level: Level,
    pub why: String,
    /// The work under it changes from turn to turn.
    pub moves: bool,
    pub node: NodeId,
    pub like: Like,
    /// Left by a `break` or a `return` of its own: not every turn runs.
    pub stops: bool,
}

/// One side of a test.
#[derive(Clone, Debug)]
pub struct Arm {
    pub at: NodeId,
    pub arm: u8,
    /// Nothing after the test runs once this side did.
    pub leaves: bool,
}

/// Where something is written, and what repeats it inside its function.
#[derive(Clone, Debug, Default)]
pub struct At {
    pub fun: usize,
    pub line: u32,
    pub node: NodeId,
    /// The innermost first.
    pub turns: Vec<Turn>,
    /// In a loop without end that waits, its pace at each turn.
    pub pace: Option<starts::Pace>,
    /// Kept after the first time.
    pub once: bool,
    /// Behind a flag that the work itself sets: of `once`, the surest part.
    pub settled: bool,
    /// Only on the way of an error.
    pub rare: bool,
    /// Under a test, or after one that may leave the function.
    pub tested: bool,
    /// Under a test that picks one value of what a loop around gives: one turn, not each.
    pub part: bool,
    /// A parameter a test around it picks one value of.
    pub pick: Option<String>,
    /// A statement after it, still inside the loop, leaves the function.
    pub leaves: bool,
    /// On the way of an error out of its function: once at most, and not of every call.
    pub term: bool,
    pub arms: Vec<Arm>,
    /// Runs only when nobody gave these parameters: `known ?? load()`.
    pub unless: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Site {
    pub at: At,
    pub name: String,
    /// Everything it is given is the same each time.
    pub fixed: bool,
    pub args: u16,
    /// Set by whoever resolves the calls: `(file, node of the function)`.
    pub to: Vec<(u32, NodeId)>,
    /// A name used as a value, not called here.
    pub mention: bool,
    /// The name before the point: `Order` of `Order.where`.
    pub recv: String,
    /// What runs the function named here.
    pub start: Option<Start>,
    pub given: Vec<Given>,
    /// A function handed over: to which call, and as which argument.
    pub into: Option<Into>,
    /// The named collection whose elements this site runs, or stands in.
    pub thru: Option<Thru>,
}

/// A collection of functions by the name that holds it.
#[derive(Clone, Debug, PartialEq)]
pub enum Thru {
    /// A constant of a module: `TOOLS = [a, b]`.
    Const(String),
    /// A local holding them: `tools = [a, b]`.
    Local(String),
    /// A parameter holding them: `for t in tools: t()`.
    Param(String),
    /// One element of it, picked by a name: `TOOLS[name]()`.
    Sub(String),
}

#[derive(Clone, Debug)]
pub struct Into {
    pub call: NodeId,
    pub at: usize,
    pub key: Option<String>,
    /// Written under a name, `{ render: () => … }`: only who takes it runs it.
    pub only: bool,
}

#[derive(Clone, Debug)]
pub struct Ask {
    pub at: At,
    pub said: Statement,
    pub text: String,
    /// Written for a library: the text is ours, not the project's.
    pub orm: bool,
    /// All its rows are compared, joined or put in a map where they land.
    pub all: bool,
    /// It asks for every column.
    pub star: bool,
}

#[derive(Clone, Debug)]
pub struct Costly {
    pub at: At,
    pub work: Work,
    pub text: String,
    /// The same at each turn of the loops around.
    pub fixed: bool,
    /// The file or the key that it reads or writes.
    pub on: Option<Target>,
    /// A whole write of a value cut to a fixed number in this function.
    pub bounded: bool,
    /// Read off the screen position, not only a size: it moves on scroll.
    pub pos: bool,
    /// A computed style read for a style, not a size: `display`, `color`.
    pub style: bool,
    /// The receiver, when a search walks only if it is a list.
    pub maybe: Option<String>,
    /// Names a wait gives to what follows, names it reads or stands
    /// behind an early way out on, and waits inside this call.
    pub makes: Vec<String>,
    pub needs: Vec<String>,
    pub nested: Vec<NodeId>,
    /// Waits it runs at the same time as, inside one `Promise.all`.
    pub alongside: Vec<NodeId>,
}

#[derive(Clone, Debug)]
pub struct File {
    pub path: String,
    pub lang: Lang,
    pub funs: Vec<Fun>,
    pub sites: Vec<Site>,
    pub asks: Vec<Ask>,
    pub costly: Vec<Costly>,
    /// Work that is only a candidate, never told alone.
    pub minor: Vec<Costly>,
    /// Work on something whole, known by its name alone: only for a list.
    pub bulk: Vec<Costly>,
    pub defines: Vec<(Define, At)>,
    /// Local name: module and name there.
    pub imports: HashMap<String, (String, String)>,
    pub engine: Engine,
    /// Functions that call themselves twice for the same thing.
    pub doubled: Vec<(At, String)>,
    /// Makes its tables only when they are missing: they last.
    pub lasting: bool,
    pub rounds: Vec<Round>,
    /// Constants of the module, with the start of their value.
    pub constants: HashMap<String, String>,
}

/// Reads one file. `path` tells what a framework runs by itself.
pub fn read(tree: &Tree, source: &str, path: &str) -> File {
    let cx = Cx::new(tree, source);
    let mut r = Reader { cx: &cx, path, lines: line_starts(source), of: HashMap::new(), out: File { path: path.into(), lang: tree.lang, funs: vec![Fun { full: String::new(), line: 1, ..Fun::default() }], sites: Vec::new(), asks: Vec::new(), costly: Vec::new(), minor: Vec::new(), bulk: Vec::new(), defines: Vec::new(), imports: HashMap::new(), engine: Engine::Unknown, doubled: Vec::new(), lasting: false, rounds: Vec::new(), constants: HashMap::new() } };
    r.functions();
    r.page_writes();
    r.observers();
    r.places();
    r.await_deps();
    r.rounds();
    r.gives();
    r.out
}

/// A file that only defines tables: `.sql`, `schema.prisma`.
pub fn define(source: &str, path: &str) -> File {
    let mut f = File { path: path.into(), lang: Lang::Python, funs: vec![Fun { line: 1, ..Fun::default() }], sites: Vec::new(), asks: Vec::new(), costly: Vec::new(), minor: Vec::new(), bulk: Vec::new(), defines: Vec::new(), imports: HashMap::new(), engine: Engine::Unknown, doubled: Vec::new(), lasting: false, rounds: Vec::new(), constants: HashMap::new() };
    if path.ends_with(".prisma") {
        f.engine = crate::base::orm::prisma_engine(source);
        f.defines = crate::base::orm::prisma(source).into_iter().map(|(d, line)| (d, At { line, ..At::default() })).collect();
        return f;
    }
    // One statement after another, to know the line of each.
    let mut line = 1;
    for piece in source.split_inclusive(';') {
        let blank = piece.len() - piece.trim_start().len();
        let first = line + piece[..blank].matches('\n').count() as u32;
        line += piece.matches('\n').count() as u32;
        if piece.len() < 200_000 {
            f.defines.extend(sql::read(piece).1.into_iter().map(|d| (d, At { line: first, ..At::default() })));
        }
    }
    let low = source.to_ascii_lowercase();
    let is = |l: &[&str]| l.iter().any(|w| low.contains(w));
    f.engine = if is(&["autoincrement", "pragma ", "without rowid"]) {
        Engine::Sqlite
    } else if is(&["engine=innodb", "auto_increment", "engine = innodb"]) {
        Engine::Mysql
    } else if is(&["timestamptz", "jsonb", "bigserial", " serial", "gen_random_uuid", "plpgsql", "pg_catalog", "with time zone"]) {
        Engine::Postgres
    } else {
        Engine::Unknown
    };
    f
}

/// A call that keeps what it is given as a set or a map, or joins things.
fn map_call(name: &str) -> bool {
    matches!(name, "set" | "dict" | "frozenset" | "Counter" | "defaultdict" | "OrderedDict") || crate::size::words(name).iter().any(|w| w == "join")
}

/// Does `id`, the node of an ask, land where all its rows are needed?
fn whole_used(cx: &Cx, id: NodeId, home: NodeId) -> bool {
    let t = cx.t;
    let mut from = id;
    for p in cx.above(id) {
        if p == home {
            break;
        }
        match cx.kind(p) {
            Kind::Binary if matches!(t.node(p).op, Op::In | Op::NotIn | Op::Eq | Op::Ne) => return true,
            Kind::Comp if matches!(t.node(p).op, Op::MapOf | Op::SetOf) => return true,
            Kind::Call if cx.called(p).is_some_and(|c| map_call(c.name)) => return true,
            Kind::Let | Kind::Assign => {
                if t.node(from).role == Role::Value {
                    if let Some(place) = t.with_role(p, Role::Target).find_map(|x| cx.place(x)) {
                        return used_whole(cx, &place, home);
                    }
                }
                break;
            }
            Kind::Return | Kind::Loop | Kind::If | Kind::Block | Kind::Function => break,
            _ => {}
        }
        from = p;
    }
    false
}

/// Is the place `place` compared, joined or put in a map, in `home`?
fn used_whole(cx: &Cx, place: &str, home: NodeId) -> bool {
    let t = cx.t;
    let vars = cx.vars(home);
    let Some(v) = vars.get(place) else { return false };
    for u in &v.uses {
        let mut from = *u;
        for p in cx.above(*u) {
            if p == home {
                break;
            }
            match cx.kind(p) {
                Kind::Binary if matches!(t.node(p).op, Op::In | Op::NotIn | Op::Eq | Op::Ne) && matches!(t.node(from).role, Role::Left | Role::Right) => return true,
                Kind::Comp if matches!(t.node(p).op, Op::MapOf | Op::SetOf) => return true,
                Kind::Call => {
                    if let Some(c) = cx.called(p) {
                        if map_call(c.name) || matches!(c.name, "groupBy" | "group_by" | "index_by" | "keyBy" | "to_h" | "associateBy" | "associate" | "toMap" | "groupingBy") {
                            return true;
                        }
                    }
                }
                Kind::Block | Kind::Function | Kind::Loop | Kind::If | Kind::Return => break,
                _ => {}
            }
            from = p;
        }
    }
    false
}

/// Does this SQL ask for every column?
fn star(s: &str) -> bool {
    let up = s.to_ascii_uppercase();
    let Some(at) = up.find("SELECT") else { return false };
    let after = &up[at + 6..];
    let proj = after.split(" FROM ").next().unwrap_or(after);
    proj.contains('*') && !proj.contains("COUNT(")
}

fn line_starts(s: &str) -> Vec<u32> {
    std::iter::once(0).chain(s.bytes().enumerate().filter(|b| b.1 == b'\n').map(|b| b.0 as u32 + 1)).collect()
}

pub(super) struct Reader<'a, 'b> {
    pub(super) cx: &'b Cx<'a>,
    path: &'b str,
    lines: Vec<u32>,
    /// Function node, or node of a constant: its position in `funs`.
    pub(super) of: HashMap<NodeId, usize>,
    pub(super) out: File,
}

impl Reader<'_, '_> {
    fn line(&self, id: NodeId) -> u32 {
        let at = self.cx.t.node(id).start;
        self.lines.partition_point(|l| *l <= at) as u32
    }

    fn last_line(&self, id: NodeId) -> u32 {
        let end = self.cx.t.node(id).end.max(1) - 1;
        self.lines.partition_point(|l| *l <= end) as u32
    }

    fn functions(&mut self) {
        let (cx, t) = (self.cx, self.cx.t);
        for f in t.functions() {
            if t.node(f).is(flag::DECLARATION) || cx.each_of(f).is_some() {
                continue;
            }
            let lambda = cx.lambda(f);
            let name = if lambda { given_name(cx, f) } else { t.name(f).to_owned() };
            let class = cx.above(f).find(|a| cx.kind(*a) == Kind::Class).map(|c| t.name(c).to_owned());
            let full = class.filter(|c| !c.is_empty()).map_or(name.clone(), |c| format!("{c}.{name}"));
            let (kept, fixed_key, aged) = kept(cx, f);
            let fun = Fun { full, line: self.line(f), end: self.last_line(f), node: f, params: t.with_role(f, Role::Param).map(|p| t.name(p).to_owned()).collect(), starts: starts::of(cx, f, &name, self.path), kept, fixed_key, aged, once: once_only(cx, f), constant: false, lambda: lambda && name.is_empty(), takes: takes(cx, f), gives: None, step: step(cx, f), adds: adds(cx, f), statik: t.node(f).is(flag::STATIC), inside: cx.above(f).find_map(|a| self.of.get(&a).copied()), name, caps: Vec::new(), state: false, ro: false, writes: Vec::new() };
            self.of.insert(f, self.out.funs.len());
            self.out.funs.push(fun);
        }
        // Tables of functions, texts, settings: what the module holds by name.
        for s in t.children(0) {
            let s = if cx.kind(s) == Kind::Block { t.children(s).next().unwrap_or(s) } else { s };
            if !matches!(cx.kind(s), Kind::Let | Kind::Assign) {
                continue;
            }
            let Some(target) = t.child(s, Role::Target).filter(|x| cx.kind(*x) == Kind::Name) else { continue };
            if constant_name(t.name(target)) || t.lang == Lang::Go {
                self.out.constants.insert(t.name(target).to_owned(), t.child(s, Role::Value).map_or(String::new(), |v| size::short(cx.text(v))));
            }
            if t.child(s, Role::Value).is_none_or(|v| matches!(cx.kind(cx.bare(v)), Kind::Function | Kind::Call)) && !holds_text(cx, s) {
                continue;
            }
            let name = t.name(target).to_owned();
            self.of.insert(s, self.out.funs.len());
            self.out.funs.push(Fun { full: name.clone(), name, node: s, line: self.line(s), constant: true, ..Fun::default() });
        }
        self.captures();
    }

    /// Where each function changes the page, in its own body.
    fn page_writes(&mut self) {
        let (cx, t) = (self.cx, self.cx.t);
        for f in 1..self.out.funs.len() {
            let node = self.out.funs[f].node;
            if cx.kind(node) != Kind::Function {
                continue;
            }
            let mut at = Vec::new();
            for n in t.subtree(node) {
                if page_write(cx, n) && cx.above(n).find(|a| cx.kind(*a) == Kind::Function) == Some(node) {
                    at.push(n);
                }
            }
            self.out.funs[f].writes = at;
        }
        let mut at = Vec::new();
        for n in t.subtree(0) {
            if page_write(cx, n) && cx.above(n).find(|a| cx.kind(*a) == Kind::Function).is_none() {
                at.push(n);
            }
        }
        self.out.funs[0].writes = at;
    }

    /// What a `ResizeObserver` of this file runs.
    fn observers(&mut self) {
        let (cx, t) = (self.cx, self.cx.t);
        for id in 0..t.nodes.len() as NodeId {
            let Some(c) = cx.called(id).filter(|c| c.name == "ResizeObserver") else { continue };
            for a in &c.args {
                let a = cx.bare(*a);
                let f = if cx.kind(a) == Kind::Function {
                    Some(a)
                } else {
                    self.held(a).or_else(|| t.functions().find(|f| !t.name(*f).is_empty() && t.name(*f) == t.name(a)))
                };
                if let Some(f) = f {
                    if let Some(&j) = self.of.get(&f) {
                        self.out.funs[j].ro = true;
                    }
                }
            }
        }
    }

    /// What each function reads from the function around it, and whether it reads a state set for each turn.
    fn captures(&mut self) {
        let (cx, t) = (self.cx, self.cx.t);
        let funs: Vec<NodeId> = self.out.funs.iter().map(|f| f.node).collect();
        let insides: Vec<Option<usize>> = self.out.funs.iter().map(|f| f.inside).collect();
        for f in 1..funs.len() {
            let node = funs[f];
            if cx.kind(node) != Kind::Function {
                continue;
            }
            let mut around: Vec<NodeId> = Vec::new();
            let mut at = insides[f];
            while let Some(i) = at {
                around.push(funs[i]);
                at = insides[i];
            }
            let mut caps: Vec<Origin> = Vec::new();
            let mut state = false;
            let put = |o: Origin, caps: &mut Vec<Origin>| {
                if !caps.contains(&o) {
                    caps.push(o);
                }
            };
            for n in t.subtree(node) {
                match cx.kind(n) {
                    Kind::Call => {
                        let Some(c) = cx.called(n) else { continue };
                        if c.name == "getStore" {
                            state = true;
                        }
                        if c.name == "get" {
                            if let Some(r) = c.recv {
                                if self.made_by(r, "ContextVar") {
                                    state = true;
                                }
                            }
                        }
                    }
                    Kind::This => put(Origin::Own, &mut caps),
                    Kind::Member => {
                        if cx.place(n).is_some_and(|p| p.starts_with("this.") || p.starts_with("self.")) {
                            put(Origin::Own, &mut caps);
                        }
                    }
                    Kind::Name => {
                        if self.made_by(n, "local") {
                            state = true;
                        }
                        if cx.place(n).is_some_and(|p| p.starts_with("this.") || p.starts_with("self.")) {
                            put(Origin::Own, &mut caps);
                            continue;
                        }
                        let Some(first) = self.origin(n).first().copied() else { continue };
                        let scope = self.scope(first.node);
                        if scope == node {
                            continue;
                        }
                        match self.named_origin(n) {
                            Some(Origin::Param(p)) if around.contains(&scope) => put(Origin::Param(p), &mut caps),
                            Some(Origin::Moves) if scope == 0 || around.contains(&scope) => put(Origin::Moves, &mut caps),
                            Some(Origin::Here(name)) if around.contains(&scope) => {
                                let mut seen = std::collections::HashSet::new();
                                let _ = seen.insert(name);
                                for o in self.through(first.value, &around, &mut seen, 0) {
                                    put(o, &mut caps);
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            self.out.funs[f].caps = caps;
            self.out.funs[f].state = state;
        }
    }

    /// What `value` is made of, through the locals of the functions around: only what may change is kept.
    fn through(&self, value: Option<NodeId>, around: &[NodeId], seen: &mut std::collections::HashSet<String>, depth: u32) -> Vec<Origin> {
        let (cx, t) = (self.cx, self.cx.t);
        let Some(value) = value else { return vec![Origin::Moves] };
        if depth > 3 {
            return vec![Origin::Moves];
        }
        let mut out: Vec<Origin> = Vec::new();
        let put = |o: Origin, out: &mut Vec<Origin>| {
            if !out.contains(&o) {
                out.push(o);
            }
        };
        for n in t.subtree(value) {
            match cx.kind(n) {
                Kind::This => put(Origin::Own, &mut out),
                Kind::Member => {
                    if cx.place(n).is_some_and(|p| p.starts_with("this.") || p.starts_with("self.")) {
                        put(Origin::Own, &mut out);
                    }
                }
                Kind::Name => {
                    if cx.place(n).is_some_and(|p| p.starts_with("this.") || p.starts_with("self.")) {
                        put(Origin::Own, &mut out);
                        continue;
                    }
                    let Some(first) = self.origin(n).first().copied() else { continue };
                    let scope = self.scope(first.node);
                    match self.named_origin(n) {
                        Some(Origin::Param(p)) if around.contains(&scope) => put(Origin::Param(p), &mut out),
                        Some(Origin::Moves) if scope == 0 || around.contains(&scope) => put(Origin::Moves, &mut out),
                        Some(Origin::Here(name)) if around.contains(&scope) && seen.insert(name.clone()) => {
                            for o in self.through(first.value, around, seen, depth + 1) {
                                put(o, &mut out);
                            }
                        }
                        Some(Origin::Here(_)) if around.contains(&scope) => put(Origin::Moves, &mut out),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// A value made by a call to `maker`: a `ContextVar(…)`, a `threading.local()`.
    fn made_by(&self, id: NodeId, maker: &str) -> bool {
        let cx = self.cx;
        self.origin(id).iter().any(|d| d.value.is_some_and(|v| cx.called(v).is_some_and(|c| c.name == maker && (maker != "local" || c.recv.is_some_and(|r| cx.text(r).ends_with("threading"))))))
    }

    /// The function that runs `id`, and the node where it starts.
    fn owner(&self, id: NodeId) -> usize {
        self.cx.above(id).find_map(|a| self.of.get(&a).copied()).unwrap_or(0)
    }

    pub(super) fn at(&self, id: NodeId) -> At {
        let (cx, t) = (self.cx, self.cx.t);
        let fun = self.owner(id);
        let mut at = At { fun, line: self.line(id), node: id, ..At::default() };
        let reps = cx.repeats(id);
        let bound: Vec<String> = reps.iter().flat_map(|r| r.bound.iter().cloned()).collect();
        for r in &reps {
            // Before a way out of this loop it runs once at most for it: no
            // turn and no pace from it.
            if terminal_before(cx, id, r.node) {
                continue;
            }
            if let Some(pace) = starts::pace(cx, r) {
                at.pace = Some(pace);
                break;
            }
            at.turns.push(self.turn(r, id));
        }
        let home = self.out.funs[fun].node;
        let params: Vec<String> = t.with_role(home, Role::Param).map(|p| t.name(p).to_owned()).collect();
        // A statement after it in this block leaves: one turn at most.
        {
            let mut from = id;
            for a in cx.above(id) {
                if a == home || matches!(cx.kind(a), Kind::Loop | Kind::Comp) {
                    break;
                }
                if matches!(cx.kind(a), Kind::Return | Kind::Throw) || exit_call(cx, a) {
                    at.leaves = true;
                    break;
                }
                if cx.kind(a) == Kind::Block && t.children(a).skip_while(|c| *c != from).skip(1).any(|s| leaves_stmt(cx, s)) {
                    at.leaves = true;
                    break;
                }
                from = a;
            }
        }
        // On the way of an error out of this function: once at most for a call.
        if !at.term {
            for a in cx.above(id).take_while(|a| *a != home) {
                if cx.kind(a) == Kind::Function {
                    break;
                }
                if cx.kind(a) == Kind::Throw || exit_call(cx, a) {
                    at.term = true;
                    break;
                }
            }
        }
        let mut from = id;
        for a in cx.above(id) {
            if a == home {
                break;
            }
            if cx.kind(a) == Kind::Catch {
                at.rare = true;
            }
            if matches!(cx.kind(a), Kind::If | Kind::Switch) && t.node(from).role != Role::Cond {
                let arm = if cx.kind(a) == Kind::If { (t.node(from).role == Role::Else) as u8 } else { t.children(a).position(|c| c == from).unwrap_or(0) as u8 };
                at.arms.push(Arm { at: a, arm, leaves: leaves(cx, from) });
            }
            // `if x is None: x = load()`
            if cx.kind(a) == Kind::If && t.node(from).role != Role::Cond && at.turns.is_empty() {
                at.settled |= guarded(cx, a, from);
                at.once |= at.settled || t.child(a, Role::Cond).is_some_and(|c| remembers(cx, c, a));
            }
            at.unless.extend(self.stands_for(a, from, home));
            // `this.pool ||= make()`, `global.client ?? make()`
            if matches!(t.node(a).op, Op::Or | Op::Nullish) && t.node(from).role != Role::Left && at.turns.is_empty() {
                let left = t.child(a, Role::Left).or_else(|| t.child(a, Role::Target));
                at.once |= left.is_some_and(|l| ["this.", "self.", "global", "@", "window."].iter().any(|w| cx.text(l).starts_with(w)) || cx.place(l).is_some_and(|p| lasts(cx, l, &p)) || cx.kind(cx.bare(l)) == Kind::Index && t.child(cx.bare(l), Role::Object).is_some_and(|o| cx.text(o).starts_with("global")));
            }
            // `searchState ?? SearchState(self)`: only while there is none yet.
            at.once |= t.lang == Lang::Swift && t.node(a).op == Op::Nullish && t.node(from).role != Role::Left;
            if !bound.is_empty() {
                let one = |cond: NodeId, same: bool| picks(cx, cond, &bound, same);
                let role = t.node(from).role;
                at.part |= match cx.kind(a) {
                    Kind::If => t.child(a, Role::Cond).is_some_and(|c| c != from && one(c, role == Role::Then).is_some()),
                    Kind::Switch => t.child(a, Role::Subject).or_else(|| t.child(a, Role::Cond)).is_some_and(|c| c != from && is_bound(cx, c, &bound).is_some()),
                    Kind::Binary if role == Role::Right => match t.node(a).op {
                        Op::And => t.child(a, Role::Left).is_some_and(|c| one(c, true).is_some()),
                        Op::Or => t.child(a, Role::Left).is_some_and(|c| one(c, false).is_some()),
                        _ => false,
                    },
                    // `if (name !== "fx_rates") continue;` before it in the same block.
                    Kind::Block => t.children(a).filter(|s| *s < from).any(|s| {
                        cx.kind(s) == Kind::If
                            && t.child(s, Role::Cond).is_some_and(|c| one(c, false).is_some())
                            && t.child(s, Role::Then).is_some_and(|th| t.subtree(th).any(|n| matches!(cx.kind(n), Kind::Continue | Kind::Break | Kind::Return | Kind::Throw)))
                    }),
                    _ => false,
                };
            }
            if at.pick.is_none() {
                let one = |cond: NodeId, same: bool| picks(cx, cond, &params, same);
                let role = t.node(from).role;
                at.pick = match cx.kind(a) {
                    Kind::If => t.child(a, Role::Cond).filter(|c| *c != from).and_then(|c| one(c, role == Role::Then)),
                    Kind::Switch => t.child(a, Role::Subject).or_else(|| t.child(a, Role::Cond)).filter(|c| *c != from).and_then(|c| is_bound(cx, c, &params)),
                    Kind::Binary if role == Role::Right => match t.node(a).op {
                        Op::And => t.child(a, Role::Left).and_then(|c| one(c, true)),
                        Op::Or => t.child(a, Role::Left).and_then(|c| one(c, false)),
                        _ => None,
                    },
                    _ => None,
                };
            }
            from = a;
        }
        at.once |= self.out.funs[fun].kept && !self.out.funs[fun].aged;
        at.once |= self.out.funs[fun].once;
        at.settled |= self.out.funs[fun].once;
        at.tested = cx.above(id).take_while(|a| *a != home).any(|a| match cx.kind(a) {
            Kind::If => t.child(a, Role::Cond).is_none_or(|c| !t.subtree(c).contains(&id)),
            Kind::Case => true,
            Kind::Block => t.children(a).take_while(|s| *s < id && !t.subtree(*s).contains(&id)).any(|s| cx.kind(s) == Kind::If && t.child(s, Role::Then).is_some_and(|x| t.subtree(x).any(|n| cx.kind(n) == Kind::Return))),
            _ => false,
        });
        at
    }

    /// The parameter that `from`, a part of `a`, replaces when it is missing.
    fn stands_for(&self, a: NodeId, from: NodeId, home: NodeId) -> Option<String> {
        let (cx, t) = (self.cx, self.cx.t);
        // `if (direct) return direct;` before it in the same block: what
        // follows runs only when the name is missing. The name is a local
        // here, not a parameter: whoever reads `unless` tells the two apart.
        if cx.kind(a) == Kind::Block {
            for s in t.children(a) {
                if s >= from {
                    break;
                }
                if cx.kind(s) != Kind::If {
                    continue;
                }
                let Some(cond) = t.child(s, Role::Cond) else { continue };
                let Some((name, missing)) = asks_missing(cx.text(cond)).map(|(n, m)| (n.to_owned(), m)).or_else(|| guard_place(cx, cond)) else { continue };
                let then_leaves = t.child(s, Role::Then).is_some_and(|b| leaves(cx, b));
                let else_leaves = t.child(s, Role::Else).is_some_and(|b| leaves(cx, b));
                if !missing && then_leaves || missing && else_leaves {
                    return Some(name.to_owned());
                }
            }
            return None;
        }
        let role = t.node(from).role;
        let name = match cx.kind(a) {
            Kind::Param if role == Role::Default => t.name(a).to_owned(),
            Kind::If if role != Role::Cond => {
                let (name, missing) = asks_missing(cx.text(t.child(a, Role::Cond)?))?;
                if missing == (role == Role::Else) {
                    return None;
                }
                name.to_owned()
            }
            _ if matches!(t.node(a).op, Op::Or | Op::Nullish) && role != Role::Left => t.name(cx.bare(t.child(a, Role::Left).or_else(|| t.child(a, Role::Target))?)).to_owned(),
            _ => return None,
        };
        self.cx.vars(home).get(&name).is_some_and(|v| v.defs.iter().any(|d| d.how == How::Param)).then_some(name)
    }

    fn turn(&self, r: &Repeat, id: NodeId) -> Turn {
        let cx = self.cx;
        let s = size::turns(cx, r);
        // `for attempt in range(retries): … return answer` runs once as a rule.
        let counts = r.over.is_some_and(|o| cx.text(o).starts_with("range(")) || cx.t.node(r.node).op == Op::ForC;
        // A count of things gone through, with the turn used as their place, is a search, not tries.
        let over = r.over.map_or("", |o| cx.text(o));
        let searched = over_base(over) != over || over.contains("len(") || over.contains(".size()") || over.contains(".count()");
        let placed = r.body.iter().any(|b| b.clone().any(|n| cx.kind(n) == Kind::Index && cx.t.child(n, Role::Index).is_some_and(|i| cx.names_in(i).iter().any(|x| r.bound.contains(x)))));
        let tries = counts && !searched && !placed && s.level < Level::Many && r.body.iter().any(|b| b.clone().any(|n| cx.kind(n) == Kind::Return && cx.home(n) == cx.home(r.node)));
        if tries {
            return Turn { over: String::new(), level: Level::Fixed, why: String::new(), moves: true, node: r.node, like: Like::Nothing, stops: false };
        }
        Turn { over: r.over.map_or(String::new(), |o| size::short(cx.text(o))), level: s.level, why: s.why, moves: !cx.stable(id, r), node: r.node, like: r.over.map_or(Like::Nothing, |o| self.like(o, 0)), stops: exits(cx, r) }
    }

    fn places(&mut self) {
        let (cx, t) = (self.cx, self.cx.t);
        // A lambda runs where it is written, unless something else runs it.
        for f in 1..self.out.funs.len() {
            let (node, lambda) = (self.out.funs[f].node, cx.kind(self.out.funs[f].node) == Kind::Function && cx.lambda(self.out.funs[f].node));
            let passed = if lambda { starts::passed(cx, node) } else { Passed::Never };
            let held = !self.out.funs[f].name.is_empty();
            // `TASKS = { read: () => … }`: run through the table.
            let tabled = cx.kind(cx.up[node as usize]) == Kind::Entry && self.out.funs[self.owner(node)].constant;
            let mut given = into(cx, node);
            let project = given.as_ref().is_some_and(|g| cx.called(g.call).is_some_and(|c| work::bare_own(cx, g.call, &c) || work::method_own(cx, &c)));
            let only = (held || project) && passed == Passed::Plain && !tabled;
            given.iter_mut().for_each(|g| g.only = only);
            if only && given.is_none() || matches!(passed, Passed::Never | Passed::Start(_)) {
                continue;
            }
            let mut at = self.at(node);
            at.once |= passed == Passed::Once;
            self.out.sites.push(Site { at, name: String::new(), fixed: false, args: 0, to: vec![(HERE, node)], mention: true, recv: String::new(), start: None, given: Vec::new(), into: given, thru: self.collection_thru(cx, node) });
        }
        let mut joined: Vec<(NodeId, u32)> = Vec::new();
        for id in 0..t.nodes.len() as NodeId {
            if cx.held(id) {
                continue;
            }
            match cx.kind(id) {
                Kind::Import => {
                    let module = t.name(id).to_owned();
                    self.engine(&module);
                    for n in t.children(id).filter(|n| cx.kind(*n) == Kind::ImportName) {
                        let name = t.name(n).to_owned();
                        let local = t.child(n, Role::Target).map_or(name.clone(), |x| t.name(x).to_owned());
                        self.out.imports.insert(local, (module.clone(), name));
                    }
                }
                Kind::Call => self.call(id),
                Kind::Member => {
                    if let Some(w) = work::member(cx, id) {
                        self.cost(id, w);
                    }
                    self.mention(id);
                }
                Kind::Name => self.mention(id),
                Kind::Literal | Kind::Template | Kind::Binary => {
                    if cx.kind(id) == Kind::Binary && matches!(t.node(id).op, Op::In | Op::NotIn) {
                        self.in_search(id);
                    }
                    // The whole text, not its pieces.
                    if joined.iter().any(|(n, end)| *n <= id && id < *end) {
                        continue;
                    }
                    if cx.kind(id) == Kind::Literal && t.node(id).op != Op::Str {
                        continue;
                    }
                    if let Some(s) = text::of(cx, id) {
                        if s.len() > 12 && sql::looks(&s) {
                            joined.push((id, t.subtree(id).end));
                            self.sql(id, s);
                        }
                    }
                }
                _ => {}
            }
        }
        for (said, node) in crate::base::orm::asks(cx) {
            let at = self.at(node);
            let home = self.out.funs[at.fun].node;
            self.out.asks.push(Ask { all: whole_used(cx, node, home), star: cx.text(node).contains(".all()"), at, said, text: size::short(cx.text(node)), orm: true });
        }
        for (d, node) in crate::base::orm::defines(cx, self.path) {
            let at = At { line: self.line(node), node, ..At::default() };
            self.out.defines.push((d, at));
        }
        self.twice();
    }

    fn engine(&mut self, module: &str) {
        let m = module.to_ascii_lowercase();
        let is = |l: &[&str]| l.iter().any(|w| m.contains(w));
        let e = if is(&["sqlite"]) {
            Engine::Sqlite
        } else if is(&["psycopg", "asyncpg", "postgres", "pgx", "lib/pq"]) || m == "pg" {
            Engine::Postgres
        } else if is(&["mysql"]) {
            Engine::Mysql
        } else {
            return;
        };
        self.out.engine = e;
    }

    fn sql(&mut self, id: NodeId, mut s: String) {
        let cx = self.cx;
        let mut completed = false;
        // `q += " ORDER BY …"`, where nothing chooses it.
        if let Some(name) = self.named(id) {
            let home = cx.home(id);
            for d in cx.vars(home).get(&name).map(|v| v.defs.clone()).unwrap_or_default() {
                let plain = !cx.above(d.node).take_while(|a| *a != home).any(|a| matches!(cx.kind(a), Kind::If | Kind::Loop | Kind::Switch));
                if d.how == How::Aug && d.node > id && plain {
                    if let Some(more) = d.value.and_then(|v| text::of(cx, v)) {
                        s = s + " " + &more;
                    }
                } else if d.how == How::Aug && d.node > id {
                    completed = true;
                }
            }
        }
        let at = self.at(id);
        self.out.lasting |= s.to_ascii_lowercase().contains("if not exists");
        // Another kind of base, that reads whole columns by design.
        if self.out.funs[at.fun].name.to_ascii_lowercase().contains("clickhouse") {
            return;
        }
        let (asks, defines) = sql::read(&s);
        for mut said in asks {
            if completed {
                said.blocks.iter_mut().for_each(|b| b.open = true);
            }
            let home = self.out.funs[at.fun].node;
            self.out.asks.push(Ask { all: whole_used(cx, id, home), star: star(&s), at: at.clone(), said, text: s.split_whitespace().collect::<Vec<_>>().join(" ").replace(sql::HOLE, "…"), orm: false });
        }
        for d in defines {
            self.out.defines.push((d, at.clone()));
        }
    }

    /// The variable that a value is given to.
    fn named(&self, id: NodeId) -> Option<String> {
        let (cx, t) = (self.cx, self.cx.t);
        let up = *cx.up.get(id as usize)?;
        (matches!(cx.kind(up), Kind::Let | Kind::Assign) && t.node(id).role == Role::Value).then(|| t.child(up, Role::Target).and_then(|x| cx.place(x))).flatten()
    }

    /// `x in xs` in Python or Kotlin, repeated by a loop: a walk unless `xs` answers at once.
    fn in_search(&mut self, id: NodeId) {
        let (cx, t) = (self.cx, self.cx.t);
        if !matches!(t.lang, Lang::Python | Lang::Kotlin) || cx.repeats(id).is_empty() {
            return;
        }
        let Some(r) = t.child(id, Role::Right) else { return };
        // A range answers by its ends, not by walking.
        if matches!(cx.kind(r), Kind::Binary | Kind::Range) {
            return;
        }
        if cx.list_kind(r) == Some(false) {
            return;
        }
        let maybe = match cx.shape(r) {
            Shape::List => None,
            Shape::Unknown if cx.list_kind(r) == Some(true) => None,
            Shape::Unknown if cx.place(r).is_some() => Some(size::short(cx.text(r))),
            _ => return,
        };
        self.out.bulk.push(Costly { at: self.at(id), work: Work::Search, text: size::short(cx.text(id)), fixed: false, on: None, bounded: false, pos: false, style: false, maybe, makes: Vec::new(), needs: Vec::new(), nested: Vec::new(), alongside: Vec::new() });
    }

    fn cost(&mut self, id: NodeId, work: Work) {
        let at = self.at(id);
        let named = work == Work::Spawn && self.cx.called(id).is_some_and(|c| c.args.iter().any(|a| self.cx.t.subtree(*a).any(|n| self.cx.kind(n) == Kind::Name)));
        let on = self.cx.called(id).and_then(|c| work::place(self.cx, &c, work)).map(|p| self.target(p, 0));
        let fixed = !named && at.turns.iter().all(|t| !t.moves);
        let pos = work == Work::Layout && self.cx.called(id).is_some_and(|c| matches!(c.name, "getBoundingClientRect" | "getClientRects")) && rect_moves(self.cx, id);
        let style = work == Work::Layout && self.cx.called(id).is_some_and(|c| c.name == "getComputedStyle") && style_read(self.cx, id);
        let bounded = matches!(work, Work::WriteFile | Work::StoreWrite) && written_cut(self.cx, id, work);
        self.out.costly.push(Costly { at, work, text: size::short(self.cx.text(id)), fixed, on, bounded, pos, style, maybe: None, makes: Vec::new(), needs: Vec::new(), nested: Vec::new(), alongside: Vec::new() });
    }

    fn call(&mut self, id: NodeId) {
        let (cx, t) = (self.cx, self.cx.t);
        let Some(c) = cx.called(id) else {
            // `TOOLS[name]()`: one element of a named collection is picked and run.
            if let Some(n) = subscript_root(cx, id) {
                let at = self.at(id);
                self.out.sites.push(Site { at, name: String::new(), fixed: false, args: 0, to: Vec::new(), mention: false, recv: String::new(), start: None, given: Vec::new(), into: None, thru: Some(Thru::Sub(n)) });
            }
            return;
        };
        if let Some(w) = work::call(cx, id, &c) {
            self.cost(id, w);
        } else if let Some(w) = work::minor(cx, id, &c) {
            let at = self.at(id);
            let fixed = at.turns.iter().all(|t| !t.moves);
            self.out.minor.push(Costly { at, work: w, text: size::short(cx.text(id)), fixed, on: None, bounded: false, pos: false, style: false, maybe: None, makes: Vec::new(), needs: Vec::new(), nested: Vec::new(), alongside: Vec::new() });
        } else if let Some((w, maybe)) = work::bulk(cx, id, &c) {
            self.out.bulk.push(Costly { at: self.at(id), work: w, text: size::short(cx.text(id)), fixed: false, on: None, bounded: false, pos: false, style: false, maybe, makes: Vec::new(), needs: Vec::new(), nested: Vec::new(), alongside: Vec::new() });
        }
        let mut at = self.at(id);
        let turn = cx.repeats(id).into_iter().next();
        let handle = |a: NodeId| {
            let named: Vec<String> = cx.names_in(a);
            !named.is_empty() && named.iter().all(|n| starts::handle(n)) || cx.kind(cx.bare(a)) == Kind::This
        };
        let plain = |a: NodeId| {
            t.subtree(a).all(|n| match cx.kind(n) {
                Kind::Name => constant_name(t.name(n)),
                Kind::Call | Kind::Function | Kind::This => false,
                _ => true,
            })
        };
        let recv = c.recv.map(|r| cx.text(r)).unwrap_or("");
        let own = c.recv.is_none_or(|r| handle(r) || plain(r) || self.out.imports.contains_key(recv) || turn.as_ref().is_some_and(|x| cx.stable(r, x)) && at.fun == 0);
        let fixed = own && c.args.iter().all(|a| handle(*a) || plain(*a));
        at.node = id;
        // `(read = listEntries) => read()`
        let usual = t.child(id, Role::Callee).filter(|_| c.recv.is_none()).map(|f| cx.defs(f)).and_then(|d| if let [d] = d[..] { Some(d) } else { None }).filter(|d| d.how == How::Param).and_then(|d| t.child(d.node, Role::Default)).filter(|v| cx.kind(*v) == Kind::Name).map(|v| t.name(v).to_owned())
            .or_else(|| c.recv.is_none().then(|| stands(cx, id, c.name)).flatten());
        // What `waitUntil` runs has nobody waiting for it.
        let mut held = id;
        let mut into = None;
        for a in cx.above(id) {
            if cx.kind(a) == Kind::Function {
                break;
            }
            if let Some(w) = cx.called(a).filter(|w| w.name == "waitUntil") {
                if let Some(at) = w.args.iter().position(|x| *x == held) {
                    into = Some(Into { call: a, at, key: None, only: true });
                }
                break;
            }
            held = a;
        }
        let thru = if c.recv.is_none() { self.thru_call(cx, id, c.name) } else { None };
        self.out.sites.push(Site { at, name: usual.unwrap_or_else(|| c.name.to_owned()), fixed, args: c.args.len() as u16, to: Vec::new(), mention: false, recv: if cx.implied(id) { IMPLIED.into() } else { size::short(recv) }, start: None, given: self.given(id), into, thru });
    }

    /// The collection whose elements a call of a loop variable runs, when
    /// the variable is bound by going through it: `for t in TOOLS: t()`.
    fn thru_call(&self, cx: &Cx, id: NodeId, name: &str) -> Option<Thru> {
        for r in cx.repeats(id) {
            if r.bound.iter().any(|b| b.as_str() == name) {
                if let Some(over) = r.over {
                    if let Some(x) = self.thru_over(cx, over, cx.home(id)) {
                        return Some(x);
                    }
                }
            }
        }
        // `map(lambda f: f(), TOOLS)`: the lambda is run for each element.
        let t = cx.t;
        let f = cx.above(id).find(|a| cx.kind(*a) == Kind::Function)?;
        if !cx.lambda(f) || !t.with_role(f, Role::Param).any(|p| t.name(p) == name) {
            return None;
        }
        let o = cx.called(cx.up[f as usize])?;
        if o.recv.is_some() || o.name != "map" {
            return None;
        }
        let over = o.args.iter().copied().find(|a| *a != f)?;
        self.thru_over(cx, over, cx.home(id))
    }

    /// What a loop goes through, as the collection that holds it.
    fn thru_over(&self, cx: &Cx, over: NodeId, home: NodeId) -> Option<Thru> {
        let t = cx.t;
        let o = cx.bare(over);
        if cx.kind(o) != Kind::Name {
            return None;
        }
        let n = t.name(o).to_owned();
        if cx.vars(home).get(&n).is_some_and(|v| v.defs.iter().any(|d| d.how == How::Param)) {
            return Some(Thru::Param(n));
        }
        if self.out.funs.iter().any(|f| f.constant && f.name == n) || constant_name(&n) {
            return Some(Thru::Const(n));
        }
        Some(Thru::Local(n))
    }

    /// The named collection `id` stands in, when it is in a list, a set, a
    /// map or a tuple given to a name: its elements are not run by that.
    fn collection_thru(&self, cx: &Cx, id: NodeId) -> Option<Thru> {
        let t = cx.t;
        let (mut from, mut seen) = (id, false);
        for p in cx.above(id) {
            match cx.kind(p) {
                Kind::List | Kind::Set | Kind::Map | Kind::Tuple | Kind::Entry => {
                    seen = true;
                    from = p;
                }
                Kind::Let | Kind::Assign => {
                    if !seen || t.node(from).role != Role::Value {
                        return None;
                    }
                    let owner = self.owner(id);
                    if self.out.funs[owner].constant {
                        return Some(Thru::Const(self.out.funs[owner].name.clone()));
                    }
                    let targets: Vec<NodeId> = t.with_role(p, Role::Target).collect();
                    return match targets[..] {
                        [x] if cx.kind(x) == Kind::Name => Some(Thru::Local(t.name(x).to_owned())),
                        _ => None,
                    };
                }
                Kind::Function | Kind::Call | Kind::Loop | Kind::Comp | Kind::Module => return None,
                _ => from = p,
            }
        }
        None
    }

    /// The function that a variable of this function holds.
    fn held(&self, id: NodeId) -> Option<NodeId> {
        let (cx, t) = (self.cx, self.cx.t);
        let [d] = self.origin(id)[..] else { return None };
        let v = cx.bare(d.value?);
        let f = match cx.called(v) {
            Some(c) if matches!(c.name, "useCallback" | "debounce" | "throttle") => *c.args.first()?,
            _ => v,
        };
        (cx.kind(f) == Kind::Function && self.scope(d.node) != 0 && t.node(f).size > 1 && self.of.contains_key(&f)).then_some(f)
    }

    /// A name used as a value: it may be a function that somebody runs later.
    fn mention(&mut self, id: NodeId) {
        let (cx, t) = (self.cx, self.cx.t);
        let n = t.node(id);
        let up = cx.up[id as usize];
        let own = matches!(n.role, Role::Callee | Role::Target | Role::Object | Role::Param | Role::Pattern | Role::Type | Role::Base | Role::Decorator) || matches!(cx.kind(up), Kind::Import | Kind::ImportName | Kind::Param | Kind::Type);
        // `HANDLERS[kind]` and `HANDLERS.get(kind)` run what the table holds.
        let table = n.role == Role::Object && n.kind == Kind::Name && constant_name(t.name(id));
        // A function given under the name it has.
        let value = !own && (n.kind == Kind::Name || t.child(id, Role::Object).is_some_and(|o| matches!(cx.kind(o), Kind::This | Kind::Name)));
        if !table && !value {
            return;
        }
        let name = t.name(id).to_owned();
        // `const load = () => …; window.addEventListener('scroll', load)`
        if n.kind == Kind::Name && !own {
            if let (Some(f), Passed::Start(s)) = (self.held(id), starts::passed(cx, id)) {
                let at = At { pace: None, ..self.at(id) };
                self.out.sites.push(Site { at, name, fixed: false, args: 0, to: vec![(HERE, f)], mention: true, recv: String::new(), start: Some(s), given: Vec::new(), into: None, thru: None });
                return;
            }
        }
        // A local of that name is not the function of that name, in a lambda too.
        if n.kind == Kind::Name && cx.above(id).filter(|a| cx.kind(*a) == Kind::Function).any(|f| cx.vars(f).get(&name).is_some_and(|v| !v.defs.is_empty())) {
            return;
        }
        let passed = starts::passed(cx, id);
        if passed == Passed::Never {
            return;
        }
        let mut at = self.at(id);
        at.once |= passed == Passed::Once;
        let recv = t.child(id, Role::Object).map(|o| cx.text(o).to_owned()).unwrap_or_default();
        let plain = passed == Passed::Plain;
        if let Passed::Start(s) = passed {
            // Told to the function once every name is known.
            self.out.sites.push(Site { at: At { pace: None, ..at }, name, fixed: false, args: 0, to: Vec::new(), mention: true, recv, start: Some(s), given: Vec::new(), into: None, thru: None });
            return;
        }
        let mut into = into(cx, id);
        if plain {
            if let Some(g) = &mut into {
                g.only = cx.called(g.call).is_some_and(|c| work::bare_own(cx, g.call, &c) || work::method_own(cx, &c));
            }
        }
        let thru = self.collection_thru(cx, id);
        let coll = self.out.funs.iter().any(|f| f.constant && f.name == name) || constant_name(&name) && self.out.imports.contains_key(&name);
        if coll && thru.is_none() && !called_thru(cx, id) && !given_back(cx, id) {
            // A collection read or passed runs none of its elements. Handed
            // to a call it stays, for what that call does with its parameter.
            match &mut into {
                Some(g) => g.only = true,
                None => return,
            }
        }
        self.out.sites.push(Site { at, name, fixed: true, args: 0, to: Vec::new(), mention: true, recv, start: None, given: Vec::new(), into, thru });
    }

    /// `[walk(c) for c in node if walk(c)]`: each level does the work of the
    /// one below twice.
    fn twice(&mut self) {
        let (cx, t) = (self.cx, self.cx.t);
        for f in t.functions().filter(|f| !cx.lambda(*f)) {
            // Keeping an answer is no advice when there is none to keep.
            if !returns_value(cx, f) {
                continue;
            }
            let name = t.name(f);
            let own = |n: NodeId| cx.called(n).filter(|c| c.name == name && !cx.implied(n) && !c.args.is_empty() && c.recv.is_none_or(|r| cx.kind(r) == Kind::This || matches!(cx.text(r), "self" | "this")));
            // `read(state)` twice reads two things: only what was taken apart is the same.
            let params: Vec<&str> = t.with_role(f, Role::Param).map(|p| t.name(p)).collect();
            let part = |n: &NodeId| cx.called(*n).is_some_and(|c| c.args.iter().any(|a| matches!(cx.kind(*a), Kind::Member | Kind::Index | Kind::Name) && !params.contains(&t.name(*a)) || matches!(cx.kind(*a), Kind::Member | Kind::Index)));
            // `value(raw)` in `value(forKey:in:)` is another function of the same name.
            let labels: Vec<&str> = t.with_role(f, Role::Param).map(|p| t.child(p, Role::Key).map_or(t.name(p), |k| t.name(k))).collect();
            let other = |n: NodeId| t.lang == Lang::Swift && t.with_role(n, Role::Arg).any(|a| if cx.kind(a) == Kind::NamedArg { !labels.contains(&t.name(a)) } else { cx.kind(a) != Kind::Function && !labels.contains(&"_") });
            let calls: Vec<NodeId> = t.subtree(f).filter(|n| !other(*n) && own(*n).is_some() && cx.home(*n) == f).filter(part).collect();
            for (i, a) in calls.iter().enumerate() {
                let Some(b) = calls[i + 1..].iter().find(|b| cx.text(**b) == cx.text(*a) && together(cx, *a, **b) && same_binding(cx, *a, **b)) else { continue };
                // A step that takes a part away twice, `fib(n - 1)`, is written once each.
                let at = self.at(*a);
                let _ = b;
                self.out.doubled.push((at, size::short(cx.text(*a))));
                break;
            }
        }
    }

    /// What each wait reads and gives, through local names and early ways
    /// out: enough to tell waits that need each other from waits that only
    /// follow each other.
    fn await_deps(&mut self) {
        let (cx, t) = (self.cx, self.cx.t);
        let mut nodes: Vec<NodeId> = Vec::new();
        let mut gave: HashMap<NodeId, Vec<String>> = HashMap::new();
        let mut read: HashMap<NodeId, Vec<String>> = HashMap::new();
        for w in self.out.costly.iter().chain(&self.out.minor).chain(&self.out.bulk).filter(|w| is_wait(w)) {
            nodes.push(w.at.node);
            gave.insert(w.at.node, gave_names(cx, w.at.node));
            read.insert(w.at.node, read_names(cx, w.at.node));
        }
        if nodes.is_empty() {
            return;
        }
        // (given names, names in the value, node, function around)
        let mut assigns: Vec<(Vec<String>, Vec<String>, NodeId, NodeId)> = Vec::new();
        for n in 0..t.nodes.len() as NodeId {
            if !matches!(cx.kind(n), Kind::Let | Kind::Assign) {
                continue;
            }
            let targets = given_names(cx, n);
            if targets.is_empty() {
                continue;
            }
            let values: Vec<String> = t.with_role(n, Role::Value).flat_map(|x| read_names(cx, x)).collect();
            let scope = cx.above(n).find(|a| cx.kind(*a) == Kind::Function).unwrap_or(0);
            assigns.push((targets, values, n, scope));
        }
        let mut needs: HashMap<NodeId, Vec<String>> = HashMap::new();
        let mut nested: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        for node in &nodes {
            let node = *node;
            let scopes = scopes_of(cx, node);
            let mut want = expand_names(&read[&node], node, &scopes, &assigns);
            nested.insert(node, nodes.iter().copied().filter(|o| *o != node && t.subtree(node).contains(o)).collect());
            // An early way out before this wait, on what an earlier wait gave.
            let home = scopes.first().copied().unwrap_or(0);
            let mut from = node;
            for a in cx.above(node) {
                if cx.kind(a) == Kind::Block {
                    for s in t.children(a) {
                        if s >= from {
                            break;
                        }
                        if cx.kind(s) != Kind::If {
                            continue;
                        }
                        let Some(then) = t.child(s, Role::Then) else { continue };
                        if !t.subtree(then).any(|n| matches!(cx.kind(n), Kind::Return | Kind::Throw) && scopes_of(cx, n).first().copied().unwrap_or(0) == home) {
                            continue;
                        }
                        if let Some(cond) = t.child(s, Role::Cond) {
                            let mut guard = expand_names(&read_names(cx, cond), s, &scopes, &assigns);
                            for other in &nodes {
                                if t.subtree(cond).contains(other) {
                                    for x in &gave[other] {
                                        if !guard.contains(x) {
                                            guard.push(x.clone());
                                        }
                                    }
                                }
                            }
                            for x in guard {
                                if !want.contains(&x) {
                                    want.push(x);
                                }
                            }
                        }
                    }
                }
                from = a;
            }
            needs.insert(node, want);
        }
        // Waits written in the array of one `Promise.all` run together, not
        // one after another, however many the call holds.
        let mut groups: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        for node in &nodes {
            if let Some(all) = promise_all_of(cx, *node) {
                groups.entry(all).or_default().push(*node);
            }
        }
        let mut alongside: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        for group in groups.values() {
            if group.len() < 2 {
                continue;
            }
            for node in group {
                alongside.insert(*node, group.iter().copied().filter(|o| o != node).collect());
            }
        }
        fill_waits(&mut self.out.costly, &gave, &needs, &nested, &alongside);
        fill_waits(&mut self.out.minor, &gave, &needs, &nested, &alongside);
        fill_waits(&mut self.out.bulk, &gave, &needs, &nested, &alongside);
    }
}

/// `tabsEls.length` for who reads it: the things themselves.
pub(super) fn over_base(over: &str) -> &str {
    for suf in ["?.length", ".length", "?.Length", ".Length"] {
        if let Some(base) = over.strip_suffix(suf) {
            return base;
        }
    }
    over
}

/// Does the body of `r` leave it by a `break` or a `return` of its own?
fn exits(cx: &Cx, r: &Repeat) -> bool {
    let home = cx.above(r.node).find(|a| cx.kind(*a) == Kind::Function);
    for range in &r.body {
        for n in range.clone() {
            if !matches!(cx.kind(n), Kind::Break | Kind::Return) || cx.above(n).find(|a| cx.kind(*a) == Kind::Function) != home {
                continue;
            }
            let mut own = true;
            for a in cx.above(n) {
                if a == r.node {
                    break;
                }
                match cx.kind(a) {
                    Kind::Function => {
                        own = false;
                        break;
                    }
                    Kind::Loop if cx.kind(n) == Kind::Break => {
                        own = false;
                        break;
                    }
                    Kind::Switch if cx.kind(n) == Kind::Break => {
                        own = false;
                        break;
                    }
                    _ => {}
                }
            }
            if own {
                return true;
            }
        }
    }
    false
}

/// Does `n` change what is on the page, so the next size read must measure again?
fn page_write(cx: &Cx, n: NodeId) -> bool {
    let t = cx.t;
    match cx.kind(n) {
        Kind::Assign => t.with_role(n, Role::Target).any(|x| matches!(t.name(x), "style" | "className" | "textContent" | "innerHTML" | "outerHTML" | "id") || cx.text(x).contains(".style.")),
        Kind::Call => {
            let Some(c) = cx.called(n) else { return false };
            let recv = c.recv.map_or("", |r| cx.text(r));
            matches!(c.name, "appendChild" | "append" | "prepend" | "insertBefore" | "insertAfter" | "replaceChild" | "replaceChildren" | "removeChild" | "remove" | "replaceWith" | "insertAdjacentHTML" | "insertAdjacentText" | "setAttribute" | "removeAttribute" | "after" | "before")
                || recv.contains("classList") && matches!(c.name, "add" | "remove" | "toggle" | "replace")
                || recv.contains(".style") && matches!(c.name, "setProperty" | "removeProperty")
        }
        _ => false,
    }
}

/// The fields of a rect that say where it stands, not how big it is.
const POS: &[&str] = &["top", "left", "right", "bottom", "x", "y"];

/// The fields of a computed style that say how it looks, not how big it is.
const STYLED: &[&str] = &["display", "visibility", "opacity", "position", "color"];

/// Is the answer of `getComputedStyle` at `id` read for a style alone?
/// Reading a style makes the browser work out styles, not finish layout.
fn style_read(cx: &Cx, id: NodeId) -> bool {
    let t = cx.t;
    // `getComputedStyle(el).display`, `....getPropertyValue("--x")`
    let mut from = id;
    for p in cx.above(id) {
        if cx.kind(p) == Kind::Member && t.child(p, Role::Object) == Some(from) {
            return t.node(p).role == Role::Callee && t.name(p) == "getPropertyValue" || t.node(p).role != Role::Callee && STYLED.contains(&t.name(p));
        }
        if cx.kind(p) == Kind::Unary {
            from = p;
            continue;
        }
        break;
    }
    // `const style = getComputedStyle(el); style.color`
    let home = cx.home(id);
    let mut places: Vec<String> = Vec::new();
    for n in t.subtree(home) {
        let holds = matches!(cx.kind(n), Kind::Let | Kind::Assign) && t.child(n, Role::Value).is_some_and(|v| t.subtree(v).contains(&id));
        if holds {
            if let Some(target) = t.child(n, Role::Target) {
                if cx.names_in(target).iter().any(|w| STYLED.contains(&w.as_str())) {
                    return true;
                }
                if let Some(p) = cx.place(target) {
                    places.push(p);
                }
            }
        }
    }
    !places.is_empty()
        && t.subtree(home).any(|n| match cx.kind(n) {
            Kind::Member => t.node(n).role != Role::Callee && STYLED.contains(&t.name(n)) && t.child(n, Role::Object).is_some_and(|o| cx.place(o).is_some_and(|p| places.contains(&p))),
            Kind::Call => {
                let Some(callee) = t.child(n, Role::Callee) else { return false };
                cx.kind(callee) == Kind::Member && t.name(callee) == "getPropertyValue" && t.child(callee, Role::Object).is_some_and(|o| cx.place(o).is_some_and(|p| places.contains(&p)))
            }
            _ => false,
        })
}

/// Does the rect `call` reads give a position, here or wherever it goes?
fn rect_moves(cx: &Cx, call: NodeId) -> bool {
    let t = cx.t;
    let mut at = call;
    let up = loop {
        let up = *cx.up.get(at as usize).unwrap_or(&sci_uast::NONE);
        if up == sci_uast::NONE {
            return true;
        }
        if matches!(cx.kind(up), Kind::Item | Kind::Cast) {
            at = up;
            continue;
        }
        break up;
    };
    // A field read on the spot: `rect.top`, or only `rect.width`.
    let mut on = at;
    let mut over = up;
    while cx.kind(over) == Kind::Member && t.child(over, Role::Object) == Some(on) {
        let name = t.name(over);
        if POS.contains(&name) {
            return true;
        }
        if matches!(name, "width" | "height") {
            return false;
        }
        on = over;
        over = *cx.up.get(on as usize).unwrap_or(&sci_uast::NONE);
    }
    if matches!(cx.kind(up), Kind::Let | Kind::Assign) && t.node(at).role == Role::Value {
        let targets: Vec<NodeId> = t.with_role(up, Role::Target).collect();
        if targets.iter().any(|x| matches!(cx.kind(*x), Kind::Member | Kind::Index)) {
            return true;
        }
        let whole: Vec<String> = targets.iter().filter(|x| cx.kind(**x) == Kind::Name).flat_map(|x| cx.names_in(*x)).collect();
        if whole.is_empty() {
            // Taken apart: `{ top }` of the rect, or only `{ width }`.
            let fields: Vec<String> = targets.iter().flat_map(|x| cx.names_in(*x)).collect();
            return fields.iter().any(|f| POS.contains(&f.as_str()));
        }
        let home = cx.home(call);
        for n in t.subtree(home) {
            if cx.kind(n) != Kind::Name || !whole.contains(&t.name(n).to_owned()) || matches!(t.node(n).role, Role::Target | Role::Pattern | Role::Param) {
                continue;
            }
            let parent = *cx.up.get(n as usize).unwrap_or(&sci_uast::NONE);
            if cx.kind(parent) == Kind::Member && t.node(n).role == Role::Object && matches!(t.name(parent), "width" | "height") {
                continue;
            }
            return true;
        }
        return false;
    }
    // Returned, kept in an object or a list, or handed on whole.
    true
}

/// Is this work a wait, for the list of what may be slow?
fn is_wait(w: &Costly) -> bool {
    matches!(w.work, Work::Http | Work::Wait | Work::Remote | Work::Spawn)
}

/// Put what each wait reads and gives on the waits of one list.
fn fill_waits(list: &mut [Costly], gave: &HashMap<NodeId, Vec<String>>, needs: &HashMap<NodeId, Vec<String>>, nested: &HashMap<NodeId, Vec<NodeId>>, alongside: &HashMap<NodeId, Vec<NodeId>>) {
    for w in list.iter_mut().filter(|w| is_wait(w)) {
        if let Some(m) = gave.get(&w.at.node) {
            w.makes = m.clone();
        }
        if let Some(m) = needs.get(&w.at.node) {
            w.needs = m.clone();
        }
        if let Some(m) = nested.get(&w.at.node) {
            w.nested = m.clone();
        }
        if let Some(m) = alongside.get(&w.at.node) {
            w.alongside = m.clone();
        }
    }
}

/// The `Promise.all` (or its kin) whose array holds `node`, when the wait
/// runs with the others written there: an `await` of its own in the array
/// runs in turn, and a lambda runs when it is called.
fn promise_all_of(cx: &Cx, node: NodeId) -> Option<NodeId> {
    for a in cx.above(node) {
        match cx.kind(a) {
            Kind::Function => return None,
            Kind::Unary if cx.t.node(a).op == Op::Await => return None,
            Kind::Call => {
                if let Some(c) = cx.called(a) {
                    let promise = c.recv.is_some_and(|r| cx.text(r) == "Promise");
                    if promise && matches!(c.name, "all" | "allSettled" | "race" | "any") {
                        return Some(a);
                    }
                }
            }
            _ => {}
        }
    }
    None
}

/// The functions around `id`, nearest first; the module alone when none.
fn scopes_of(cx: &Cx, id: NodeId) -> Vec<NodeId> {
    let mut out: Vec<NodeId> = cx.above(id).filter(|a| cx.kind(*a) == Kind::Function).collect();
    if out.is_empty() {
        out.push(0);
    }
    out
}

/// The names a place gives, whole and last part: `this.x` and `x`.
fn place_names(cx: &Cx, id: NodeId) -> Vec<String> {
    let t = cx.t;
    let mut out: Vec<String> = Vec::new();
    if let Some(p) = cx.place(id) {
        out.push(p.clone());
        let l = last(&p);
        if l != p {
            out.push(l);
        }
        return out;
    }
    for n in t.subtree(id) {
        if cx.kind(n) == Kind::Name {
            let name = t.name(n).to_owned();
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

/// The names that the `let` or the assignment `id` gives a value to, those
/// of a pattern included: `data` of `const { data } = …`.
fn given_names(cx: &Cx, id: NodeId) -> Vec<String> {
    let mut out: Vec<String> = cx.t.with_role(id, Role::Target).flat_map(|x| place_names(cx, x)).collect();
    let vars = cx.vars(cx.home(id));
    let mut more: Vec<&String> = vars.iter().filter(|(name, v)| !out.contains(name) && v.defs.iter().any(|d| d.node == id)).map(|(name, _)| name).collect();
    more.sort();
    let more: Vec<String> = more.into_iter().cloned().collect();
    out.extend(more);
    out
}

/// The names read in `root`, whole places and last parts.
fn read_names(cx: &Cx, root: NodeId) -> Vec<String> {
    let t = cx.t;
    let mut out: Vec<String> = Vec::new();
    for n in t.subtree(root) {
        if let Some(p) = cx.place(n) {
            if !out.contains(&p) {
                out.push(p.clone());
            }
            let l = last(&p);
            if !out.contains(&l) {
                out.push(l);
            }
        }
    }
    out
}

/// The names the value of `call` is given to, in its own function.
fn gave_names(cx: &Cx, call: NodeId) -> Vec<String> {
    let t = cx.t;
    let mut from = call;
    for a in cx.above(call) {
        if cx.kind(a) == Kind::Function {
            return Vec::new();
        }
        if matches!(cx.kind(a), Kind::Let | Kind::Assign) && t.node(from).role == Role::Value {
            return given_names(cx, a);
        }
        from = a;
    }
    Vec::new()
}

/// `seeds`, with what the names in it were given before `before`, in
/// `scopes`, until nothing more is found.
fn expand_names(seeds: &[String], before: NodeId, scopes: &[NodeId], assigns: &[(Vec<String>, Vec<String>, NodeId, NodeId)]) -> Vec<String> {
    let mut out: Vec<String> = seeds.to_vec();
    loop {
        let mut more = false;
        for (targets, values, node, scope) in assigns {
            if *node >= before || !scopes.contains(scope) || !targets.iter().any(|x| out.contains(x)) {
                continue;
            }
            for v in values {
                if !out.contains(v) {
                    out.push(v.clone());
                    more = true;
                }
            }
        }
        if !more {
            return out;
        }
    }
}

/// Do both run in the same turn, with nothing changed between them?
fn together(cx: &Cx, a: NodeId, b: NodeId) -> bool {
    let t = cx.t;
    let Some(top) = cx.above(a).find(|p| t.subtree(*p).contains(&b)) else { return false };
    let arm = |id: NodeId| std::iter::once(id).chain(cx.above(id)).take_while(|p| *p != top).last().map(|c| t.node(c).role);
    let split = matches!(cx.kind(top), Kind::If | Kind::Switch | Kind::Try) && matches!((arm(a), arm(b)), (Some(Role::Then), Some(Role::Else)) | (Some(Role::Case), Some(Role::Case)));
    // `if x: return walk(c)` then `return walk(c)`: only one of them runs.
    let mut last = a;
    let leaves = cx.kind(top) == Kind::Block
        && cx.above(a).take_while(|p| *p != top).any(|p| {
            // The block it is in may leave further down.
            let after = cx.kind(p) == Kind::Block && t.children(p).any(|s| s > last && matches!(cx.kind(s), Kind::Return | Kind::Continue | Kind::Break | Kind::Throw));
            last = p;
            after || cx.kind(p) == Kind::Return
        });
    !split && !leaves
}

/// Does `f` give back a value, as `gives` counts it?
fn returns_value(cx: &Cx, f: NodeId) -> bool {
    let t = cx.t;
    let Some(body) = t.child(f, Role::Body) else { return false };
    let values: Vec<NodeId> = if cx.kind(body) != Kind::Block {
        vec![body]
    } else {
        t.subtree(body).filter(|n| cx.kind(*n) == Kind::Return && cx.above(*n).find(|a| cx.kind(*a) == Kind::Function) == Some(f)).filter_map(|n| t.child(n, Role::Value)).collect()
    };
    values.iter().any(|v| !matches!(cx.text(cx.bare(*v)).trim(), "null" | "undefined" | "None" | "nil" | "()" | "unit" | "Unit"))
}

/// Do the calls `a` and `b`, written the same, give the same bindings?
/// Same text is not enough: `child` of two loops over two things differs,
/// and a name written between the two calls differs. The binding itself
/// must be the same: same definitions, nothing written between them.
fn same_binding(cx: &Cx, a: NodeId, b: NodeId) -> bool {
    let t = cx.t;
    let (Some(ca), Some(cb)) = (cx.called(a), cx.called(b)) else { return false };
    if ca.args.len() != cb.args.len() {
        return false;
    }
    let uses = |arg: NodeId| -> Vec<NodeId> {
        t.subtree(arg).filter(|n| cx.kind(*n) == Kind::Name && !matches!(t.node(*n).role, Role::Target | Role::Param | Role::Callee | Role::Pattern | Role::Type | Role::Base | Role::Decorator)).collect()
    };
    for (x, y) in ca.args.iter().zip(&cb.args) {
        if cx.text(*x) != cx.text(*y) {
            return false;
        }
        for n in uses(*x) {
            let Some(p) = cx.place(n) else { continue };
            let Some(m) = uses(*y).into_iter().find(|m| cx.place(*m).as_ref() == Some(&p)) else { return false };
            // The definition in force at a use: the last one before it.
            // Every definition in the function would make the two loops
            // over two things one binding.
            let defs = |id: NodeId| -> Vec<NodeId> { cx.defs(id).iter().map(|d| d.node).filter(|d| *d <= id).max().into_iter().collect() };
            let (dx, dy) = (defs(n), defs(m));
            if dx != dy {
                return false;
            }
            if a < b && cx.changes(&p, &(a..b), false).iter().any(|n| !dx.contains(n)) {
                return false;
            }
        }
    }
    true
}

/// `(self, a, { b, c })` is `a` at 0, `b` and `c` at 1.
fn takes(cx: &Cx, f: NodeId) -> Vec<Takes> {
    let t = cx.t;
    let own = |p: &NodeId| matches!(t.name(*p), "self" | "cls" | "this");
    t.with_role(f, Role::Param).filter(|p| !own(p)).enumerate().flat_map(|(i, p)| {
        let at = if t.node(p).is(flag::VARIADIC) { super::flow::REST } else { i };
        let one = |name: &str, key: &str| Takes { at, name: name.to_owned(), key: key.to_owned() };
        // `func open(at url: URL)` is called with `at:`.
        if let Some(label) = t.child(p, Role::Key).filter(|_| t.lang == Lang::Swift) {
            return vec![one(t.name(p), t.name(label))];
        }
        let parts: Vec<Takes> = t.with_role(p, Role::Pattern).flat_map(|x| {
            let entries: Vec<NodeId> = t.children(x).filter(|e| cx.kind(*e) == Kind::Entry).collect();
            if entries.is_empty() {
                return cx.names_in(x).iter().map(|n| one(n, n)).collect();
            }
            entries.into_iter().filter_map(|e| Some(one(cx.names_in(t.child(e, Role::Value)?).first()?, t.name(e)))).collect::<Vec<_>>()
        }).collect();
        if parts.is_empty() { vec![one(t.name(p), t.name(p))] } else { parts }
    }).collect()
}

/// `function read({ list = listEntries }) { … list() }`: what is called when
/// nobody gives another, also from a function inside.
fn stands(cx: &Cx, id: NodeId, name: &str) -> Option<String> {
    let t = cx.t;
    let f = cx.above(id).filter(|a| cx.kind(*a) == Kind::Function).find(|f| takes(cx, *f).iter().any(|p| p.name == name))?;
    t.with_role(f, Role::Param).find_map(|p| t.subtree(p).find_map(|n| {
        let own = cx.kind(n) == Kind::Assign && t.node(n).op == Op::Nullish && t.child(n, Role::Target).is_some_and(|x| t.name(x) == name);
        let value = if own { t.child(n, Role::Value) } else if n == p && t.name(p) == name { t.child(p, Role::Default) } else { None };
        value.filter(|v| cx.kind(*v) == Kind::Name).map(|v| t.name(v).to_owned())
    }))
}

/// The call that is handed `id`, directly or by name.
fn into(cx: &Cx, id: NodeId) -> Option<Into> {
    let t = cx.t;
    let (mut at, mut up) = (id, *cx.up.get(id as usize)?);
    // Through a choice between two values, as in `passed`.
    while up != sci_uast::NONE && (cx.kind(up) == Kind::If && matches!(t.node(at).role, Role::Then | Role::Else) || cx.kind(up) == Kind::Binary && (t.node(at).role == Role::Right && matches!(t.node(up).op, Op::And | Op::Or | Op::Nullish) || t.node(at).role == Role::Left && matches!(t.node(up).op, Op::Or | Op::Nullish))) {
        at = up;
        up = *cx.up.get(up as usize)?;
    }
    let mut key = None;
    if up != sci_uast::NONE && matches!(cx.kind(up), Kind::NamedArg | Kind::Entry) {
        key = Some(t.name(up).to_owned());
        let named = cx.kind(up) == Kind::NamedArg;
        (at, up) = (up, cx.up[up as usize]);
        if !named && up != sci_uast::NONE && cx.kind(up) == Kind::Map {
            (at, up) = (up, cx.up[up as usize]);
        }
    }
    let c = cx.called(if up == sci_uast::NONE { return None } else { up })?;
    Some(Into { call: up, at: c.args.iter().position(|a| *a == at)?, key, only: false })
}

/// `inFlight = null` when it is done: one at a time, not kept for the next.
fn cleared(cx: &Cx, f: NodeId, place: &str) -> bool {
    let t = cx.t;
    t.subtree(f).any(|n| cx.kind(n) == Kind::Assign && t.child(n, Role::Target).and_then(|x| cx.place(x)).is_some_and(|p| p == place) && t.child(n, Role::Value).is_some_and(|v| matches!(cx.text(v), "null" | "undefined" | "None" | "nil" | "false" | "False")))
}

/// `_initialized = false` in any function of the file: what stands behind that flag may run again.
fn put_back(cx: &Cx, place: &str) -> bool {
    let t = cx.t;
    t.subtree(0).any(|n| {
        cx.kind(n) == Kind::Assign
            && t.child(n, Role::Value).is_some_and(|v| matches!(cx.text(v), "false" | "False"))
            && t.child(n, Role::Target).and_then(|x| cx.place(x)).is_some_and(|p| p == place)
            && cx.above(n).any(|a| cx.kind(a) == Kind::Function)
    })
}

/// `fn active(): self { return $this->where(…); }`
fn step(cx: &Cx, f: NodeId) -> bool {
    let t = cx.t;
    let Some(body) = t.child(f, Role::Body) else { return false };
    let (from, to) = (t.node(f).start as usize, t.node(body).start as usize);
    let head = cx.src.get(from..to).unwrap_or("").trim_end().trim_end_matches(['{', ':']).trim_end();
    let said = [": self", ": static", ": this", ": Builder", "-> Self", ": Self"].iter().any(|w| head.ends_with(w));
    said || t.subtree(body).filter(|n| cx.kind(*n) == Kind::Return).filter_map(|n| t.child(n, Role::Value)).any(|v| matches!(cx.text(v), "this" | "$this" | "self" | "*this"))
}

/// `jobs.push(job)`, `[...jobs, job]`, `{ ...jobs, [id]: job }`, `jobs[id] = job`.
fn adds(cx: &Cx, f: NodeId) -> bool {
    let t = cx.t;
    t.subtree(f).any(|n| match cx.kind(n) {
        Kind::Call => cx.called(n).is_some_and(|c| c.recv.is_some() && matches!(c.name, "push" | "unshift" | "append" | "insert" | "concat" | "splice" | "extend" | "appendleft")),
        Kind::List => t.children(n).count() > 1 && t.children(n).any(|x| cx.kind(x) == Kind::Spread),
        Kind::Map => t.children(n).any(|x| cx.kind(x) == Kind::Spread) && cx.text(n).contains("]:"),
        Kind::Assign => t.child(n, Role::Target).is_some_and(|x| cx.kind(x) == Kind::Index && t.child(x, Role::Index).is_some_and(|k| !cx.text(k).starts_with(['"', '\'']))),
        _ => false,
    })
}

/// `x is None`: the name, and whether the test holds when it is missing.
fn asks_missing(cond: &str) -> Option<(&str, bool)> {
    let c = cond.trim().trim_start_matches('(').trim_end_matches(')').trim();
    let plain = |s: &'_ str| !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$');
    for (end, missing) in [(" is None", true), (" is not None", false), (" === undefined", true), (" !== undefined", false), (" === null", true), (" !== null", false), (" == null", true), (" != null", false), (" == nil", true), (" != nil", false), (".nil?", true)] {
        if let Some(n) = c.strip_suffix(end).filter(|n| plain(n)) {
            return Some((n, missing));
        }
    }
    match c.strip_prefix("not ").or_else(|| c.strip_prefix('!')) {
        Some(n) => plain(n).then_some((n, true)),
        None => plain(c).then_some((c, false)),
    }
}

/// The root place `cond` tests, and whether the test holds when it is missing.
fn guard_place(cx: &Cx, cond: NodeId) -> Option<(String, bool)> {
    let t = cx.t;
    let cond = cx.bare(cond);
    let root = |id: NodeId| cx.place(id).map(|p| p.split('.').next().unwrap_or(&p).to_owned());
    match cx.kind(cond) {
        Kind::Name | Kind::Member => root(cond).map(|p| (p, false)),
        Kind::Unary if t.node(cond).op == Op::Not => t.child(cond, Role::Value).and_then(|v| guard_place(cx, v)).map(|(p, m)| (p, !m)),
        Kind::Binary => {
            let (l, r) = (t.child(cond, Role::Left)?, t.child(cond, Role::Right)?);
            let zero = |id: NodeId| cx.text(cx.bare(id)).trim_matches(['"', '\'']) == "0";
            let nada = |id: NodeId| matches!(cx.text(cx.bare(id)).trim_matches(['"', '\'', '`']), "null" | "undefined" | "None" | "nil");
            match t.node(cond).op {
                Op::Gt | Op::Ge if zero(r) => root(l).map(|p| (p, false)),
                Op::Lt | Op::Le if zero(l) => root(r).map(|p| (p, false)),
                Op::Eq | Op::Is if nada(r) => root(l).map(|p| (p, true)),
                Op::Eq | Op::Is if nada(l) => root(r).map(|p| (p, true)),
                Op::Ne | Op::IsNot if nada(r) => root(l).map(|p| (p, false)),
                Op::Ne | Op::IsNot if nada(l) => root(r).map(|p| (p, false)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// A call that ends the run: `exit(1)`, `panic!(…)`.
fn exit_call(cx: &Cx, id: NodeId) -> bool {
    cx.called(id).is_some_and(|c| matches!(c.name, "exit" | "_exit" | "abort" | "panic" | "panic!" | "Exit" | "fatal" | "Fatal" | "die" | "Die"))
}

/// A statement that leaves what holds it, or ends the run.
fn leaves_stmt(cx: &Cx, s: NodeId) -> bool {
    matches!(cx.kind(s), Kind::Return | Kind::Throw | Kind::Break) || exit_call(cx, s)
}

/// Does `id` stand right before a way out of the loop `until`, or inside one?
/// A `break` counts only for the loop it leaves, the first one above it.
fn terminal_before(cx: &Cx, id: NodeId, until: NodeId) -> bool {
    let t = cx.t;
    let (mut from, mut leaves, mut breaks) = (id, false, false);
    for a in cx.above(id) {
        if a == until {
            break;
        }
        match cx.kind(a) {
            // `xs.map(x => work(x))`: what a function returns does not leave the loop around it.
            Kind::Function => (leaves, breaks) = (false, false),
            Kind::Loop | Kind::Comp => breaks = false,
            Kind::Return | Kind::Throw => leaves = true,
            Kind::Block => {
                let after: Vec<NodeId> = t.children(a).skip_while(|c| *c != from).skip(1).collect();
                leaves |= after.iter().any(|s| matches!(cx.kind(*s), Kind::Return | Kind::Throw) || exit_call(cx, *s));
                breaks |= after.iter().any(|s| cx.kind(*s) == Kind::Break);
            }
            _ => leaves |= exit_call(cx, a),
        }
        from = a;
    }
    leaves || breaks && cx.kind(until) == Kind::Loop
}

/// Does this side end by leaving the function, behind its own test at most?
fn leaves(cx: &Cx, id: NodeId) -> bool {
    let last = if cx.kind(id) == Kind::Block { cx.t.children(id).last() } else { Some(id) };
    last.is_some_and(|s| ends_leaving(cx, s))
}

fn ends_leaving(cx: &Cx, id: NodeId) -> bool {
    let t = cx.t;
    match cx.kind(id) {
        Kind::Return | Kind::Throw | Kind::Break | Kind::Continue => true,
        Kind::Block => t.children(id).last().is_some_and(|s| ends_leaving(cx, s)),
        Kind::If => {
            let then = t.child(id, Role::Then).is_some_and(|s| ends_leaving(cx, s));
            let els = t.child(id, Role::Else).map_or(true, |s| ends_leaving(cx, s));
            then && els
        }
        _ => false,
    }
}

/// Is `id` what its function gives back: `() => live`, `return live`? Who
/// asks for it calls its methods: `deps().row(id)`.
fn given_back(cx: &Cx, id: NodeId) -> bool {
    let up = cx.up.get(id as usize).copied().unwrap_or(sci_uast::NONE);
    up != sci_uast::NONE && (cx.kind(up) == Kind::Return || cx.kind(up) == Kind::Function && cx.t.node(id).role == Role::Body)
}

/// Is `id` picked out of a collection and called: `TOOLS[name]()`,
/// `TOOLS.get(name)()`?
fn called_thru(cx: &Cx, id: NodeId) -> bool {
    let t = cx.t;
    let mut from = id;
    for p in cx.above(id) {
        match cx.kind(p) {
            Kind::Index | Kind::Member => {
                if t.node(from).role == Role::Object {
                    from = p;
                } else {
                    break;
                }
            }
            Kind::Call => {
                if t.node(from).role != Role::Callee {
                    break;
                }
                if cx.kind(from) == Kind::Member {
                    // `TOOLS.get(name)`: picked, not yet run.
                    let up = cx.up.get(p as usize).copied().unwrap_or(sci_uast::NONE);
                    return up != sci_uast::NONE && cx.kind(up) == Kind::Call && t.node(p).role == Role::Callee;
                }
                return true;
            }
            _ => break,
        }
    }
    false
}

/// The name at the root of what `call` calls through: `TOOLS` of
/// `TOOLS[name]()`, through a `get` call of its own.
fn subscript_root(cx: &Cx, call: NodeId) -> Option<String> {
    let t = cx.t;
    let mut n = cx.bare(t.child(call, Role::Callee)?);
    loop {
        match cx.kind(n) {
            Kind::Index | Kind::Member => n = cx.bare(t.child(n, Role::Object)?),
            Kind::Call => n = cx.bare(t.child(n, Role::Callee)?),
            Kind::Name => return Some(t.name(n).to_owned()),
            _ => return None,
        }
    }
}

/// A lambda goes by the variable or the key that holds it.
fn given_name(cx: &Cx, f: NodeId) -> String {
    let up = cx.up[f as usize];
    match cx.kind(up) {
        Kind::Let | Kind::Assign => cx.t.child(up, Role::Target).map(|x| cx.t.name(x).to_owned()).unwrap_or_default(),
        Kind::Entry => cx.t.name(up).to_owned(),
        // `const f = useCallback(() => …)`, `memo(() => …)`
        Kind::Call if cx.t.node(f).role == Role::Arg => {
            let over = cx.up[up as usize];
            let wraps = cx.called(up).is_some_and(|c| matches!(c.name, "useCallback" | "memo" | "forwardRef" | "observer" | "debounce" | "throttle" | "asyncHandler" | "catchAsync"));
            if wraps && matches!(cx.kind(over), Kind::Let | Kind::Assign) { cx.t.child(over, Role::Target).map(|x| cx.t.name(x).to_owned()).unwrap_or_default() } else { String::new() }
        }
        _ => String::new(),
    }
}

fn holds_text(cx: &Cx, s: NodeId) -> bool {
    cx.t.child(s, Role::Value).and_then(|v| text::of(cx, v)).is_some_and(|x| sql::looks(&x))
}

/// `MAX_ROWS`, `Settings`, `None`: a name that keeps its value.
pub fn constant_name(n: &str) -> bool {
    n.chars().next().is_some_and(|c| c.is_uppercase() || c == '_' && n.chars().any(|c| c.is_uppercase())) && !n.chars().any(|c| c.is_lowercase()) || matches!(n, "None" | "True" | "False" | "null" | "undefined" | "nil" | "true" | "false")
}

/// Does this test ask whether something was already computed, and does the
/// statement then put it there?
fn remembers(cx: &Cx, cond: NodeId, at: NodeId) -> bool {
    let t = cx.t;
    let mut places: Vec<String> = t.subtree(cond).filter_map(|n| cx.place(n)).collect();
    for n in t.subtree(cond).filter(|n| cx.kind(*n) == Kind::Index) {
        places.extend(t.child(n, Role::Object).and_then(|o| cx.place(o)));
    }
    let home = cx.home(at);
    places.retain(|p| !cleared(cx, home, p) && !put_back(cx, p));
    let sets = |n: NodeId| {
        matches!(cx.kind(n), Kind::Assign | Kind::Let)
            && t.with_role(n, Role::Target).any(|x| {
                let base = if cx.kind(x) == Kind::Index { t.child(x, Role::Object).unwrap_or(x) } else { x };
                cx.place(base).is_some_and(|p| places.contains(&p) && lasts(cx, base, &p))
            })
    };
    t.subtree(at).any(sets)
}

/// Is this place still there when the function is done?
fn lasts(cx: &Cx, id: NodeId, p: &str) -> bool {
    if p.contains('.') {
        return true;
    }
    let home = cx.home(id);
    let scoped = cx.t.subtree(home).any(|n| cx.kind(n) == Kind::ScopeDecl && cx.names_in(n).iter().any(|x| x == p));
    let vars = cx.vars(home);
    let declared = vars.get(p).is_some_and(|v| v.defs.iter().any(|d| d.how == How::Param || cx.kind(d.node) == Kind::Let || cx.t.lang == Lang::Python && !scoped && cx.kind(cx.up[id as usize]) != Kind::Index));
    home != 0 && (scoped || !declared && (cx.vars(0).contains_key(p) || enclosing(cx, home, p)))
}

/// `p` is declared by a function around `home`: it outlives each call of `home`.
fn enclosing(cx: &Cx, home: NodeId, p: &str) -> bool {
    cx.above(home).filter(|a| cx.kind(*a) == Kind::Function).any(|f| {
        cx.vars(f).get(p).is_some_and(|v| {
            v.defs.iter().any(|d| cx.home(d.node) == f && (d.how == How::Param || cx.kind(d.node) == Kind::Let))
        })
    })
}

/// A function whose answer is kept from one call to the next: whether the
/// key depends on none of its parameters, and whether it is let go when
/// its age is over.
fn kept(cx: &Cx, f: NodeId) -> (bool, bool, bool) {
    let t = cx.t;
    let params: Vec<String> = t.with_role(f, Role::Param).map(|p| t.name(p).to_owned()).filter(|p| !matches!(p.as_str(), "self" | "cls" | "this")).collect();
    let word = |s: &str| matches!(s.rsplit(['.', '@']).next().unwrap_or(s), "lru_cache" | "cache" | "cached" | "cached_property" | "memoize" | "memoized" | "ttl_cache" | "alru_cache" | "cache_data" | "cache_resource" | "memo" | "memoise" | "cache_page" | "singleton");
    if t.with_role(f, Role::Decorator).any(|d| word(t.name(d)) || cx.text(d).contains("cache(") || cx.text(d).contains("cached(")) {
        return (true, params.is_empty(), false);
    }
    // `if (this.x) return this.x`, `if key in _CACHE: return …`, with the place set below.
    if starts::remembers(t.name(f)) {
        return (true, params.is_empty(), false);
    }
    // `X.get_or_init(|| …)`: one key, made once.
    if t.subtree(f).any(|n| cx.above(n).find(|a| cx.kind(*a) == Kind::Function) == Some(f) && cx.called(n).is_some_and(|c| matches!(c.name, "get_or_init" | "getOrInit"))) {
        return (true, true, false);
    }
    let Some(body) = t.child(f, Role::Body) else { return (false, false, false) };
    for s in top_ifs(cx, body) {
        let (Some(c), Some(then)) = (t.child(s, Role::Cond), t.child(s, Role::Then)) else { continue };
        let places: Vec<String> = t.subtree(c).chain(t.subtree(then)).filter_map(|n| cx.place(n)).filter(|p| !cleared(cx, f, p) && !put_back(cx, p)).collect();
        // The answer leaves in the test, or the place itself is returned after it.
        let early = t.subtree(then).any(|n| cx.kind(n) == Kind::Return);
        let after = t.subtree(f).any(|n| cx.kind(n) == Kind::Return && n > s && cx.home(n) == f && t.child(n, Role::Value).and_then(|v| cx.place(cx.bare(v))).is_some_and(|p| places.contains(&p)));
        if !early && !after {
            continue;
        }
        let set = t.subtree(f).any(|n| {
            matches!(cx.kind(n), Kind::Assign | Kind::Let) && t.with_role(n, Role::Target).any(|x| {
                let base = if cx.kind(x) == Kind::Index { t.child(x, Role::Object).unwrap_or(x) } else { x };
                cx.place(base).is_some_and(|p| places.contains(&p) && lasts(cx, base, &p))
            })
        });
        if set {
            let aged = aged_cache(cx, c);
            let mut names = cx.names_in(c);
            names.extend(cx.names_in(then));
            names.extend(t.subtree(f).filter(|n| matches!(cx.kind(*n), Kind::Assign | Kind::Let)).flat_map(|n| t.with_role(n, Role::Target)).filter(|x| cx.kind(cx.bare(*x)) == Kind::Index).filter_map(|x| t.child(x, Role::Index)).flat_map(|x| cx.names_in(x)));
            return (true, !aged && !names.iter().any(|n| params.contains(n)), aged);
        }
    }
    (false, false, false)
}

/// Is `id` a fixed number: a literal, or a name set only to one.
fn const_int(cx: &Cx, id: NodeId) -> bool {
    const_int_in(cx, id, 0)
}

fn const_int_in(cx: &Cx, id: NodeId, depth: u32) -> bool {
    if depth > 4 {
        return false;
    }
    let id = cx.bare(id);
    let t = cx.t;
    if cx.kind(id) == Kind::Literal && t.node(id).op == Op::Int {
        return cx.text(id).replace('_', "").parse::<u64>().is_ok();
    }
    if !matches!(cx.kind(id), Kind::Name | Kind::Member) {
        return false;
    }
    let sets: Vec<_> = cx.defs(id).into_iter().filter(|d| d.how == How::Set).collect();
    !sets.is_empty() && sets.iter().all(|d| d.value.is_some_and(|v| const_int_in(cx, v, depth + 1)))
}

/// `arr.splice(MAX)`, `arr.splice(0, arr.length - MAX)`: the rest is cut.
fn splice_cut(cx: &Cx, c: &Called) -> bool {
    match &c.args[..] {
        [a] => const_int(cx, *a),
        [a, b] => {
            let b = cx.bare(*b);
            cx.text(cx.bare(*a)).trim() == "0" && cx.kind(b) == Kind::Binary && cx.t.node(b).op == Op::Sub
        }
        _ => false,
    }
}

/// A value cut to a fixed number where it stands: `xs.slice(0, MAX)`,
/// `xs[:MAX]`, a `deque` made with a `maxlen`.
fn direct_cut(cx: &Cx, v: NodeId) -> bool {
    if size::slice_to(cx, v).is_some() || cx.kind(v) == Kind::Index && size::cut_at(cx, v).is_some() {
        return true;
    }
    let Some(c) = cx.called(v) else { return false };
    c.name == "deque" && c.args.iter().any(|a| cx.kind(*a) == Kind::NamedArg && cx.t.name(*a) == "maxlen" && cx.t.child(*a, Role::Value).is_some_and(|x| const_int(cx, x)))
}

/// Is `place` cut to a fixed number in this function, before the write at
/// `write`: `arr.length = MAX`, `arr.truncate(MAX)`, `del arr[MAX:]`.
fn cut_before(cx: &Cx, write: NodeId, place: &str, depth: u32) -> bool {
    if depth > 5 {
        return false;
    }
    let t = cx.t;
    let home = cx.home(write);
    t.subtree(home).any(|n| {
        if n >= write || cx.home(n) != home {
            return false;
        }
        match cx.kind(n) {
            Kind::Assign => {
                let (Some(target), Some(value)) = (t.child(n, Role::Target), t.child(n, Role::Value)) else { return false };
                if cx.kind(target) == Kind::Member && matches!(t.name(target), "length" | "Length") {
                    return t.child(target, Role::Object).and_then(|o| cx.place(o)).is_some_and(|p| p == place) && const_int(cx, value);
                }
                cx.kind(target) == Kind::Index && t.child(target, Role::Object).and_then(|o| cx.place(cx.bare(o))).is_some_and(|p| p == place) && cut_value(cx, value, write, depth + 1)
            }
            Kind::Call => {
                let Some(c) = cx.called(n) else { return false };
                let Some(r) = c.recv else { return false };
                cx.place(cx.bare(r)).is_some_and(|p| p == place) && (matches!(c.name, "truncate" | "resize") && c.args.first().is_some_and(|a| const_int(cx, *a)) || c.name == "splice" && splice_cut(cx, &c))
            }
            Kind::Delete => t.subtree(n).any(|m| cx.kind(m) == Kind::Index && size::cut_at(cx, m).is_some() && t.child(m, Role::Object).and_then(|o| cx.place(cx.bare(o))).is_some_and(|p| p == place)),
            _ => false,
        }
    })
}

/// Is the value `v` cut to a fixed number, or held in a name that is?
fn cut_value(cx: &Cx, v: NodeId, write: NodeId, depth: u32) -> bool {
    if depth > 5 {
        return false;
    }
    let v = cx.bare(v);
    if direct_cut(cx, v) {
        return true;
    }
    match cx.kind(v) {
        Kind::Call => {
            let Some(c) = cx.called(v) else { return false };
            c.args.iter().any(|a| cut_value(cx, *a, write, depth + 1)) || c.recv.is_some_and(|r| cut_value(cx, r, write, depth + 1))
        }
        Kind::Name | Kind::Member | Kind::This => {
            let Some(p) = cx.place(v) else { return false };
            if cut_before(cx, write, &p, depth + 1) {
                return true;
            }
            let home = cx.home(v);
            let mut latest: Option<(NodeId, NodeId)> = None;
            for d in cx.defs(v) {
                if d.how != How::Set || cx.home(d.node) != home {
                    continue;
                }
                let Some(val) = d.value else { continue };
                if latest.is_none_or(|(at, _)| d.node > at) {
                    latest = Some((d.node, val));
                }
            }
            latest.is_some_and(|(at, val)| at < v && cut_value(cx, val, write, depth + 1))
        }
        Kind::Spread => cx.t.children(v).any(|ch| cut_value(cx, ch, write, depth + 1)),
        Kind::List | Kind::Tuple | Kind::Set => cx.t.children(v).any(|ch| cx.kind(ch) == Kind::Spread && cut_value(cx, ch, write, depth + 1)),
        Kind::Index => cx.t.child(v, Role::Object).and_then(|o| cx.place(cx.bare(o))).is_some_and(|p| cut_before(cx, write, &p, depth + 1)),
        _ => false,
    }
}

/// Is the whole value written at `id` cut to a fixed number before it?
fn written_cut(cx: &Cx, id: NodeId, work: Work) -> bool {
    let Some(c) = cx.called(id) else { return false };
    let place = work::place(cx, &c, work);
    c.args.iter().filter(|a| place.is_none_or(|p| **a != p)).any(|a| cut_value(cx, *a, id, 0))
}

/// The first tests of `body`, through a lock or a try around them all:
/// `with lock: if cache is None: …` in Python, a block in braces elsewhere.
fn top_ifs(cx: &Cx, body: NodeId) -> Vec<NodeId> {
    let t = cx.t;
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = if cx.kind(body) == Kind::Block { t.children(body).collect() } else { vec![body] };
    let mut i = 0;
    while i < stack.len() && out.len() < 8 {
        let s = stack[i];
        i += 1;
        let inner: Vec<NodeId> = match cx.kind(s) {
            Kind::If => {
                out.push(s);
                continue;
            }
            Kind::With | Kind::Try => t.child(s, Role::Body).map_or_else(Vec::new, |b| if cx.kind(b) == Kind::Block { t.children(b).collect() } else { vec![b] }),
            Kind::Block => t.children(s).collect(),
            _ => continue,
        };
        stack.splice(i..i, inner).for_each(drop);
    }
    out
}

/// Does `cond` compare a span of time, as a cache let go by age does:
/// `now - at > TTL`, `elapsed >= MAX_AGE`.
fn aged_cache(cx: &Cx, cond: NodeId) -> bool {
    let t = cx.t;
    let cond = cx.bare(cond);
    if cx.kind(cond) != Kind::Binary || !matches!(t.node(cond).op, Op::Lt | Op::Le | Op::Gt | Op::Ge | Op::Eq | Op::Ne | Op::Is | Op::IsNot) {
        return false;
    }
    let (Some(l), Some(r)) = (t.child(cond, Role::Left), t.child(cond, Role::Right)) else { return false };
    starts::times(cx, l) || starts::times(cx, r)
}

/// `cond` is the name of what a loop gives, or a part of it: `status.id`.
fn is_bound(cx: &Cx, cond: NodeId, bound: &[String]) -> Option<String> {
    let t = cx.t;
    let id = cx.bare(cond);
    let name = match cx.kind(id) {
        Kind::Name => t.name(id).to_owned(),
        Kind::Member => {
            let o = cx.bare(t.child(id, Role::Object)?);
            (cx.kind(o) == Kind::Name).then(|| t.name(o).to_owned())?
        }
        _ => return None,
    };
    bound.contains(&name).then_some(name)
}

/// `cond` lets one value of the loop through: `name == "rates"` when it must hold (`same`), `name != "rates"`
/// when it must not. A test such as `row.active` lets most turns through, and says nothing.
fn picks(cx: &Cx, cond: NodeId, bound: &[String], same: bool) -> Option<String> {
    let t = cx.t;
    let id = cx.bare(cond);
    let (Some(l), Some(r)) = (t.child(id, Role::Left), t.child(id, Role::Right)) else { return None };
    let fixed = |x: NodeId| cx.kind(cx.bare(x)) == Kind::Literal;
    match (t.node(id).op, same) {
        (Op::Eq | Op::Is, true) | (Op::Ne | Op::IsNot, false) => is_bound(cx, l, bound).filter(|_| fixed(r)).or_else(|| is_bound(cx, r, bound).filter(|_| fixed(l))),
        (Op::And, true) | (Op::Or, false) => picks(cx, l, bound, same).or_else(|| picks(cx, r, bound, same)),
        _ => None,
    }
}

/// Does `f` do its work at most once? Its first statement, behind a lock or
/// not, leaves at once when a flag it sets is already there, or holds the
/// work while it is not. Or every caller here asks only while the flag is
/// not there. A flag put back to false outside a constructor or a close
/// undoes it: then it may be done again.
fn once_only(cx: &Cx, f: NodeId) -> bool {
    let t = cx.t;
    let mut places: Vec<String> = t.subtree(f).filter_map(|n| put(cx, n, true)).collect();
    places.sort();
    places.dedup();
    let live = |p: &str| !reset(cx, p);
    if let Some(s) = top(cx, f).first().filter(|s| cx.kind(**s) == Kind::If) {
        let here = |n: NodeId| cx.above(n).find(|a| cx.kind(*a) == Kind::Function) == Some(f);
        if let (Some(cond), Some(then)) = (t.child(*s, Role::Cond), t.child(*s, Role::Then)) {
            if let Some((p, missing)) = flag(cx, cond) {
                if (places.contains(&p) || t.subtree(then).any(|n| field_put(cx, n).is_some_and(|x| x == p))) && live(&p) {
                    let leaves = t.subtree(then).any(|n| matches!(cx.kind(n), Kind::Return | Kind::Throw) && here(n));
                    let sets = t.subtree(then).any(|n| put(cx, n, true).is_some_and(|x| x == p) || field_put(cx, n).is_some_and(|x| x == p));
                    if !missing && leaves || missing && sets {
                        return true;
                    }
                }
            }
        }
    }
    let name = t.name(f);
    if name.is_empty() {
        return false;
    }
    // A field with a value of its own says so only when each way sets it.
    let mut fields: Vec<String> = t.subtree(f).filter_map(|n| put_to(cx, n)).filter(|p| p.contains('.')).collect();
    fields.sort();
    fields.dedup();
    places.extend(fields.iter().filter(|p| sets_all(cx, f, p)).map(|p| last(p)));
    let calls: Vec<NodeId> = cx.calls_of(name).into_iter().filter(|c| cx.home(*c) != f).collect();
    !calls.is_empty() && places.iter().filter(|p| live(p)).any(|p| calls.iter().all(|c| asked(cx, *c, p)))
}

/// The first statements of `f`, through a lock or a try around them all.
fn top(cx: &Cx, f: NodeId) -> Vec<NodeId> {
    let t = cx.t;
    let Some(mut at) = t.child(f, Role::Body) else { return Vec::new() };
    loop {
        if cx.kind(at) == Kind::Block {
            return t.children(at).collect();
        }
        if matches!(cx.kind(at), Kind::With | Kind::Try) {
            match t.child(at, Role::Body) {
                Some(b) => {
                    at = b;
                    continue;
                }
                None => return Vec::new(),
            }
        }
        return vec![at];
    }
}

/// The place `cond` asks after, and whether it holds when the place is not
/// set yet: `done`, `!done`, `done == false`, `cache == null`.
fn flag(cx: &Cx, cond: NodeId) -> Option<(String, bool)> {
    let t = cx.t;
    let cond = cx.bare(cond);
    if cx.kind(cond) == Kind::Unary && t.node(cond).op == Op::Not {
        return t.child(cond, Role::Value).and_then(|v| cx.place(v)).map(|p| (last(&p), true));
    }
    if cx.kind(cond) == Kind::Binary && matches!(t.node(cond).op, Op::Eq | Op::Ne | Op::Is | Op::IsNot) {
        let (l, r) = (t.child(cond, Role::Left)?, t.child(cond, Role::Right)?);
        for (side, other) in [(l, r), (r, l)] {
            let Some(p) = cx.place(side) else { continue };
            let set_value = match cx.text(cx.bare(other)) {
                "true" | "True" | "1" => Some(true),
                "false" | "False" | "0" | "null" | "None" | "nil" | "undefined" => Some(false),
                _ => None,
            };
            if let Some(set_value) = set_value {
                let missing = matches!(t.node(cond).op, Op::Eq | Op::Is) ^ set_value;
                return Some((last(&p), missing));
            }
        }
        return None;
    }
    cx.place(cond).map(|p| (last(&p), false))
}

/// The last part of a place: `_done` of `this._done`.
fn last(p: &str) -> String {
    p.rsplit('.').next().unwrap_or(p).to_owned()
}

/// The place `n` puts a value that says it is set (`set`) or not, when it
/// puts a plain one: `true` or `false`.
fn put(cx: &Cx, n: NodeId, set: bool) -> Option<String> {
    let t = cx.t;
    if !matches!(cx.kind(n), Kind::Assign | Kind::Let) {
        return None;
    }
    let value = cx.text(cx.bare(t.child(n, Role::Value)?));
    let plain = match value {
        "true" | "True" | "1" => Some(true),
        "false" | "False" | "0" | "null" | "None" | "nil" | "undefined" => Some(false),
        _ => None,
    };
    (plain == Some(set)).then(|| t.child(n, Role::Target).and_then(|x| cx.place(x)).map(|p| last(&p))).flatten()
}

/// Is `place` put back to not-set anywhere here, outside a constructor, a
/// close, and the place's own declaration?
fn reset(cx: &Cx, place: &str) -> bool {
    let t = cx.t;
    t.subtree(0).any(|n| {
        if put(cx, n, false).as_deref() != Some(place) {
            return false;
        }
        let home = cx.home(n);
        let name = t.name(home).to_ascii_lowercase();
        home != 0 && !t.node(home).is(flag::CONSTRUCTOR) && !name.contains("dispose") && !name.contains("close")
    })
}

/// The place `n` puts a value that is not plainly not-set to.
fn put_to(cx: &Cx, n: NodeId) -> Option<String> {
    let t = cx.t;
    if !matches!(cx.kind(n), Kind::Assign | Kind::Let) {
        return None;
    }
    let value = t.child(n, Role::Value)?;
    if matches!(cx.text(cx.bare(value)), "false" | "False" | "0" | "null" | "None" | "nil" | "undefined" | "\"\"" | "''") {
        return None;
    }
    t.child(n, Role::Target).and_then(|x| cx.place(x))
}

/// The last part of a field place `n` puts to such a value: `grow` of `el.grow = k`.
fn field_put(cx: &Cx, n: NodeId) -> Option<String> {
    put_to(cx, n).and_then(|p| p.contains('.').then(|| last(&p)))
}

/// The place `cond` asks after, whole: `el.grow` of `!el.grow`.
fn flag_place(cx: &Cx, cond: NodeId) -> Option<String> {
    let t = cx.t;
    let cond = cx.bare(cond);
    if cx.kind(cond) == Kind::Unary && t.node(cond).op == Op::Not {
        return t.child(cond, Role::Value).and_then(|v| cx.place(v));
    }
    if cx.kind(cond) == Kind::Binary && matches!(t.node(cond).op, Op::Eq | Op::Ne | Op::Is | Op::IsNot) {
        let (l, r) = (t.child(cond, Role::Left)?, t.child(cond, Role::Right)?);
        for (side, other) in [(l, r), (r, l)] {
            if matches!(cx.text(cx.bare(other)), "true" | "True" | "1" | "false" | "False" | "0" | "null" | "None" | "nil" | "undefined") {
                return cx.place(side);
            }
        }
        return None;
    }
    cx.place(cond)
}

/// Does `f` put `place` on each way to its end? The putting is a statement
/// of its own, before any way out of `f`.
fn sets_all(cx: &Cx, f: NodeId, place: &str) -> bool {
    let t = cx.t;
    let Some(body) = t.child(f, Role::Body) else { return false };
    let stmts: Vec<NodeId> = if cx.kind(body) == Kind::Block { t.children(body).collect() } else { vec![body] };
    let here = |n: NodeId| cx.above(n).find(|a| cx.kind(*a) == Kind::Function) == Some(f);
    for s in stmts {
        if put_to(cx, s).is_some_and(|p| p == place) {
            return true;
        }
        if t.subtree(s).any(|n| matches!(cx.kind(n), Kind::Return | Kind::Throw) && here(n)) {
            return false;
        }
    }
    false
}

/// Does the way to what stands under `a` go through its asking for a flag
/// that is not set yet? `from` is the part of `a` on the way there, and the
/// flag is set by what it guards and never put back.
fn guarded(cx: &Cx, a: NodeId, from: NodeId) -> bool {
    let t = cx.t;
    let Some((p, missing)) = t.child(a, Role::Cond).and_then(|c| flag(cx, c)) else { return false };
    let role = t.node(from).role;
    if !(missing && role == Role::Then || !missing && role == Role::Else) {
        return false;
    }
    // Set by the work itself: there, or in a function of this file that it calls.
    let called: Vec<&str> = t.subtree(a).filter(|n| cx.kind(*n) == Kind::Call).filter_map(|n| t.child(n, Role::Callee)).map(|c| t.name(c).rsplit(['.', ':', '>']).next().unwrap_or("")).collect();
    let within = |n: NodeId| cx.above(n).any(|x| x == a) || Some(t.name(cx.home(n))).filter(|h| !h.is_empty()).is_some_and(|h| called.contains(&h));
    if t.subtree(0).any(|n| put(cx, n, true).is_some_and(|x| x == p) && within(n)) && !reset(cx, &p) {
        return true;
    }
    // A field of an object, put by the work itself or by the function called.
    let Some(place) = t.child(a, Role::Cond).and_then(|c| flag_place(cx, c)) else { return false };
    if !place.contains('.') || reset(cx, &p) {
        return false;
    }
    let home_of = |x: NodeId| cx.above(x).find(|p| cx.kind(*p) == Kind::Function);
    if t.subtree(a).any(|n| put_to(cx, n).is_some_and(|x| x == place) && home_of(n) == home_of(a)) {
        return true;
    }
    t.functions().filter(|f| called.contains(&t.name(*f))).any(|f| sets_all(cx, f, &place))
}

/// As `guarded`, for a whole call: an `if` above it in its own function.
fn asked(cx: &Cx, call: NodeId, place: &str) -> bool {
    let t = cx.t;
    let mut from = call;
    for a in cx.above(call) {
        if cx.kind(a) == Kind::Function {
            return false;
        }
        if cx.kind(a) == Kind::If && t.node(from).role != Role::Cond {
            if let Some((p, missing)) = t.child(a, Role::Cond).and_then(|c| flag(cx, c)) {
                let role = t.node(from).role;
                if p == place && (missing && role == Role::Then || !missing && role == Role::Else) {
                    return true;
                }
            }
        }
        from = a;
    }
    false
}
