//! The interpreter: one function, one world, one trace.
mod assignment;
mod calls;
mod evaluation;
mod invented;
mod iteration;
mod names;
mod operators;
mod statements;
pub(crate) mod swift;
mod traces;

use crate::library::{self, F};
use crate::rules::{self, Fail, Miss, Overflow, Rules, Truth};
use crate::text::{self, Piece};
use crate::types;
use crate::value::*;
use crate::world::{hash_str, kind, mix, Names, PathId, World, P};
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, Tree, NONE};
use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::rc::Rc;

/// One of the two functions, with what its file says around it.
pub struct Prog<'t> {
    pub tree: &'t Tree,
    pub rules: Rules,
    pub root: NodeId,
    syms: Vec<Name>,
    lits: HashMap<NodeId, V>,
    pieces: HashMap<NodeId, Rc<[Piece]>>,
    pub functions: HashMap<Name, NodeId>,
    consts: HashMap<Name, NodeId>,
    /// Local name -> (module, name in it).
    imports: HashMap<Name, (Rc<str>, Rc<str>)>,
    /// Module variables some function assigns: their first value proves nothing.
    shared: HashSet<Name>,
    pub(crate) methods: HashMap<Name, NodeId>,
    classes: HashMap<Name, NodeId>,
    /// Every definition of the file, for calls the types settle.
    pub(crate) defs: crate::dispatch::Defs,
    /// Blocks of Ruby and Kotlin: `return` in them leaves the method around.
    blocks: HashSet<NodeId>,
    /// Types this file imports or declares: its `Text` is not a string.
    own_types: HashSet<String>,
    locals: HashMap<NodeId, Rc<HashSet<Name>>>,
    generators: HashMap<NodeId, bool>,
    /// Names given to some nodes instead of those written.
    pub renamed: HashMap<NodeId, Name>,
}

impl<'t> Prog<'t> {
    pub fn new(tree: &'t Tree, root: NodeId, names: &mut Names) -> Self {
        let mut out = Prog {
            tree,
            rules: rules::of(tree.lang),
            root,
            syms: vec![NONE; tree.strings.len()],
            lits: HashMap::new(),
            pieces: HashMap::new(),
            functions: HashMap::new(),
            consts: HashMap::new(),
            imports: HashMap::new(),
            shared: HashSet::new(),
            methods: HashMap::new(),
            classes: HashMap::new(),
            defs: crate::dispatch::Defs::default(),
            blocks: HashSet::new(),
            own_types: HashSet::new(),
            locals: HashMap::new(),
            generators: HashMap::new(),
            renamed: HashMap::new(),
        };
        let mut twice = HashSet::new();
        for id in tree.tops() {
            let node = tree.node(id);
            match node.kind {
                Kind::Function => {
                    let name = out.sym(id, names);
                    out.functions.insert(name, id);
                }
                Kind::Let | Kind::Assign if node.op == Op::None => {
                    let targets: Vec<_> = tree.with_role(id, Role::Target).collect();
                    if let [one] = targets[..] {
                        if tree.node(one).kind == Kind::Name && tree.child(id, Role::Value).is_some() {
                            let name = out.sym(one, names);
                            if out.consts.insert(name, id).is_some() {
                                twice.insert(name);
                            }
                        }
                    }
                }
                Kind::Import => out.import(id, names),
                _ => {}
            }
        }
        for id in 0..tree.nodes.len() as NodeId {
            match tree.node(id).kind {
                Kind::ScopeDecl => {
                    for name in tree.children(id) {
                        let name = out.sym(name, names);
                        out.shared.insert(name);
                    }
                }
                Kind::Class => {
                    let name = out.sym(id, names);
                    out.classes.insert(name, id);
                    out.own_types.insert(tree.name(id).to_owned());
                }
                Kind::Function if tree.lang == Lang::Kotlin && tree.node(id).is(flag::LAMBDA) => {
                    out.blocks.insert(id);
                }
                Kind::Call if tree.lang == Lang::Ruby => {
                    let made = tree.child(id, Role::Callee).is_some_and(|c| matches!(tree.name(c), "lambda" | "proc"));
                    let block = tree.with_role(id, Role::Arg).last().filter(|a| tree.node(*a).kind == Kind::Function);
                    out.blocks.extend(block.filter(|_| !made));
                }
                Kind::Import if !of_library(tree.name(id)) => {
                    for item in tree.children(id).filter(|i| tree.node(*i).kind == Kind::ImportName) {
                        out.own_types.insert(tree.name(tree.child(item, Role::Target).unwrap_or(item)).to_owned());
                    }
                }
                _ => {}
            }
        }
        out.shared.extend(twice);
        // Imports written inside the function bind the same way.
        for id in tree.subtree(root) {
            if tree.node(id).kind == Kind::Import {
                out.import(id, names);
            }
        }
        if let Some(class) = enclosing_class(tree, root) {
            if let Some(body) = tree.child(class, Role::Body) {
                for id in tree.children(body) {
                    if tree.node(id).kind == Kind::Function {
                        let name = out.sym(id, names);
                        out.methods.insert(name, id);
                    }
                }
            }
        }
        out.defs = crate::dispatch::Defs::of(tree);
        out
    }

    /// What a type written in this file says of a value.
    pub fn ty(&self, text: &str) -> types::Ty {
        let mut out = String::new();
        let mut own = false;
        for word in text.split_inclusive(|c: char| !c.is_alphanumeric() && c != '_') {
            let bare = word.trim_end_matches(|c: char| !c.is_alphanumeric() && c != '_');
            // `exp.Set` belongs to the owner of `exp`.
            own = if out.ends_with('.') { own } else { self.own_types.contains(bare) };
            // Aliases (`ExpOrStr`) and type parameters (`T`) say nothing, `parse` knows them.
            if own && bare.len() > 2 && !bare.contains("Or") && !word.ends_with('.') {
                out.push_str("Own");
            }
            out.push_str(word);
        }
        types::parse(&out, self.tree.lang, 0)
    }

    fn import(&mut self, id: NodeId, names: &mut Names) {
        let tree = self.tree;
        let module: Rc<str> = tree.name(id).into();
        let mut any = false;
        for item in tree.children(id) {
            if tree.node(item).kind != Kind::ImportName {
                continue;
            }
            any = true;
            let local = match tree.child(item, Role::Target) {
                Some(alias) => self.sym(alias, names),
                None => self.sym(item, names),
            };
            self.imports.insert(local, (module.clone(), tree.name(item).into()));
        }
        if !any {
            let first = module.split('.').next().unwrap_or("");
            let local = names.id(first);
            self.imports.insert(local, (first.into(), "".into()));
        }
    }

    /// The methods that Go writes beside the one that runs, on the same type.
    pub fn beside(&mut self, names: &mut Names) {
        let tree = self.tree;
        let on = |f: NodeId| {
            let ty = tree.with_role(f, Role::Param).next().and_then(|p| tree.child(p, Role::Type)).filter(|_| tree.node(f).is(flag::METHOD))?;
            tree.subtree(ty).map(|n| tree.name(n)).find(|n| !n.is_empty())
        };
        let Some(ours) = on(self.root).filter(|_| tree.lang == Lang::Go) else { return };
        for id in tree.tops().into_iter().filter(|id| tree.node(*id).kind == Kind::Function && on(*id) == Some(ours)) {
            let name = self.sym(id, names);
            self.methods.insert(name, id);
        }
    }

    pub fn sym(&mut self, id: NodeId, names: &mut Names) -> Name {
        if let Some(name) = self.renamed.get(&id) {
            return *name;
        }
        let sym = self.tree.node(id).sym;
        if sym == NONE {
            return names.id("");
        }
        let slot = &mut self.syms[sym as usize];
        if *slot == NONE {
            *slot = names.id(self.tree.text(sym));
        }
        *slot
    }

    /// Names bound inside `func`, parameters included, nested functions left out.
    pub fn locals(&mut self, func: NodeId, names: &mut Names) -> Rc<HashSet<Name>> {
        if let Some(known) = self.locals.get(&func) {
            return known.clone();
        }
        let tree = self.tree;
        let mut out = HashSet::new();
        let mut outer = HashSet::new();
        let end = func + tree.node(func).size;
        let mut id = func + 1;
        while id < end {
            let node = tree.node(id);
            match node.kind {
                Kind::Function => {
                    out.insert(self.sym(id, names));
                    id += node.size;
                    continue;
                }
                Kind::Param => {
                    out.insert(self.sym(id, names));
                }
                Kind::ScopeDecl => {
                    for name in tree.subtree(id).skip(1) {
                        outer.insert(self.sym(name, names));
                    }
                }
                Kind::Name if node.role == Role::Target => {
                    out.insert(self.sym(id, names));
                }
                Kind::List | Kind::Tuple | Kind::Spread if node.role == Role::Target => {
                    for inner in tree.subtree(id) {
                        if tree.node(inner).kind == Kind::Name {
                            out.insert(self.sym(inner, names));
                        }
                    }
                }
                _ => {}
            }
            id += 1;
        }
        for name in outer {
            out.remove(&name);
        }
        let out = Rc::new(out);
        self.locals.insert(func, out.clone());
        out
    }

    fn is_generator(&mut self, func: NodeId) -> bool {
        let tree = self.tree;
        *self.generators.entry(func).or_insert_with(|| {
            let end = func + tree.node(func).size;
            let mut id = func + 1;
            while id < end {
                let node = tree.node(id);
                match node.kind {
                    Kind::Function => id += node.size,
                    Kind::Yield | Kind::YieldFrom => return !matches!(tree.lang, Lang::Ruby),
                    _ => id += 1,
                }
            }
            false
        })
    }
}

/// Modules whose `List` and `Map` are the ones everybody knows.
fn of_library(module: &str) -> bool {
    let first = module.split(['.', ':', '\\', '/']).next().unwrap_or("");
    matches!(first, "typing" | "typing_extensions" | "collections" | "builtins" | "fractions" | "decimal" | "std" | "core" | "alloc" | "java" | "kotlin" | "kotlinx")
}

pub fn method_in(tree: &Tree, class: NodeId, name: &str) -> Option<NodeId> {
    let body = tree.child(class, Role::Body)?;
    tree.children(body).find(|c| tree.node(*c).kind == Kind::Function && tree.name(*c) == name && tree.child(*c, Role::Body).is_some())
}

/// Fields of a struct, in the order a literal without names gives them.
fn fields_of(tree: &Tree, body: NodeId) -> Vec<NodeId> {
    tree.children(body)
        .filter(|c| tree.node(*c).kind == Kind::Let)
        .flat_map(|c| tree.with_role(c, Role::Target))
        .collect()
}

/// `bytes.Buffer`, not `*T`, `error` or `func()`: usable before it is assigned.
fn zero_struct(ty: &str) -> bool {
    ty.rsplit('.').next().is_some_and(|t| t.starts_with(|c: char| c.is_uppercase())) && !ty.starts_with(['*', '[', '('])
}

pub fn enclosing_class(tree: &Tree, node: NodeId) -> Option<NodeId> {
    let (mut at, mut class) = (0, None);
    loop {
        let next = tree.children(at).find(|c| tree.subtree(*c).contains(&node))?;
        if next == node {
            return class;
        }
        match tree.node(next).kind {
            Kind::Class => class = Some(next),
            Kind::Function => class = None,
            _ => {}
        }
        at = next;
    }
}

pub struct Slot {
    pub obj: Obj,
    pub origin: Option<PathId>,
    pub dirty: bool,
}

/// Everything one run changes.
#[derive(Default)]
pub struct Run {
    pub heap: Vec<Slot>,
    /// Values already decided for the paths of the world.
    made: HashMap<PathId, V>,
    attrs: HashMap<(PathId, Name), V>,
    items: HashMap<(PathId, u64), V>,
    globals: HashMap<Name, V>,
    /// Paths written to, in order, with the hash of their last value and a short text of it.
    pub writes: BTreeMap<PathId, (u64, String)>,
    written: u64,
    /// Variables declared without a value and not written since, with their type.
    blank: HashMap<Name, Rc<str>>,
    /// Values made for a declaration alone.
    built: u64,
    /// What the errors seen from outside say, beside their type.
    pub said: BTreeSet<String>,
    /// Calls made for their effect.
    pub events: Vec<String>,
    /// Calls made for their answer.
    pub asked: BTreeMap<u64, PathId>,
    epochs: HashMap<PathId, u32>,
    sites: HashMap<(NodeId, u64), u32>,
    steps: u64,
    memory: u64,
    depth: u32,
    nest: u32,
    /// A function of the same file was left as an unknown call.
    pub local_call: bool,
    /// A set was read in its own order, and nothing sorted since: a result
    /// built from it has what order the set happens to have.
    pub unordered: Cell<bool>,
    pub calls: u32,
    /// Last node evaluated, to say where a run went wrong.
    pub at: (u8, NodeId),
    /// Last unknown values read with a guessed type, the latest at the end.
    pub looked: Vec<PathId>,
    /// Label waiting for its loop.
    label: Option<Name>,
    /// Fields of the literals inside `[]struct{…}{ {…}, {…} }`.
    elided: Option<Rc<[Name]>>,
}

impl Run {
    /// Whether nothing but the inputs decided: no answer of an unknown function,
    /// no value of a name found nowhere. Those are made up.
    pub fn alone(&self, world: &World) -> bool {
        let made_up = |v: &V| matches!(v, V::Sym(p) if matches!(world.node(world.root(*p)), P::Global(_)));
        self.calls == 0 && !self.globals.values().any(made_up)
    }
}

pub struct Frame {
    pub(crate) prog: u8,
    func: NodeId,
    scope: Rc<Scope>,
    this: Option<V>,
    yields: Option<VecDeque<V>>,
    raised: Option<Raise>,
}

#[derive(Default, Clone)]
pub struct Args {
    pub pos: Vec<V>,
    pub named: Vec<(Name, V)>,
}

impl Args {
    pub fn of(pos: Vec<V>) -> Args {
        Args { pos, named: Vec::new() }
    }
}

/// A node of the first program answered by a node of the second one.
#[derive(Clone, Copy, Debug)]
pub enum Hole {
    Value(NodeId),
    Attribute(NodeId),
    /// The text around the holes of an interpolated string.
    Template(NodeId),
}

/// A statement of a merged block: of the first program, or of the second one
/// under the names of the first.
#[derive(Clone, Copy, Debug)]
pub enum Turn {
    Own(NodeId),
    Other(NodeId),
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub steps: u64,
    pub memory: u64,
    pub depth: u32,
}

/// A set of nodes of the programs.
#[derive(Default)]
pub struct Met([Vec<u64>; 3]);

impl Met {
    pub fn add(&mut self, prog: u8, n: NodeId) {
        let (list, at) = (&mut self.0[usize::from(prog)], n as usize / 64);
        if list.len() <= at {
            list.resize(at + 1, 0);
        }
        list[at] |= 1 << (n % 64);
    }
    pub fn has(&self, prog: u8, n: NodeId) -> bool {
        self.0[usize::from(prog)].get(n as usize / 64).is_some_and(|w| w >> (n % 64) & 1 == 1)
    }
    pub fn join(&mut self, other: Met) {
        for (own, more) in self.0.iter_mut().zip(other.0) {
            own.resize(own.len().max(more.len()), 0);
            own.iter_mut().zip(more).for_each(|(w, m)| *w |= m);
        }
    }
    pub fn clear(&mut self) {
        self.0.iter_mut().for_each(|w| w.fill(0));
    }
}

pub struct M<'t> {
    pub progs: Vec<Prog<'t>>,
    pub names: Names,
    pub world: World,
    pub run: Run,
    pub r: Rules,
    /// Run the functions of the same file instead of leaving them unknown.
    pub inline: bool,
    /// Run the function again when it calls itself.
    pub recursive: bool,
    /// What `yield` gives to the `switch` around it.
    pub yielded: Option<V>,
    /// The program whose function runs: its own methods come first.
    pub current: u8,
    pub limits: Limits,
    pub spent: u64,
    /// Counts the work of the library, when somebody measures it.
    pub meter: Option<Box<crate::grow::Meter>>,
    /// Nodes really executed: operations on known values, not unknown calls.
    pub real: HashSet<(u8, NodeId)>,
    pub sides: HashSet<(u8, NodeId, bool)>,
    /// Every statement and expression met.
    pub met: Met,
    /// Functions entered, so that their constants are tried too.
    pub entered: HashSet<(u8, NodeId)>,
    /// Constants of a module too long to compute: unknown from then on.
    pub heavy: HashSet<(u8, Name)>,
    pub holes: HashMap<NodeId, Hole>,
    pub turns: HashMap<NodeId, Rc<[Turn]>>,
    /// Arguments only the second function has, for the merged one.
    pub extra: Vec<(Name, V)>,
    /// `sci-uast` names of the two functions, for calls to themselves.
    pub own: [Name; 2],
    pub cross: bool,
    pub methods: HashMap<(Lang, u16, Name), Option<F>>,
}

const ITEMS: usize = 4_000;

impl<'t> M<'t> {
    pub fn fail<T>(&self, kind: Fail) -> Res<T> {
        Err(Stop::Raise(Raise {
            ty: self.r.error(kind).into(),
            value: V::Null,
            domain: matches!(kind, Fail::Type | Fail::Null),
        }))
    }

    pub fn tick(&mut self, n: u64) -> Res<()> {
        self.run.steps += n;
        self.spent += n;
        if self.run.steps > self.limits.steps {
            return Err(Stop::Limit("steps"));
        }
        Ok(())
    }

    /// Every recursion that does not go through `eval`: values inside values,
    /// iterators over iterators. Bounded, and on a stack that grows.
    fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        if self.run.nest >= 300 {
            return Err(Stop::Limit("depth of a value"));
        }
        self.run.nest += 1;
        let out = stacker::maybe_grow(256 * 1024, 2 * 1024 * 1024, || f(self));
        self.run.nest -= 1;
        out
    }

    pub fn alloc(&mut self, obj: Obj) -> Res<V> {
        let size = match &obj {
            Obj::List(v) | Obj::Tuple(v) | Obj::Set(v) => v.len(),
            Obj::Map(v, _) => v.len() * 2,
            Obj::Iter(Iter::Buf(v, _)) => v.len(),
            _ => 1,
        };
        self.memory(size as u64 * 32 + 64)?;
        self.built(&obj);
        self.run.heap.push(Slot { obj, origin: None, dirty: false });
        Ok(V::Ref(self.run.heap.len() as Id - 1))
    }

    pub fn memory(&mut self, bytes: u64) -> Res<()> {
        self.run.memory = self.run.memory.saturating_add(bytes);
        if self.run.memory > self.limits.memory {
            return Err(Stop::Limit("memory"));
        }
        Ok(())
    }

    /// Before making `n` values of `each` bytes, where the program says `n`.
    pub fn room(&mut self, n: i128, each: u64) -> Res<()> {
        self.memory(u64::try_from(n.max(0)).unwrap_or(u64::MAX).saturating_mul(each))
    }

    pub fn string(&mut self, s: String) -> Res<V> {
        self.memory(s.len() as u64)?;
        Ok(V::Str(s.into()))
    }

    pub fn list(&mut self, v: Vec<V>) -> Res<V> {
        self.alloc(Obj::List(v))
    }

    pub fn obj(&self, id: Id) -> &Obj {
        &self.run.heap[id as usize].obj
    }

    /// The object, about to change.
    pub fn touch(&mut self, id: Id) -> &mut Obj {
        let slot = &mut self.run.heap[id as usize];
        slot.dirty = true;
        &mut slot.obj
    }

    pub fn path(&mut self, p: P) -> PathId {
        self.world.path(p, &self.names)
    }

    pub fn global(&mut self, name: &str) -> PathId {
        let name = self.names.id(name);
        self.path(P::Global(name))
    }
}

const YIELDS: usize = 256;

/// String methods of Python this library does not have.
const PY_STR: [&str; 8] =
    ["translate", "maketrans", "expandtabs", "istitle", "isprintable", "isascii", "format_map", "decode"];

pub fn gcd(a: i128, b: i128) -> i128 {
    let (mut a, mut b) = (a.unsigned_abs(), b.unsigned_abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    i128::try_from(a).unwrap_or(1)
}

pub fn range_len(a: i128, b: i128, s: i128) -> usize {
    let n = if s > 0 { (b - a + s - 1).div_euclid(s) } else if s < 0 { (a - b - s - 1).div_euclid(-s) } else { 0 };
    n.clamp(0, 1 << 40) as usize
}
