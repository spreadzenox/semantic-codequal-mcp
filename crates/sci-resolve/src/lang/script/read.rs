//! Reads a TypeScript or JavaScript tree: scopes of blocks and functions,
//! object literals as classes, prototypes, CommonJS, JSDoc, narrowing.
use super::script_types::{self as types, Ts, Var};
use super::*;
use crate::unit::{Rel, Script, ScriptClass, ScriptFn, Test};

/// Past this many parts an expression says nothing useful any more.
pub(super) const MAX_PARTS: u32 = 400;

#[derive(Default)]
pub struct Extra {
    out: Script,
    js: bool,
    /// Classes by the symbol of their name.
    named: HashMap<Sym, u32>,
    /// Object literals that fill the prototype of a class.
    into: HashMap<NodeId, u32>,
    /// Types with members, by where they start.
    shapes: HashMap<u32, u32>,
    locals: HashMap<(NodeId, Sym), u32>,
    /// `module.exports.a = …`, `exports.a = …`
    exported: Vec<(Name, NodeId)>,
    /// `a.b = …`: target and value.
    added: Vec<(NodeId, NodeId)>,
    /// `if (…) return;` directly in a block.
    exits: HashMap<NodeId, Vec<NodeId>>,
    /// Names of types bound inside the type being read.
    binders: Vec<(String, Name)>,
    /// The same, for the members of the object types met inside.
    around: HashMap<u32, Vec<(String, Name)>>,
    /// The text of the type being read, when a comment holds it.
    doc: String,
    /// Types that only a comment writes.
    written: HashMap<u32, String>,
}

fn is_type(ex: &Ex, unit: &Unit) -> Option<bool> {
    match ex {
        Ex::Class(c) => match unit.classes[*c as usize].op {
            Op::Interface | Op::Alias => Some(true),
            _ => None,
        },
        Ex::Import(..) => None,
        _ => Some(false),
    }
}

impl Reader<'_> {
    pub(super) fn script(&mut self) {
        self.script.js = self.tree.lang == Lang::JavaScript;
        self.script_declare();
        self.script_bind_all();
        self.script_describe();
        for line in self.source.lines().take_while(|l| l.starts_with("//") || l.trim().is_empty()) {
            let Some((what, rest)) = line.strip_prefix("/// <reference ").and_then(|l| l.split_once("=\"")) else { continue };
            let named = rest.split('"').next().unwrap_or("");
            match what {
                "types" => self.unit.uses.push(named.into()),
                "path" => self.unit.uses.push(format!("./{named}").into()),
                _ => {}
            }
        }
        if self.unit.library {
            for line in self.source.lines().filter_map(|l| l.trim_start().strip_prefix("export as namespace ")) {
                let own = self.unit.path.rsplit('/').next().unwrap_or("");
                let ex = Ex::Import(format!("./{own}").into(), None);
                self.unit.exports.push((format!("global.{}", line.trim_end_matches([';', ' ', '\r'])).into(), ex));
            }
        }
        self.unit.script = Some(Box::new(std::mem::take(&mut self.script.out)));
    }

    fn up(&self, id: NodeId) -> NodeId {
        self.parents[id as usize]
    }

    fn kind(&self, id: NodeId) -> Kind {
        self.tree.node(id).kind
    }

    /// `() => …`, which has no `this` of its own.
    fn arrow(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        if !node.is(flag::LAMBDA) {
            return false;
        }
        let text = self.slice(id);
        let text = text.strip_prefix("async").map_or(text, str::trim_start);
        !text.starts_with("function")
    }

    // First pass.

    fn new_class(&mut self, node: NodeId, name: Name, op: Op, outer: Option<u32>) -> u32 {
        let path = self.path_of(node, &name);
        let index = self.unit.classes.len() as u32;
        self.unit.classes.push(ClassDecl::new(name, path, node, (self.tree.node(node).start, self.tree.node(node).end), op, outer));
        index
    }

    /// The name given to a value by what holds it.
    fn title(&self, id: NodeId) -> Name {
        let up = self.up(id);
        if up == NONE || self.tree.node(id).role != Role::Value && self.tree.node(id).role != Role::Default {
            return "".into();
        }
        if self.kind(up) == Kind::Cast {
            return self.title(up);
        }
        match self.kind(up) {
            Kind::Let | Kind::Assign => {
                let target = self.tree.child(up, Role::Target);
                target.map_or("".into(), |t| match self.kind(t) {
                    Kind::Name | Kind::Member => self.name_of(t),
                    _ => "".into(),
                })
            }
            Kind::Entry | Kind::NamedArg => self.name_of(up),
            _ => "".into(),
        }
    }

    /// `X.prototype`
    fn prototype_of(&self, id: NodeId) -> Option<Sym> {
        let tree = self.tree;
        if self.kind(id) != Kind::Member || tree.name(id) != "prototype" {
            return None;
        }
        let object = tree.child(id, Role::Object)?;
        (self.kind(object) == Kind::Name).then(|| tree.node(object).sym)
    }

    /// Functions used as classes: `new F`, `F.prototype`, `this.a =` in `F`.
    fn makers(&self) -> HashSet<NodeId> {
        let tree = self.tree;
        let mut names = HashSet::new();
        let mut writes = HashSet::new();
        for id in 0..tree.nodes.len() as NodeId {
            match self.kind(id) {
                Kind::Member => names.extend(self.prototype_of(id)),
                Kind::Call if tree.node(id).is(flag::NEW) => {
                    if let Some(callee) = tree.child(id, Role::Callee) {
                        if self.kind(callee) == Kind::Name {
                            names.insert(tree.node(callee).sym);
                        }
                    }
                }
                Kind::This if tree.node(self.up(id)).role == Role::Target => {
                    let mut up = self.up(id);
                    while up != NONE && (self.kind(up) != Kind::Function || self.arrow(up)) {
                        up = self.up(up);
                    }
                    writes.insert(up);
                }
                _ => {}
            }
        }
        let mut out = HashSet::new();
        for id in 0..tree.nodes.len() as NodeId {
            let node = tree.node(id);
            if node.kind != Kind::Function || node.is(flag::METHOD | flag::DECLARATION) || self.arrow(id) {
                continue;
            }
            let name = if node.sym != NONE { self.name_of(id) } else { self.title(id) };
            let capital = name.starts_with(|c: char| c.is_uppercase());
            let known = node.sym != NONE && names.contains(&node.sym)
                || tree.node(self.up(id)).kind == Kind::Let
                    && tree
                        .child(self.up(id), Role::Target)
                        .is_some_and(|t| names.contains(&tree.node(t).sym) && self.kind(t) == Kind::Name);
            if known && (capital || writes.contains(&id)) || capital && writes.contains(&id) {
                out.insert(id);
            }
        }
        out
    }

    fn script_declare(&mut self) {
        let tree = self.tree;
        let makers = if self.unit.library { HashSet::new() } else { self.makers() };
        for id in 1..tree.nodes.len() as NodeId {
            let up = self.up(id);
            // The braces of a class are the class.
            let braces = self.kind(up) == Kind::Block && self.up(up) != NONE && self.kind(self.up(up)) == Kind::Class;
            self.scope[id as usize] = if self.is_scope(up) && !braces { up } else { self.scope[up as usize] };
            self.inside[id as usize] = match self.fn_of.get(&up) {
                Some(f) => *f,
                None => self.inside[up as usize],
            };
            let node = *tree.node(id);
            match node.kind {
                Kind::Function => {
                    let maker = makers.contains(&id).then(|| {
                        let name = if node.sym != NONE { self.name_of(id) } else { self.title(id) };
                        let c = self.new_class(id, name, Op::Struct, None);
                        let sym = if node.sym != NONE {
                            node.sym
                        } else {
                            tree.child(up, Role::Target).map_or(NONE, |t| tree.node(t).sym)
                        };
                        self.script.named.entry(sym).or_insert(c);
                        self.class_of.insert(id, c);
                        c
                    });
                    self.script_function(id, maker);
                }
                Kind::Class => {
                    let outer = self.enclosing_class(id);
                    let mut name = self.name_of(id);
                    if &*name == "" {
                        name = self.title(id);
                    }
                    let c = self.new_class(id, name, node.op, outer);
                    self.class_of.insert(id, c);
                    if tree.node(up).kind == Kind::Type {
                        self.script.shapes.insert(node.start, c);
                    } else if node.sym != NONE && node.op == Op::Struct {
                        self.script.named.entry(node.sym).or_insert(c);
                    }
                }
                Kind::Map if !matches!(node.role, Role::Target | Role::Pattern) && !self.in_pattern(id) => {
                    let proto = (tree.node(up).kind == Kind::Assign && node.role == Role::Value)
                        .then(|| tree.child(up, Role::Target).and_then(|t| self.prototype_of(t)))
                        .flatten()
                        .or_else(|| self.prototype_filled(id))
                        .and_then(|sym| self.script.named.get(&sym).copied());
                    if let Some(c) = proto {
                        self.script.into.insert(id, c);
                    } else {
                        let name = self.title(id);
                        let c = self.new_class(id, name, Op::Record, None);
                        self.class_of.insert(id, c);
                    }
                }
                _ => {}
            }
        }
    }

    /// `Object.assign(X.prototype, { … })`, `extend(X.prototype, { … })`
    fn prototype_filled(&self, map: NodeId) -> Option<Sym> {
        let call = self.up(map);
        if self.tree.node(map).role != Role::Arg || self.kind(call) != Kind::Call {
            return None;
        }
        let first = self.tree.child(call, Role::Arg)?;
        (first != map).then(|| self.prototype_of(first)).flatten()
    }

    /// Is this `{ … }` part of what a declaration takes apart?
    fn in_pattern(&self, id: NodeId) -> bool {
        let mut at = id;
        loop {
            match self.tree.node(at).role {
                Role::Target | Role::Pattern => return true,
                Role::Child | Role::Value => {}
                _ => return false,
            }
            at = self.up(at);
            if at == NONE || !matches!(self.kind(at), Kind::Map | Kind::Entry | Kind::List | Kind::Spread | Kind::Assign) {
                return false;
            }
        }
    }

    fn script_function(&mut self, id: NodeId, maker: Option<u32>) {
        let tree = self.tree;
        let node = *tree.node(id);
        let index = self.unit.functions.len() as u32;
        let up = self.up(id);
        let mut name = self.name_of(id);
        let mut owner = Owner::None;
        if let Some(c) = maker {
            owner = Owner::Class(c);
            name = "constructor".into();
        } else if node.is(flag::METHOD) && self.kind(up) != Kind::Entry {
            if let Some(c) = self.enclosing_class(id) {
                owner = Owner::Class(c);
            }
            if &*name == "" {
                // `(a): T` and `new (a): T` of an interface.
                name = if node.is(flag::CONSTRUCTOR) { "new()" } else { "()" }.into();
            }
        } else if self.kind(up) == Kind::Entry && !self.arrow(id) {
            let map = self.up(up);
            let c = self.script.into.get(&map).or_else(|| self.class_of.get(&map)).copied();
            if let Some(c) = c {
                owner = Owner::Class(c);
                if &*name == "" || !node.is(flag::METHOD) {
                    name = self.name_of(up);
                }
                if &*name == "" {
                    if let Some(key) = tree.child(up, Role::Key) {
                        name = tree.name(key).trim_matches(['"', '\'']).into();
                    }
                }
            }
        } else if self.kind(up) == Kind::Assign && !self.arrow(id) {
            // `X.prototype.a = function …`
            let target = tree.child(up, Role::Target).filter(|t| self.kind(*t) == Kind::Member);
            let class = target
                .and_then(|t| tree.child(t, Role::Object))
                .and_then(|o| self.prototype_of(o))
                .and_then(|sym| self.script.named.get(&sym).copied());
            if let (Some(c), Some(target)) = (class, target) {
                owner = Owner::Class(c);
                name = self.name_of(target);
            }
        }
        if owner == Owner::None && &*name == "" {
            name = self.title(id);
        }
        let receiver = match owner {
            Owner::None => Receiver::None,
            _ if node.is(flag::STATIC) => Receiver::Class,
            _ => Receiver::Object,
        };
        let path = match owner {
            Owner::Class(c) if maker.is_some() => self.unit.classes[c as usize].path.clone(),
            Owner::Class(c) => {
                let class = &self.unit.classes[c as usize].path;
                if class.is_empty() { name.clone() } else { format!("{class}.{name}").into() }
            }
            _ => self.path_of(id, &name),
        };
        self.fn_of.insert(id, index);
        let outer = self.inside[id as usize];
        self.unit.functions.push(FnDecl {
            receiver,
            outer: (outer != NONE).then_some(outer),
            flags: node.flags,
            ..FnDecl::new(name, path, id, (node.start, node.end), owner)
        });
        self.script.out.functions.push(ScriptFn::default());
    }

    // Second pass.

    fn script_bind_all(&mut self) {
        let count = self.tree.nodes.len() as NodeId;
        for declarations in [true, false] {
            for id in 0..count {
                if (self.kind(id) == Kind::Assign) != declarations {
                    self.script_bind(id);
                }
            }
        }
        for list in self.binds.values_mut() {
            list.sort_by_key(|b| (b.from, b.stmt));
        }
        for id in 0..count {
            let node = self.tree.node(id);
            if node.kind == Kind::If && node.role == Role::Child && self.tree.child(id, Role::Else).is_none() {
                let leaves = self.tree.child(id, Role::Then).is_some_and(|then| {
                    self.tree.children(then).last().is_some_and(|last| {
                        matches!(self.kind(last), Kind::Return | Kind::Throw | Kind::Continue | Kind::Break)
                    })
                });
                if leaves {
                    self.script.exits.entry(self.up(id)).or_default().push(id);
                }
            }
        }
    }

    fn script_unpack(&mut self, target: NodeId, declares: bool, bind: Bind) {
        let tree = self.tree;
        let node = tree.node(target);
        match node.kind {
            Kind::Name => {
                let stmt = tree.node(bind.stmt);
                let mut scope = self.scope[target as usize];
                if stmt.kind == Kind::Let && stmt.is(flag::STATIC) {
                    scope = self.function_scope(target);
                }
                if self.is_scope(bind.stmt) {
                    scope = bind.stmt;
                }
                if !declares {
                    while scope != 0 && !self.binds.contains_key(&(scope, node.sym)) {
                        scope = self.scope[scope as usize];
                    }
                }
                self.bind(scope, node.sym, bind);
            }
            Kind::Tuple | Kind::List => {
                for (i, kid) in tree.children(target).enumerate() {
                    let mut inner = bind.clone();
                    if self.kind(kid) != Kind::Spread {
                        inner.path.push(Step::At(i as u16));
                    }
                    self.script_unpack(kid, declares, inner);
                }
            }
            Kind::Map => {
                for kid in tree.children(target) {
                    let mut inner = bind.clone();
                    if self.kind(kid) == Kind::Spread {
                        self.script_unpack(kid, declares, inner);
                        continue;
                    }
                    let mut name = tree.name(kid).to_owned();
                    let value = tree.child(kid, Role::Value).unwrap_or(kid);
                    if name.is_empty() {
                        let key = tree.child(kid, Role::Key).or_else(|| {
                            // `{ a = 1 }`
                            (self.kind(value) == Kind::Assign).then(|| tree.child(value, Role::Target))?
                        });
                        name = key.map_or("", |k| tree.name(k)).trim_matches(['"', '\'']).to_owned();
                    }
                    if name.is_empty() {
                        inner.src = Src::Is(Ex::Unknown);
                    } else {
                        inner.path.push(Step::Field(name.as_str().into()));
                    }
                    if value != target {
                        self.script_unpack(value, declares, inner);
                    }
                }
            }
            Kind::Assign => {
                if let Some(inner) = tree.child(target, Role::Target) {
                    self.script_unpack(inner, declares, bind);
                }
            }
            Kind::Spread | Kind::Cast | Kind::Unary => {
                if let Some(inner) = tree.child(target, Role::Value) {
                    self.script_unpack(inner, declares, bind);
                }
            }
            Kind::Member if !declares => {
                let value = match (&bind.src, bind.path.is_empty()) {
                    (Src::Value(v), true) => *v,
                    _ => NONE,
                };
                self.script_member(target, value);
            }
            _ => {}
        }
    }

    /// `object.name = value`
    fn script_member(&mut self, target: NodeId, value: NodeId) {
        let tree = self.tree;
        let Some(object) = tree.child(target, Role::Object) else { return };
        let name = self.name_of(target);
        if self.kind(object) == Kind::This {
            match self.this_of(object) {
                Some((c, false)) => self.script_field(c, name, None, value, target),
                Some((c, true)) => self.script_field(c, format!("static.{name}").into(), None, value, target),
                None => {}
            }
            return;
        }
        let free = |r: &Self, id: NodeId, text: &str| {
            r.kind(id) == Kind::Name && tree.name(id) == text && !r.binds.contains_key(&(0, tree.node(id).sym))
        };
        let module = |r: &Self, id: NodeId| {
            free(r, id, "exports")
                || r.kind(id) == Kind::Member
                    && tree.name(id) == "exports"
                    && tree.child(id, Role::Object).is_some_and(|o| free(r, o, "module"))
        };
        if value == NONE {
            return;
        }
        if module(self, target) {
            self.script.exported.push(("=".into(), value));
        } else if module(self, object) {
            self.script.exported.push((name, value));
        } else {
            self.script.added.push((target, value));
        }
    }

    fn script_field(&mut self, class: u32, name: Name, written: Option<Ex>, value: NodeId, _at: NodeId) {
        let key = (class, name);
        if !self.fields.contains_key(&key) {
            self.field_order.push(key.clone());
        }
        let slot = self.fields.entry(key).or_default();
        if slot.0.is_none() {
            slot.0 = written;
        }
        slot.1.push(value);
    }

    /// The class `this` belongs to at `id`, and whether it is the class itself.
    fn this_of(&self, id: NodeId) -> Option<(u32, bool)> {
        let mut at = id;
        loop {
            let up = self.up(at);
            if up == NONE {
                return None;
            }
            match self.kind(up) {
                Kind::Function if !self.arrow(up) => {
                    let decl = &self.unit.functions[self.fn_of[&up] as usize];
                    return match decl.owner {
                        Owner::Class(c) => Some((c, decl.receiver == Receiver::Class)),
                        _ => None,
                    };
                }
                Kind::Class if self.tree.node(up).op == Op::Struct => {
                    // The value of a field, or `static { … }`.
                    let fixed = self.tree.node(at).role == Role::Body && {
                        let member = self.member_of(id, up);
                        self.tree.node(member).is(flag::STATIC)
                    };
                    return Some((self.class_of[&up], fixed));
                }
                Kind::Class if self.tree.node(up).op == Op::Namespace => return None,
                _ => at = up,
            }
        }
    }

    /// Child of the body of `class` that holds `id`.
    fn member_of(&self, id: NodeId, class: NodeId) -> NodeId {
        let mut at = id;
        while self.up(at) != NONE && self.up(self.up(at)) != class {
            at = self.up(at);
        }
        at
    }

    fn script_bind(&mut self, id: NodeId) {
        let tree = self.tree;
        let node = *tree.node(id);
        let after = id + node.size;
        let is = |ex: Ex, from: NodeId| Bind {
            stmt: id,
            from,
            src: Src::Is(ex),
            path: vec![],
        };
        match node.kind {
            Kind::Function => {
                let index = self.fn_of[&id];
                let maker = self.class_of.get(&id).copied();
                let owned = self.unit.functions[index as usize].owner != Owner::None && maker.is_none();
                if !owned && node.sym != NONE {
                    let ex = maker.map_or(Ex::Function(index), Ex::Class);
                    // The name of a function expression is seen from inside only.
                    let scope = if node.is(flag::LAMBDA) { id } else { self.scope[id as usize] };
                    self.bind(scope, node.sym, is(ex, id));
                }
                let mut i = 0u16;
                for param in tree.with_role(id, Role::Param) {
                    if tree.name(param) == "this" {
                        continue;
                    }
                    let mut bind = is(Ex::Param(index, i), id);
                    bind.stmt = param;
                    i += 1;
                    self.bind(id, tree.node(param).sym, bind.clone());
                    if let Some(pattern) = tree.child(param, Role::Pattern) {
                        self.script_unpack(pattern, true, bind);
                    }
                    // `constructor(private a: T)`
                    let text = self.slice(param);
                    let first = text.split_whitespace().next().unwrap_or("");
                    if matches!(first, "public" | "private" | "protected" | "readonly" | "override") {
                        if let Owner::Class(c) = self.unit.functions[index as usize].owner {
                            let name = self.name_of(param);
                            self.script_field(c, name, Some(Ex::Param(index, i - 1)), NONE, param);
                        }
                    }
                }
            }
            Kind::Class => {
                let ex = Ex::Class(self.class_of[&id]);
                if node.sym != NONE && tree.name(id) != "" && self.kind(self.up(id)) != Kind::Type {
                    self.bind(self.scope[id as usize], node.sym, is(ex, id));
                }
            }
            Kind::Let | Kind::Assign => {
                if node.kind == Kind::Assign && node.op == Op::Nullish && self.in_pattern_default(id) {
                    return;
                }
                if node.kind == Kind::Assign && !matches!(node.op, Op::None | Op::Nullish | Op::Or | Op::And) {
                    return;
                }
                let targets: Vec<_> = tree.with_role(id, Role::Target).collect();
                let value = tree.child(id, Role::Value);
                let written: Vec<_> = tree.with_role(id, Role::Type).collect();
                let within = self.scope[id as usize];
                let class = (self.kind(within) == Kind::Class && tree.node(within).op != Op::Namespace)
                    .then(|| self.class_of[&within]);
                if let (Some(class), Kind::Let) = (class, node.kind) {
                    let Some(target) = targets.first() else { return };
                    let mut name = tree.name(*target).trim_matches(['"', '\'']).to_owned();
                    let start = tree.node(*target).start as usize;
                    if self.kind(*target) == Kind::Member || self.kind(*target) == Kind::Name && self.source[..start].trim_end().ends_with('[') {
                        name = format!("[{}]", self.slice(*target));
                    }
                    if node.is(flag::STATIC) {
                        name = format!("static.{name}");
                    }
                    let ty = written.first().map(|t| self.script_type(*t));
                    let ty = ty.or_else(|| self.doc_type(id));
                    self.script_field(class, name.as_str().into(), ty, value.unwrap_or(NONE), id);
                    return;
                }
                let jsdoc = (written.is_empty() && node.kind == Kind::Let).then(|| self.doc_type(id)).flatten();
                let lambda = value.is_some_and(|v| self.kind(v) == Kind::Function);
                for (i, target) in targets.iter().enumerate() {
                    let mut path = Vec::new();
                    if targets.len() > 1 {
                        path.push(Step::At(i as u16));
                    }
                    let src = match value {
                        // What runs is the function, whatever its type is called.
                        Some(v) if lambda && node.is(flag::VALUED) => Src::Value(v),
                        _ if !written.is_empty() => Src::Written(written.clone()),
                        _ if jsdoc.is_some() => Src::Is(jsdoc.clone().expect("just seen")),
                        Some(v) => Src::Value(v),
                        None => Src::Is(Ex::Lit(Op::Undefined)),
                    };
                    let bind = Bind { stmt: id, from: after, src, path };
                    self.script_unpack(*target, node.kind == Kind::Let, bind);
                }
            }
            Kind::Loop => {
                let Some(iter) = tree.child(id, Role::Iter) else { return };
                let targets: Vec<_> = tree.with_role(id, Role::Target).collect();
                for (i, target) in targets.iter().enumerate() {
                    let mut path = vec![Step::Elem];
                    if targets.len() > 1 {
                        path.push(Step::At(i as u16));
                    }
                    let from = iter + tree.node(iter).size;
                    let bind = Bind { stmt: id, from, src: Src::Value(iter), path };
                    self.script_unpack(*target, true, bind);
                }
            }
            Kind::Catch => {
                if let Some(target) = tree.child(id, Role::Target) {
                    self.script_unpack(target, true, is(Ex::Unknown, id));
                }
            }
            Kind::Import => self.script_import(id),
            Kind::ScopeDecl => {}
            _ => {}
        }
    }

    /// `a = 1` inside `{ a = 1 }`, `[a = 1]`.
    fn in_pattern_default(&self, id: NodeId) -> bool {
        let up = self.up(id);
        matches!(self.kind(up), Kind::Entry | Kind::List | Kind::Map) && self.in_pattern(id)
            || matches!(self.tree.node(id).role, Role::Target | Role::Pattern)
    }

    /// The module as written: the tree spells packages with dots.
    fn specifier(&self, id: NodeId) -> Name {
        let text = self.slice(id);
        let text = match self.tree.name(id) {
            "" => text,
            // A name or a module may hold the word too.
            _ => {
                let quoted = |at: &(usize, &str)| text[at.0 + 4..].trim_start().starts_with(['"', '\'', '`']);
                text.match_indices("from").find(quoted).map_or(text, |(at, _)| &text[at..])
            }
        };
        let Some(open) = text.find(['"', '\'', '`']) else {
            return self.name_of(id);
        };
        let quote = text[open..].chars().next().unwrap_or('"');
        let inner = &text[open + 1..];
        inner.split(quote).next().unwrap_or("").into()
    }

    fn script_import(&mut self, id: NodeId) {
        let tree = self.tree;
        let names: Vec<_> = tree.children(id).filter(|c| self.kind(*c) == Kind::ImportName).collect();
        let module = self.specifier(id);
        self.unit.uses.push(module.clone());
        if names.is_empty() {
            return;
        }
        let forward = self.slice(id).starts_with("export");
        let mut scope = self.function_scope(id);
        if self.slice(id).starts_with("import") {
            scope = self.scope[id as usize];
        }
        for name in names {
            let what = self.name_of(name);
            let target = tree.child(name, Role::Target);
            if &*what == "*" && target.is_none() {
                let prefix = self.space(scope);
                self.unit.stars.push(if prefix.is_empty() { module.clone() } else { format!("{prefix}\0{module}").into() });
                continue;
            }
            let item = (&*what != "*").then(|| what.clone());
            let ex = Ex::Import(module.clone(), item);
            if forward {
                let local = target.map_or(what, |t| self.name_of(t));
                let prefix = self.space(scope);
                let local = if prefix.is_empty() { local } else { format!("{prefix}.{local}").into() };
                self.unit.exports.push((local, ex));
                continue;
            }
            let bind = Bind { stmt: id, from: id, src: Src::Is(ex), path: vec![] };
            match target {
                Some(target) => self.script_unpack(target, true, bind),
                None => {
                    if let Some(sym) = tree.strings.iter().position(|s| **s == *what) {
                        self.bind(scope, sym as Sym, bind);
                    }
                }
            }
        }
    }

    /// Path of the namespace `scope`, empty at the top.
    fn space(&self, scope: NodeId) -> String {
        let mut at = scope;
        while at != 0 {
            if self.namespace(at) {
                return self.unit.classes[self.class_of[&at] as usize].path.to_string();
            }
            at = self.scope[at as usize];
        }
        String::new()
    }

    // Third pass.

    fn script_describe(&mut self) {
        let tree = self.tree;
        let count = tree.nodes.len() as NodeId;
        for id in 0..count {
            if self.kind(id) == Kind::Call {
                self.call_of.insert(id, self.call_of.len() as u32);
            }
        }
        self.doc_types();
        self.script_bounds();
        self.script_added();
        self.script_mixed();
        // Members of an object type wait for the type around it.
        let nameless = |c: &ClassDecl| c.op == Op::Interface && c.name.is_empty();
        let functions: Vec<_> = self
            .unit
            .functions
            .iter()
            .map(|f| match f.owner {
                Owner::Class(c) if nameless(&self.unit.classes[c as usize]) => (f.node, Some(c)),
                _ => (f.node, None),
            })
            .collect();
        for (index, (id, _)) in functions.iter().enumerate().filter(|(_, f)| f.1.is_none()) {
            self.script_describe_function(index, *id);
        }
        let classes: Vec<_> = self.unit.classes.iter().map(|c| c.node).collect();
        for (index, id) in classes.into_iter().enumerate() {
            self.script.binders = self.script.around.get(&(index as u32)).cloned().unwrap_or_default();
            self.script_describe_class(index as u32, id);
        }
        for (index, (id, class)) in functions.into_iter().enumerate() {
            let Some(class) = class else { continue };
            self.script.binders = self.script.around.get(&class).cloned().unwrap_or_default();
            self.script_describe_function(index, id);
        }
        self.script.binders.clear();
        for (class, name) in std::mem::take(&mut self.field_order) {
            let (ty, values) = self.fields[&(class, name.clone())].clone();
            let lambda = values.iter().copied().find(|v| *v != NONE && self.kind(*v) == Kind::Function);
            let ex = match (ty, lambda) {
                (_, Some(value)) if values.len() == 1 => self.ex(value),
                (Some(ty), _) => ty,
                _ => {
                    let mut parts = Vec::new();
                    for v in values {
                        let ex = if v == NONE { Ex::Lit(Op::Undefined) } else { self.ex(v) };
                        if !parts.contains(&ex) {
                            parts.push(ex);
                        }
                    }
                    self.held(parts)
                }
            };
            self.unit.classes[class as usize].fields.push((name, ex));
        }
        self.script_exports();
        for id in 0..count {
            if self.kind(id) != Kind::Call {
                continue;
            }
            let node = tree.node(id);
            let (callee, args) = self.script_call(id);
            let caller = self.inside[id as usize];
            self.unit.calls.push(CallSite {
                node: id,
                span: (node.start, node.end),
                at: crate::unit::callee_at(tree, id),
                caller: (caller != NONE).then_some(caller),
                callee,
                args,
                new: node.is(flag::NEW),
            });
        }
        self.script_escapes();
        // Those found in comments since have nothing more to say.
        self.script.out.classes.resize(self.unit.classes.len(), ScriptClass::default());
    }

    /// A value only filled later: what is first put there says nothing.
    fn held(&self, mut parts: Vec<Ex>) -> Ex {
        if parts.len() > 1 {
            parts.retain(|p| !matches!(p, Ex::Lit(Op::Null | Op::Undefined)));
        }
        if parts.is_empty() {
            return Ex::Lit(Op::Null);
        }
        or(parts)
    }

    fn var_id(&self, node: NodeId, name: &str) -> Name {
        format!("{name}\0{node}\0{}", self.unit.path).into()
    }

    /// The type parameter `name` in reach of `at`.
    fn script_var(&self, at: NodeId, name: &str) -> Option<Name> {
        if let Some((_, id)) = self.script.binders.iter().rev().find(|(n, _)| n == name) {
            return Some(id.clone());
        }
        let mut up = at;
        while up != NONE {
            if matches!(self.kind(up), Kind::Function | Kind::Class) {
                if let Some(t) = self.tree.with_role(up, Role::TypeParam).find(|t| self.tree.name(*t) == name) {
                    return Some(self.var_id(t, name));
                }
            }
            up = self.up(up);
        }
        None
    }

    /// Type parameters in reach of `at`, as arguments.
    fn vars_around(&self, at: NodeId) -> Vec<Name> {
        let mut out = Vec::new();
        let mut up = self.up(at);
        while up != NONE {
            if matches!(self.kind(up), Kind::Function | Kind::Class) {
                for t in self.tree.with_role(up, Role::TypeParam) {
                    out.push(self.var_id(t, self.tree.name(t)));
                }
            }
            up = self.up(up);
        }
        out.extend(self.script.binders.iter().map(|b| b.1.clone()));
        out
    }

    fn script_bounds(&mut self) {
        for id in 0..self.tree.nodes.len() as NodeId {
            if self.tree.node(id).role != Role::TypeParam {
                continue;
            }
            let var = types::parameter(self.slice(id));
            let name = self.var_id(id, self.tree.name(id));
            let base = self.tree.node(id).start as usize;
            let side = |r: &mut Self, t: Option<Ts>| t.map_or(Ex::Unknown, |t| r.lower(id, Some(base), &t));
            let (bound, default) = var.map_or((None, None), |v| (v.bound, v.default));
            let bound = side(self, bound);
            let default = side(self, default);
            self.unit.bounds.push(Bound { name, ex: bound, default });
        }
    }

    /// `a.b = …` where `a` is something of this file.
    /// `Object.assign(A.prototype, methods)`, `util.inherits(A, B)`
    fn script_mixed(&mut self) {
        let tree = self.tree;
        for id in 0..tree.nodes.len() as NodeId {
            if self.kind(id) != Kind::Call {
                continue;
            }
            let args: Vec<NodeId> = tree.with_role(id, Role::Arg).collect();
            let [first, rest @ ..] = args.as_slice() else { continue };
            let Some(callee) = tree.child(id, Role::Callee).filter(|_| !rest.is_empty()) else { continue };
            match (tree.name(callee), self.prototype_of(*first)) {
                ("assign" | "extend" | "mixin" | "mixins" | "defaults" | "merge", Some(sym)) => {
                    let Some(c) = self.script.named.get(&sym).copied() else { continue };
                    for arg in rest {
                        let base = self.ex(*arg);
                        self.unit.classes[c as usize].bases.push(base);
                    }
                    self.script.out.mixed.push(c);
                }
                ("inherits", None) if self.kind(*first) == Kind::Name => {
                    let Some(c) = self.script.named.get(&tree.node(*first).sym).copied() else { continue };
                    let base = self.ex(rest[0]);
                    self.unit.classes[c as usize].bases.push(base);
                }
                _ => {}
            }
        }
    }

    fn script_added(&mut self) {
        // `module.exports = F; module.exports.a = …` adds to `F`.
        let whole = self.script.exported.iter().find(|e| &*e.0 == "=").map(|e| e.1);
        let on_whole = self.script.exported.iter().filter_map(|(name, value)| Some((whole?, name.clone(), *value, *value)));
        let on_whole: Vec<_> = on_whole.filter(|(whole, _, value, _)| whole != value).collect();
        let added = std::mem::take(&mut self.script.added).into_iter().map(|(target, value)| {
            (self.tree.child(target, Role::Object).expect("seen before"), self.name_of(target), value, target)
        });
        let added: Vec<_> = added.chain(on_whole).collect();
        for (object, name, value, target) in added {
            if let Some(sym) = self.prototype_of(object) {
                if let Some(c) = self.script.named.get(&sym).copied() {
                    let owned = self.fn_of.get(&value).is_some_and(|f| {
                        self.unit.functions[*f as usize].owner == Owner::Class(c)
                    });
                    if !owned {
                        self.script_field(c, name, None, value, target);
                    }
                }
                continue;
            }
            if let Some(sym) = self.prototype_of(target) {
                // `A.prototype = Object.create(B.prototype)`, `= new B()`
                if let Some(c) = self.script.named.get(&sym).copied() {
                    if let Some(base) = self.inherited(value) {
                        self.unit.classes[c as usize].bases.push(base);
                    }
                }
                continue;
            }
            if self.kind(object) != Kind::Name {
                continue;
            }
            if matches!(self.tree.name(object), "window" | "globalThis" | "global" | "self") && self.js_plain(object) == Ex::Unknown {
                let ex = self.ex(value);
                self.unit.exports.push((format!("window.{name}").into(), ex));
                continue;
            }
            match self.js_plain(object) {
                Ex::Inst(class, _) => {
                    if let Ex::Class(c) = *class {
                        if self.unit.classes[c as usize].op == Op::Record {
                            self.script_field(c, name, None, value, target);
                        }
                    }
                }
                Ex::Class(c) => self.script_field(c, format!("static.{name}").into(), None, value, target),
                Ex::Function(f) => {
                    let path = format!("{}.{name}", self.unit.functions[f as usize].path);
                    let ex = self.ex(value);
                    self.unit.exports.push((path.as_str().into(), ex));
                }
                _ => {}
            }
        }
    }

    /// The function, class or object literal the name at `id` was declared as.
    fn js_plain(&mut self, id: NodeId) -> Ex {
        let sym = self.tree.node(id).sym;
        let mut scope = self.scope[id as usize];
        loop {
            if let Some(bind) = self.binds.get(&(scope, sym)).and_then(|b| b.first()) {
                return match (&bind.src, bind.path.is_empty()) {
                    (Src::Is(ex @ (Ex::Class(_) | Ex::Function(_))), _) => ex.clone(),
                    (Src::Value(v), true) if matches!(self.kind(*v), Kind::Map | Kind::Function | Kind::Class) => {
                        self.ex(*v)
                    }
                    _ => Ex::Unknown,
                };
            }
            if scope == 0 {
                return Ex::Unknown;
            }
            scope = self.scope[scope as usize];
        }
    }

    fn inherited(&mut self, value: NodeId) -> Option<Ex> {
        let tree = self.tree;
        if self.kind(value) != Kind::Call {
            return None;
        }
        if tree.node(value).is(flag::NEW) {
            return tree.child(value, Role::Callee).map(|c| self.ex(c));
        }
        let first = tree.child(value, Role::Arg)?;
        let base = (tree.name(first) == "prototype").then(|| tree.child(first, Role::Object))??;
        Some(self.ex(base))
    }

    fn script_describe_function(&mut self, index: usize, id: NodeId) {
        let tree = self.tree;
        let doc = self.js_doc(id).map(str::to_owned);
        let mut params = Vec::new();
        for p in tree.with_role(id, Role::Param) {
            let node = tree.node(p);
            let mut ty = tree.child(p, Role::Type).map(|t| self.script_type(t));
            if &*self.name_of(p) == "this" {
                self.script.out.functions[index].this = ty;
                continue;
            }
            let mut optional = node.is(flag::OPTIONAL);
            if let (None, Some(doc)) = (&ty, &doc) {
                if let Some((found, may)) = doc_param(doc, tree.name(p), params.len(), &self.param_names(id)) {
                    ty = Some(self.doc_lower(id, &found));
                    optional |= may;
                }
            }
            let default = tree.child(p, Role::Default).map(|d| self.ex(d));
            // Without a default, JavaScript lets any argument out.
            let optional = optional || self.script.js && !self.unit.library;
            params.push(ParamDecl {
                ty,
                default: default.or(optional.then_some(Ex::Lit(Op::Undefined))),
                variadic: node.is(flag::VARIADIC),
                ..ParamDecl::new(self.name_of(p))
            });
        }
        let written = tree.child(id, Role::Type);
        let mut annotated = written.is_some();
        let mut ret = match written {
            Some(t) => self.script_type(t),
            None => self.returned(id),
        };
        if written.is_none() {
            if let Some(found) = doc.as_deref().and_then(doc_return) {
                ret = self.doc_lower(id, &found);
                annotated = true;
            }
        }
        if !annotated && self.unit.functions[index].owner != Owner::None {
            // `return this` gives the class of the receiver.
            if let this @ Ex::Inst(..) = self.this_at(tree.children(id).last().unwrap_or(id)) {
                let own = |ex: &Ex| if *ex == this { Ex::Var("this".into()) } else { ex.clone() };
                ret = match &ret {
                    Ex::Or(parts) => Ex::Or(parts.iter().map(own).collect()),
                    one => own(one),
                };
            }
        }
        let vars = tree.with_role(id, Role::TypeParam).map(|t| self.var_id(t, tree.name(t))).collect();
        let up = self.up(id);
        let context = self.context(id, 0);
        self.unit.functions[index].vars = vars;
        self.unit.functions[index].wanted = context;
        let passed = self.call_of.get(&up).and_then(|call| {
            let at = tree.with_role(up, Role::Arg).position(|a| a == id)?;
            Some((*call, at as u16))
        });
        let f = &mut self.unit.functions[index];
        f.params = params;
        f.annotated = annotated;
        f.ret = ret;
        f.passed = passed;
    }

    fn param_names(&self, id: NodeId) -> Vec<&str> {
        self.tree.with_role(id, Role::Param).map(|p| self.tree.name(p)).collect()
    }

    fn script_describe_class(&mut self, index: u32, id: NodeId) {
        let tree = self.tree;
        let mut more = ScriptClass::default();
        if let Some(text) = self.script.written.get(&index).cloned() {
            more.alias = Some(self.doc_lower(0, &text));
            self.script.out.classes.push(more);
            return;
        }
        if let Some(f) = self.fn_of.get(&id) {
            more.made_by = Some(*f);
            self.script.out.classes.push(more);
            return;
        }
        let mut bases = Vec::new();
        let mut vars: Vec<Name> = tree.with_role(id, Role::TypeParam).map(|t| self.var_id(t, tree.name(t))).collect();
        match self.kind(id) {
            Kind::Map => {
                vars = self.vars_around(id);
                for entry in tree.children(id) {
                    if self.kind(entry) == Kind::Spread {
                        if let Some(value) = tree.child(entry, Role::Value) {
                            bases.push(self.ex(value));
                        }
                        continue;
                    }
                    let Some(value) = tree.child(entry, Role::Value) else { continue };
                    let owned = self.fn_of.get(&value).is_some_and(|f| {
                        self.unit.functions[*f as usize].owner == Owner::Class(index)
                    });
                    let mut name = self.name_of(entry);
                    if &*name == "" {
                        let key = tree.child(entry, Role::Key);
                        name = key.map_or("", |k| tree.name(k)).trim_matches(['"', '\'']).into();
                        if key.is_some_and(|k| self.kind(k) != Kind::Literal) || &*name == "" {
                            // `{ [k]: v }`
                            name = "[string]".into();
                        }
                    }
                    if !owned {
                        self.script_field(index, name, None, value, entry);
                    }
                }
                // Later spreads win.
                bases.reverse();
            }
            _ => {
                if self.kind(self.up(id)) == Kind::Type {
                    vars = self.vars_around(id);
                }
                let op = tree.node(id).op;
                for base in tree.with_role(id, Role::Base) {
                    // `implements` promises, it gives nothing.
                    if self.kind(base) == Kind::Type {
                        if op == Op::Struct {
                            continue;
                        }
                        bases.push(self.script_type(base));
                    } else {
                        bases.push(self.ex(base));
                    }
                }
                if let Some(ty) = tree.child(id, Role::Type) {
                    more.alias = Some(self.script_type(ty));
                }
                if let Some(body) = tree.child(id, Role::Body) {
                    if op == Op::Alias {
                        let ty = types::parse(self.slice(body));
                        if matches!(ty, Ts::Mapped(..)) {
                            let base = tree.node(body).start as usize;
                            more.alias = Some(self.lower(body, Some(base), &ty));
                        }
                    }
                    let parts: Vec<_> = tree.children(body).filter(|p| self.kind(*p) == Kind::Type).collect();
                    for part in parts {
                        // `[key: string]: T`
                        let text = self.slice(part);
                        let Some(shut) = text.find("]:").map(|i| i + 2).or_else(|| text.find("]?:").map(|i| i + 3)) else {
                            continue;
                        };
                        let key = if text[..shut].contains("number") { "[number]" } else { "[string]" };
                        let body = types::parse(text[shut..].trim_end_matches(';'));
                        let base = tree.node(part).start as usize + shut;
                        let ty = self.lower(part, Some(base), &body);
                        self.script_field(index, key.into(), Some(ty), NONE, part);
                    }
                }
            }
        }
        let class = &mut self.unit.classes[index as usize];
        class.bases.extend(bases);
        class.vars = vars;
        self.script.out.classes.push(more);
    }

    fn script_exports(&mut self) {
        let tree = self.tree;
        let mut found: Vec<_> = self
            .binds
            .keys()
            .filter(|(scope, _)| *scope == 0 || self.namespace(*scope))
            .copied()
            .collect();
        found.sort_unstable();
        let found_at_top: HashSet<Name> = found.iter().filter(|f| f.0 == 0).map(|f| tree.text(f.1).into()).collect();
        for (scope, sym) in found {
            let prefix = self.space(scope);
            let name: Name = if prefix.is_empty() {
                tree.text(sym).into()
            } else {
                format!("{prefix}.{}", tree.text(sym)).into()
            };
            let binds = self.binds[&(scope, sym)].clone();
            let (named, values): (Vec<_>, Vec<_>) = binds.into_iter().partition(|b| {
                b.path.is_empty() && matches!(b.src, Src::Is(Ex::Class(_) | Ex::Function(_) | Ex::Import(..)))
            });
            for bind in named {
                if let Src::Is(ex) = bind.src {
                    self.unit.exports.push((name.clone(), ex));
                }
            }
            if !values.is_empty() {
                let equals = &*name == "default"
                    && values.first().is_some_and(|b| {
                        let text = self.slice(b.stmt);
                        text.strip_prefix("export").is_some_and(|t| t.trim_start().starts_with('='))
                    });
                let mut ex = self.settle(&values);
                if let (true, Some(v)) = (&*name == "default", tree.child(values[0].stmt, Role::Value)) {
                    // Every meaning of the name goes out.
                    if self.kind(v) == Kind::Name && found_at_top.contains(&self.name_of(v)) {
                        ex = Ex::Name(self.name_of(v));
                    }
                }
                self.unit.exports.push((if equals { "=".into() } else { name }, ex));
            }
        }
        for (name, value) in std::mem::take(&mut self.script.exported) {
            let ex = self.ex(value);
            self.unit.exports.push((name, ex));
        }
        let mut modular = !self.unit.exports.is_empty() && self.unit.exports.iter().any(|e| &*e.0 == "=" || &*e.0 == "default");
        for id in 0..tree.nodes.len() as NodeId {
            let node = tree.node(id);
            let top = self.scope[id as usize] == 0 && self.inside[id as usize] == NONE;
            match node.kind {
                Kind::Function | Kind::Class if node.is(flag::DEFAULT) && top => {
                    let ex = match (self.class_of.get(&id), self.fn_of.get(&id)) {
                        (Some(c), _) => Ex::Class(*c),
                        (_, Some(f)) => Ex::Function(*f),
                        _ => continue,
                    };
                    self.unit.exports.push(("default".into(), ex));
                    modular = true;
                }
                Kind::ScopeDecl => {
                    modular |= top;
                    let prefix = self.space(self.scope[id as usize]);
                    let entries: Vec<_> = tree.children(id).filter(|e| self.kind(*e) == Kind::Entry).collect();
                    for entry in entries {
                        let Some(value) = tree.child(entry, Role::Value) else { continue };
                        let mut name = self.name_of(entry);
                        if !prefix.is_empty() {
                            name = format!("{prefix}.{name}").into();
                        }
                        // Both meanings of the name go out.
                        self.unit.exports.push((name, Ex::Name(self.name_of(value))));
                    }
                }
                Kind::Import => modular = true,
                Kind::Let | Kind::Function | Kind::Class if top && node.role == Role::Child && !modular => {
                    modular = self.slice(id).starts_with("export") || node.is(flag::PRIVATE);
                }
                Kind::Name if !modular => modular = tree.name(id) == "exports" && node.role == Role::Object,
                _ => {}
            }
        }
        self.script.out.global = !modular;
    }

    /// Functions whose name is used for something else than a call.
    fn script_escapes(&mut self) {
        let tree = self.tree;
        let mut out: HashSet<u32> = HashSet::new();
        let mut names: HashMap<Name, Vec<u32>> = HashMap::new();
        for (i, f) in self.unit.functions.iter().enumerate() {
            names.entry(f.name.clone()).or_default().push(i as u32);
            let node = tree.node(f.node);
            let called = node.role == Role::Callee;
            let bound = matches!(self.kind(self.up(f.node)), Kind::Let) && node.role == Role::Value;
            if node.is(flag::LAMBDA) && !called && !bound {
                out.insert(i as u32);
            }
        }
        for id in 0..tree.nodes.len() as NodeId {
            let node = tree.node(id);
            if matches!(node.kind, Kind::Name | Kind::Member) && !matches!(node.role, Role::Callee | Role::Target) {
                if let Some(list) = names.get(tree.name(id)) {
                    out.extend(list);
                }
            }
        }
        for f in out {
            self.script.out.functions[f as usize].escapes = true;
        }
    }

    // JSDoc.

    /// The `/** … */` right before `id`, or before what holds it.
    fn js_doc(&self, id: NodeId) -> Option<&str> {
        if self.unit.library {
            return None;
        }
        let mut at = id;
        for _ in 0..3 {
            let start = self.tree.node(at).start as usize;
            let before = self.source.get(..start)?.trim_end();
            if before.ends_with("*/") {
                let open = before.rfind("/*")?;
                // `/**/` holds nothing.
                return before[open..].starts_with("/**").then(|| before.get(open + 3..before.len() - 2)).flatten();
            }
            let up = self.up(at);
            let held = up != NONE
                && self.tree.node(at).role == Role::Value
                && matches!(self.kind(up), Kind::Let | Kind::Assign | Kind::Entry | Kind::Return);
            if !held {
                // `const` between the comment and a lone declarator.
                let word = before.rsplit(char::is_whitespace).next().unwrap_or("");
                if self.kind(at) == Kind::Let && matches!(word, "const" | "let" | "var") {
                    let before = before[..before.len() - word.len()].trim_end();
                    let open = before.ends_with("*/").then(|| before.rfind("/**")).flatten()?;
                    return before.get(open + 3..before.len() - 2);
                }
                return None;
            }
            at = up;
        }
        None
    }

    fn doc_type(&mut self, id: NodeId) -> Option<Ex> {
        let doc = self.js_doc(id)?;
        let at = doc.find("@type ").or_else(|| doc.find("@type{"))?;
        let (text, _) = braces(&doc[at + 5..])?;
        let text = text.to_owned();
        Some(self.doc_lower(id, &text))
    }

    fn doc_lower(&mut self, at: NodeId, text: &str) -> Ex {
        let text = text.replace('*', " ");
        let ty = types::parse(&text);
        let around = std::mem::replace(&mut self.script.doc, text);
        let ex = self.lower(at, None, &ty);
        self.script.doc = around;
        ex
    }

    /// `{ a: T, b?: U }` in a comment: a class without a node.
    fn doc_object(&mut self, at: NodeId, offset: usize) -> Option<Ex> {
        let text = self.script.doc.get(offset..)?.to_owned();
        let (inner, _) = braces(&text)?;
        let class = self.new_class(at, "".into(), Op::Interface, None);
        self.script.written.insert(class, String::new());
        for member in members(inner) {
            let Some(end) = member.find([':', '(', '[']) else { continue };
            let (name, ty) = match member.as_bytes()[end] {
                b':' => (member[..end].trim().trim_end_matches('?').trim_matches(['"', '\'']), member[end + 1..].to_owned()),
                b'(' => {
                    let Some((args, ret)) = member[end..].rsplit_once("):") else { continue };
                    (member[..end].trim(), format!("{args}) => {ret}"))
                }
                _ => {
                    let Some((key, ty)) = member.split_once("]:") else { continue };
                    (if key.contains("number") { "[number]" } else { "[string]" }, ty.to_owned())
                }
            };
            let ty = self.doc_lower(at, &ty);
            self.unit.classes[class as usize].fields.push((name.trim_start_matches("readonly ").into(), ty));
        }
        Some(Ex::Inst(Ex::Class(class).into(), Arc::new([])))
    }

    /// `@typedef {T} Name` and `@callback Name` are types of the file.
    fn doc_types(&mut self) {
        if self.unit.library {
            return;
        }
        let source = self.source;
        for doc in source.split("/**").skip(1).filter_map(|d| d.split_once("*/")).map(|d| d.0) {
            let mut starts: Vec<usize> = doc.match_indices("@typedef").chain(doc.match_indices("@callback")).map(|m| m.0).collect();
            starts.sort_unstable();
            for (i, start) in starts.iter().enumerate() {
                let part = &doc[*start..starts.get(i + 1).copied().unwrap_or(doc.len())];
                let first = |text: &str| -> String { text.trim_start().chars().take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '$')).collect() };
                let (name, text) = if let Some(rest) = part.strip_prefix("@callback") {
                    let args: Vec<String> = doc_params(rest).map(|(ty, name, may)| format!("{}{}: {ty}", name, if may { "?" } else { "" })).collect();
                    (first(rest), format!("({}) => {}", args.join(", "), doc_return(rest).unwrap_or("any".into())))
                } else {
                    let rest = &part["@typedef".len()..];
                    let (ty, rest) = braces(rest).unwrap_or(("Object", rest));
                    let ty = if plain_object(ty) { doc_shape(rest.split("@prop").skip(1), "") } else { None }.unwrap_or(ty.to_owned());
                    (first(rest), ty)
                };
                if name.is_empty() {
                    continue;
                }
                let class = self.new_class(0, name.as_str().into(), Op::Alias, None);
                self.script.written.insert(class, text);
                self.unit.exports.push((name.as_str().into(), Ex::Class(class)));
            }
        }
    }

    // Types.

    fn script_type(&mut self, id: NodeId) -> Ex {
        let ty = types::parse(self.slice(id));
        let base = self.tree.node(id).start as usize;
        self.lower(id, Some(base), &ty)
    }

    /// `base`: where the text of the type starts in the file, if it does.
    fn lower(&mut self, at: NodeId, base: Option<usize>, ty: &Ts) -> Ex {
        let depth = self.script.binders.len();
        let ex = stacker::maybe_grow(64 * 1024, 1024 * 1024, || self.lowered(at, base, ty));
        if matches!(ty, Ts::Mapped(..) | Ts::Function(..) | Ts::Builds(..) | Ts::Cond(_)) {
            self.script.binders.truncate(depth);
        }
        ex
    }

    fn lowered(&mut self, at: NodeId, base: Option<usize>, ty: &Ts) -> Ex {
        let global = |name: &str| Ex::Import("".into(), Some(name.into()));
        match ty {
            Ts::Unknown => Ex::Unknown,
            Ts::Text(text) => Ex::Exact(Op::Str, text.as_str().into()),
            Ts::Number => Ex::Lit(Op::Int),
            Ts::Template => Ex::Lit(Op::Str),
            Ts::Array(of) => Ex::Inst(global("Array").into(), vec![self.lower(at, base, of)].into()),
            Ts::Tuple(parts) => Ex::Tuple(self.lower_all(at, base, parts)),
            Ts::Rest(of) => Ex::Rel(Rel::Rest, vec![self.lower(at, base, of)].into()),
            Ts::Or(parts) => {
                let parts = self.lower_all(at, base, parts);
                // A long list of words is a string.
                if parts.len() > 16 && parts.iter().all(|p| matches!(p, Ex::Exact(Op::Str, _))) {
                    return Ex::Rel(Rel::Keyof, parts);
                }
                if parts.len() == 1 { parts[0].clone() } else { Ex::Or(parts) }
            }
            Ts::And(parts) => Ex::And(self.lower_all(at, base, parts)),
            Ts::Function(vars, params, ret) | Ts::Builds(vars, params, ret) => {
                self.bind_vars(at, base, vars);
                let params = self.lower_all(at, base, params);
                let ret = self.lower(at, base, ret);
                let ex = Ex::Callable(params, ret.into());
                if matches!(ty, Ts::Builds(..)) {
                    Ex::Rel(Rel::Builds, vec![ex].into())
                } else {
                    ex
                }
            }
            Ts::Object(offset) if base.is_none() => self.doc_object(at, *offset).unwrap_or(Ex::Unknown),
            Ts::Object(offset) => {
                let class = base.and_then(|b| self.script.shapes.get(&((b + offset) as u32)).copied());
                match class {
                    Some(c) => {
                        let node = self.unit.classes[c as usize].node;
                        let vars = self.vars_around(node);
                        self.script.around.insert(c, self.script.binders.clone());
                        Ex::Inst(Ex::Class(c).into(), vars.into_iter().map(Ex::Var).collect())
                    }
                    None => Ex::Unknown,
                }
            }
            Ts::Mapped(name, keys, body) => {
                let keys = self.lower(at, base, keys);
                let id = self.binder(at, name);
                let body = self.lower(at, base, body);
                Ex::Rel(Rel::Mapped, vec![Ex::Var(id), keys, body].into())
            }
            Ts::Keyof(of) => Ex::Rel(Rel::Keyof, vec![self.lower(at, base, of)].into()),
            Ts::TypeOf(name) => {
                let mut parts = name.split('.');
                let first = parts.next().unwrap_or("");
                let mut ex = if first == "globalThis" {
                    Ex::Import("".into(), None)
                } else if first == "this" {
                    self.this_at(at)
                } else {
                    self.word_at(at, first, false)
                };
                for part in parts {
                    ex = Ex::Member(ex.into(), part.into());
                }
                Ex::Rel(Rel::TypeOf, vec![ex].into())
            }
            Ts::At(of, key) => {
                let parts = [&**of, &**key].map(|t| self.lower(at, base, t));
                Ex::Rel(Rel::At, parts.into())
            }
            Ts::Cond(parts) => {
                let names: Vec<String> = self.slice(at).split("infer ").skip(1).map(|t| t.chars().take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$').collect()).collect();
                for name in names {
                    let id = self.inferred(&name);
                    if self.script.binders.iter().all(|b| b.1 != id) {
                        self.script.binders.push((name, id));
                    }
                }
                Ex::Rel(Rel::Cond, self.lower_all(at, base, &parts[..]))
            }
            Ts::Is(of) => Ex::Rel(Rel::Guard, vec![self.lower(at, base, of)].into()),
            Ts::Infer(name) => Ex::Var(self.inferred(name)),
            Ts::Import(module, name, args) => {
                self.unit.uses.push(module.as_str().into());
                let mut parts = name.split('.').filter(|p| !p.is_empty());
                let mut ex = Ex::Import(module.as_str().into(), parts.next().map(Into::into));
                for part in parts {
                    ex = Ex::Member(ex.into(), part.into());
                }
                Ex::Inst(ex.into(), self.lower_all(at, base, args))
            }
            Ts::Name(name, args) => {
                match name.as_str() {
                    "string" | "String" => return Ex::Lit(Op::Str),
                    "number" | "Number" => return Ex::Lit(Op::Int),
                    "boolean" | "Boolean" | "true" | "false" => return Ex::Lit(Op::Bool),
                    "any" | "unknown" | "object" | "Object" => return Ex::Unknown,
                    "void" | "undefined" | "null" | "never" => return Ex::Lit(Op::Null),
                    "bigint" => return Ex::Inst(global("BigInt").into(), Arc::new([])),
                    "symbol" => return Ex::Inst(global("Symbol").into(), Arc::new([])),
                    "this" => return Ex::Var("this".into()),
                    "const" => return Ex::Unknown,
                    _ => {}
                }
                if args.is_empty() {
                    if let Some(var) = self.script_var(at, name) {
                        return Ex::Var(var);
                    }
                }
                let mut parts = name.split('.');
                let first = parts.next().unwrap_or("");
                let mut ex = self.word_at(at, first, true);
                for part in parts {
                    ex = Ex::Member(ex.into(), part.into());
                }
                Ex::Inst(ex.into(), self.lower_all(at, base, args))
            }
        }
    }

    fn lower_all(&mut self, at: NodeId, base: Option<usize>, types: &[Ts]) -> Arc<[Ex]> {
        types.iter().map(|t| self.lower(at, base, t)).collect()
    }

    /// `infer T`, one name for the file: the object types around it are read apart.
    fn inferred(&self, name: &str) -> Name {
        format!("{name}\0i\0{}", self.unit.path).into()
    }

    fn binder(&mut self, at: NodeId, name: &str) -> Name {
        if let Some(found) = self.script.binders.iter().rev().find(|(n, _)| n == name) {
            return found.1.clone();
        }
        let id: Name = format!("{name}\0t{}:{at}\0{}", self.script.binders.len(), self.unit.path).into();
        self.script.binders.push((name.to_owned(), id.clone()));
        id
    }

    fn bind_vars(&mut self, at: NodeId, base: Option<usize>, vars: &[Var]) {
        for var in vars {
            let id = self.binder(at, &var.name);
            let bound = var.bound.as_ref().map_or(Ex::Unknown, |t| self.lower(at, base, t));
            let default = var.default.as_ref().map_or(Ex::Unknown, |t| self.lower(at, base, t));
            self.unit.bounds.push(Bound { name: id, ex: bound, default });
        }
    }

    /// What the word `name` means at `at`, as a type or as a value.
    fn word_at(&mut self, at: NodeId, name: &str, types: bool) -> Ex {
        match self.tree.strings.iter().position(|s| s == name) {
            Some(sym) => self.script_lookup(at, sym as Sym, types),
            None => self.js_outside(at, name.into()),
        }
    }

    // Names.

    /// A name this file does not bind.
    fn js_outside(&self, at: NodeId, name: Name) -> Ex {
        let space = self.space(at);
        if space.is_empty() {
            Ex::Name(name)
        } else {
            Ex::Rel(Rel::Within, vec![Ex::Exact(Op::Str, space.into()), Ex::Name(name)].into())
        }
    }

    fn script_lookup(&mut self, at: NodeId, sym: Sym, types: bool) -> Ex {
        let tree = self.tree;
        let here = self.inside[at as usize];
        let mut scope = if self.is_scope(at) && self.kind(at) != Kind::Module { at } else { self.scope[at as usize] };
        loop {
            let list = self.binds.get(&(scope, sym));
            if list.is_some_and(|l| !sci_uast::fuel::burn(l.len() as u64 / 8)) {
                return Ex::Unknown;
            }
            let binds = list.map(|list| {
                list.iter()
                    .filter(|b| match &b.src {
                        Src::Is(ex) if b.path.is_empty() => is_type(ex, &self.unit) != Some(!types),
                        _ => !types,
                    })
                    .cloned()
                    .collect::<Vec<_>>()
            });
            if let Some(binds) = binds.filter(|b| !b.is_empty()) {
                let declared = binds.iter().all(|b| {
                    b.path.is_empty() && matches!(b.src, Src::Is(Ex::Class(_) | Ex::Function(_) | Ex::Import(..)))
                });
                if scope == 0 || self.namespace(scope) {
                    if declared || here != NONE || binds.len() == 1 {
                        let space = self.space(scope);
                        let name = tree.text(sym);
                        return Ex::Name(if space.is_empty() { name.into() } else { format!("{space}.{name}").into() });
                    }
                }
                if declared {
                    return or(binds.iter().filter_map(|b| match &b.src {
                        Src::Is(ex) => Some(ex.clone()),
                        _ => None,
                    }).collect());
                }
                let local = self.fn_of.get(&scope).copied().unwrap_or(self.inside[scope as usize]) == here;
                let reaching = if local { self.reaching(&binds, at) } else { binds };
                return self.settle(&reaching);
            }
            if scope == 0 {
                return self.js_outside(at, tree.text(sym).into());
            }
            scope = self.scope[scope as usize];
        }
    }

    /// The value of a variable, from what may have been put in it.
    fn settle(&mut self, binds: &[Bind]) -> Ex {
        let ex = self.settled(binds);
        // `const f: F = () => …`, `const f = (() => …) as F`
        let one = binds.iter().all(|b| b.stmt == binds[0].stmt && b.path.is_empty());
        let value = self.tree.child(binds[0].stmt, Role::Value).filter(|_| self.kind(binds[0].stmt) == Kind::Let);
        if let (true, Some(mut v)) = (one, value) {
            while self.kind(v) == Kind::Cast {
                let Some(inner) = self.tree.child(v, Role::Value) else { break };
                v = inner;
            }
            if let Some(f) = self.fn_of.get(&v).copied().filter(|f| ex != Ex::Function(*f)) {
                return Ex::Rel(Rel::Held, vec![ex, Ex::Function(f)].into());
            }
        }
        ex
    }

    fn settled(&mut self, binds: &[Bind]) -> Ex {
        if let Some(typed) = binds.iter().find(|b| matches!(b.src, Src::Written(_))) {
            let typed = typed.clone();
            return self.local(&typed);
        }
        let mut order: Vec<&Bind> = binds.iter().collect();
        order.sort_by_key(|b| b.stmt);
        if let (false, Some(first)) = (self.script.js, order.first()) {
            // The type of a variable is the type of what it starts with.
            if let (Kind::Let, Src::Value(v)) = (self.kind(first.stmt), &first.src) {
                let empty = match self.kind(*v) {
                    Kind::Literal => matches!(self.tree.node(*v).op, Op::Null | Op::Undefined),
                    Kind::List | Kind::Map => self.tree.children(*v).next().is_none(),
                    _ => false,
                };
                if !empty || binds.len() == 1 {
                    let first = (*first).clone();
                    return self.local(&first);
                }
            }
        }
        if binds.len() > 12 {
            return Ex::Unknown;
        }
        let mut parts = Vec::new();
        for bind in binds {
            let ex = self.local(bind);
            if !parts.contains(&ex) {
                parts.push(ex);
            }
        }
        self.held(parts)
    }

    fn local(&mut self, bind: &Bind) -> Ex {
        if let (Src::Is(ex), true) = (&bind.src, bind.path.is_empty()) {
            return ex.clone();
        }
        // One name is bound once by a statement: its path tells which.
        let mut key = 7u32;
        for step in &bind.path {
            let n = match step {
                Step::At(i) => u32::from(*i) + 1,
                Step::Field(name) => name.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ u32::from(b)),
                _ => 3,
            };
            key = key.wrapping_mul(1_000_003) ^ n;
        }
        if let Some(found) = self.script.locals.get(&(bind.stmt, key)) {
            return Ex::Local(*found);
        }
        if let (Src::Value(v), true) = (&bind.src, bind.path.is_empty()) {
            if matches!(self.kind(*v), Kind::Function | Kind::Class | Kind::Map | Kind::Import)
                || self.kind(*v) == Kind::Literal
            {
                return self.ex(*v);
            }
        }
        let index = self.script.out.locals.len() as u32;
        self.script.out.locals.push(Ex::Unknown);
        self.script.locals.insert((bind.stmt, key), index);
        let mut ex = match &bind.src {
            Src::Is(ex) => ex.clone(),
            Src::Value(v) => self.ex(*v),
            Src::Written(types) => types.first().map_or(Ex::Unknown, |t| self.script_type(*t)),
            _ => Ex::Unknown,
        };
        for step in &bind.path {
            ex = match step {
                Step::At(i) => Ex::Index(ex.into(), Some(*i)),
                Step::Field(name) => Ex::Member(ex.into(), name.clone()),
                _ => Ex::Elem(ex.into()),
            };
        }
        self.script.out.locals[index as usize] = ex;
        Ex::Local(index)
    }

    fn this_at(&mut self, id: NodeId) -> Ex {
        let Some((c, fixed)) = self.this_of(id) else {
            // `function (this: T)`
            let mut at = id;
            while at != NONE && (self.kind(at) != Kind::Function || self.arrow(at)) {
                at = self.up(at);
            }
            if at != NONE {
                let this = self.tree.with_role(at, Role::Param).find(|p| self.tree.name(*p) == "this");
                if let Some(ty) = this.and_then(|p| self.tree.child(p, Role::Type)) {
                    return self.script_type(ty);
                }
            }
            return Ex::Unknown;
        };
        if fixed {
            Ex::Class(c)
        } else {
            let node = self.unit.classes[c as usize].node;
            let vars: Vec<Ex> = self
                .tree
                .with_role(node, Role::TypeParam)
                .map(|t| Ex::Var(self.var_id(t, self.tree.name(t))))
                .collect();
            Ex::Inst(Ex::Class(c).into(), vars.into())
        }
    }

    // Narrowing.

    /// `ex` at `at`, given the tests that `at` has passed.
    fn narrow(&mut self, at: NodeId, mut ex: Ex) -> Ex {
        if self.unit.library {
            return ex;
        }
        let tree = self.tree;
        let key = self.slice(at).to_owned();
        if key.len() > 60 || matches!(ex, Ex::Function(_) | Ex::Class(_) | Ex::Import(..)) {
            return ex;
        }
        let mut found = Vec::new();
        let (mut child, mut up) = (at, self.up(at));
        while up != NONE && found.len() < 6 {
            let node = tree.node(up);
            let role = tree.node(child).role;
            let guard = match (node.kind, role) {
                (Kind::If, Role::Then) => tree.child(up, Role::Cond).map(|c| (c, true)),
                (Kind::If, Role::Else) => tree.child(up, Role::Cond).map(|c| (c, false)),
                (Kind::Binary, Role::Right) if node.op == Op::And => tree.child(up, Role::Left).map(|c| (c, true)),
                (Kind::Binary, Role::Right) if node.op == Op::Or => tree.child(up, Role::Left).map(|c| (c, false)),
                _ => None,
            };
            if let Some((cond, yes)) = guard {
                self.tests(cond, &key, yes, &mut found);
            }
            if let Some(exits) = self.script.exits.get(&up).cloned() {
                for exit in exits.into_iter().take_while(|e| *e < child) {
                    if let Some(cond) = tree.child(exit, Role::Cond) {
                        self.tests(cond, &key, false, &mut found);
                    }
                }
            }
            child = up;
            up = self.up(up);
        }
        // The outermost test ran first.
        for (test, yes, with) in found.into_iter().rev() {
            ex = Ex::Rel(Rel::Only(test, yes), vec![ex, with].into());
        }
        ex
    }

    fn tests(&mut self, cond: NodeId, key: &str, yes: bool, out: &mut Vec<(Test, bool, Ex)>) {
        let tree = self.tree;
        let node = *tree.node(cond);
        let kid = |role| tree.child(cond, role);
        if !self.slice(cond).contains(key) {
            return;
        }
        let same = |r: &Self, id: Option<NodeId>| {
            id.is_some_and(|i| matches!(r.kind(i), Kind::Name | Kind::Member | Kind::This) && r.slice(i) == key)
        };
        match (node.kind, node.op) {
            (Kind::Unary, Op::Not) => {
                if let Some(inner) = kid(Role::Value) {
                    self.tests(inner, key, !yes, out);
                }
            }
            (Kind::Binary, Op::And) if yes => {
                for side in [Role::Right, Role::Left].into_iter().filter_map(kid) {
                    self.tests(side, key, true, out);
                }
            }
            (Kind::Binary, Op::Or) if !yes => {
                for side in [Role::Right, Role::Left].into_iter().filter_map(kid) {
                    self.tests(side, key, false, out);
                }
            }
            (Kind::Binary, Op::InstanceOf) if same(self, kid(Role::Left)) => {
                if let Some(right) = kid(Role::Right) {
                    let class = self.ex(right);
                    out.push((Test::Instance, yes, class));
                }
            }
            (Kind::Binary, Op::In) if same(self, kid(Role::Right)) => {
                if let Some(Ex::Exact(Op::Str, name)) = kid(Role::Left).map(|l| self.ex(l)) {
                    out.push((Test::Has, yes, Ex::Exact(Op::Str, name)));
                }
            }
            (Kind::Binary, Op::Eq | Op::Ne) => {
                let yes = yes == (node.op == Op::Eq);
                let (Some(left), Some(right)) = (kid(Role::Left), kid(Role::Right)) else { return };
                for (value, text) in [(left, right), (right, left)] {
                    if self.kind(text) != Kind::Literal || tree.node(text).op != Op::Str {
                        continue;
                    }
                    let with = Ex::Exact(Op::Str, tree.name(text).trim_matches(['"', '\'', '`']).into());
                    if self.kind(value) == Kind::Unary && tree.node(value).op == Op::TypeOf {
                        if same(self, tree.child(value, Role::Value)) {
                            out.push((Test::Kind, yes, with));
                        }
                    } else if self.kind(value) == Kind::Member && same(self, tree.child(value, Role::Object)) {
                        out.push((Test::Field(self.name_of(value)), yes, with));
                    }
                }
            }
            (Kind::Call, _) => {
                let args: Vec<_> = tree.with_role(cond, Role::Arg).collect();
                if let Some(i) = args.iter().position(|a| same(self, Some(*a))) {
                    if let Some(callee) = kid(Role::Callee) {
                        let callee = self.ex(callee);
                        out.push((Test::Call(i as u16), yes, callee));
                    }
                }
            }
            _ => {}
        }
    }

    // Values.

    /// The type the place of `id` asks for.
    fn context(&mut self, id: NodeId, depth: u32) -> Option<Ex> {
        let tree = self.tree;
        let up = self.up(id);
        if up == NONE || depth > 6 {
            return None;
        }
        let role = tree.node(id).role;
        match self.kind(up) {
            Kind::Call if role == Role::Arg && self.slice(up).starts_with('<') => {
                Some(Ex::Member(Ex::Want(self.call_of[&up], 0).into(), "children".into()))
            }
            Kind::Call if role == Role::Arg => {
                let i = tree.with_role(up, Role::Arg).position(|a| a == id)?;
                Some(Ex::Want(self.call_of[&up], i as u16))
            }
            Kind::NamedArg if self.kind(self.up(up)) == Kind::Call => {
                let call = self.up(up);
                Some(Ex::Member(Ex::Want(self.call_of[&call], 0).into(), self.name_of(up)))
            }
            Kind::Entry if role == Role::Value => {
                let of = self.context(self.up(up), depth + 1)?;
                let name = self.name_of(up);
                Some(Ex::Member(of.into(), name))
            }
            Kind::List => Some(Ex::Elem(self.context(up, depth + 1)?.into())),
            Kind::Let if role == Role::Value => match tree.child(up, Role::Type) {
                Some(ty) => Some(self.script_type(ty)),
                None => self.doc_type(up),
            },
            Kind::Assign if role == Role::Value => {
                let target = tree.child(up, Role::Target)?;
                match self.kind(target) {
                    Kind::Name | Kind::Member => Some(self.ex(target)),
                    _ => None,
                }
            }
            Kind::Param if role == Role::Default => tree.child(up, Role::Type).map(|t| self.script_type(t)),
            Kind::Cast if role == Role::Value => {
                let ty = tree.child(up, Role::Type)?;
                (tree.name(ty) != "const").then(|| self.script_type(ty))
            }
            Kind::If if role != Role::Cond => self.context(up, depth + 1),
            Kind::Binary if role == Role::Right => self.context(up, depth + 1),
            Kind::Return => {
                let f = self.inside[up as usize];
                if f == NONE {
                    return None;
                }
                let node = self.unit.functions[f as usize].node;
                let ret = match tree.child(node, Role::Type) {
                    Some(ty) => self.script_type(ty),
                    None => Ex::Call(self.context(node, depth + 1)?.into(), Arc::new([]), false),
                };
                Some(if tree.node(node).is(flag::ASYNC) { Ex::Await(ret.into()) } else { ret })
            }
            _ => None,
        }
    }

    fn script_call(&mut self, id: NodeId) -> (Ex, Arc<[Arg]>) {
        let tree = self.tree;
        let node = tree.node(id);
        let callee = tree.child(id, Role::Callee);
        let mut ex = match callee {
            Some(c) if node.is(flag::MACRO) && self.kind(c) == Kind::Name => {
                // `<div>`
                let name = tree.name(c);
                if name == "Fragment" {
                    Ex::Import("react".into(), Some(name.into()))
                } else {
                    Ex::Import("JSX".into(), Some(format!("IntrinsicElements.{name}").into()))
                }
            }
            Some(c) => self.ex(c),
            None => Ex::Unknown,
        };
        let types: Vec<Ex> = tree.with_role(id, Role::Type).map(|t| self.script_type(t)).collect();
        if !types.is_empty() {
            ex = Ex::Given(ex.into(), types.into());
        }
        let args: Vec<_> = tree.with_role(id, Role::Arg).take(MAX_ARGS).collect();
        let args = args
            .into_iter()
            .map(|a| match self.kind(a) {
                Kind::NamedArg => Arg {
                    name: Some(self.name_of(a)),
                    value: tree.child(a, Role::Value).map_or(Ex::Unknown, |v| self.ex(v)),
                },
                Kind::Spread => Arg {
                    name: Some("*".into()),
                    value: tree.child(a, Role::Value).map_or(Ex::Unknown, |v| self.ex(v)),
                },
                _ => Arg { name: None, value: self.ex(a) },
            })
            .collect();
        (ex, args)
    }

    pub(super) fn script_value(&mut self, id: NodeId) -> Option<Ex> {
        let tree = self.tree;
        let node = *tree.node(id);
        let kid = |role| tree.child(id, role);
        let side = |r: &mut Self, role| tree.child(id, role).map_or(Ex::Unknown, |s| r.ex(s));
        Some(match node.kind {
            Kind::Name => {
                let ex = self.script_lookup(id, node.sym, false);
                self.narrow(id, ex)
            }
            Kind::This => self.this_at(id),
            Kind::Super => match self.this_of(id) {
                Some((c, fixed)) => Ex::Super(c * 2 + u32::from(fixed)),
                None => Ex::Unknown,
            },
            Kind::Literal => match node.op {
                Op::Str => Ex::Exact(Op::Str, tree.name(id).trim_matches(['"', '\'', '`']).into()),
                Op::Regex => Ex::Inst(Ex::Import("".into(), Some("RegExp".into())).into(), Arc::new([])),
                op => Ex::Lit(op),
            },
            Kind::Map | Kind::Class if self.class_of.contains_key(&id) => {
                let class = Ex::Class(self.class_of[&id]);
                if node.kind == Kind::Class {
                    return Some(class);
                }
                let vars = self.vars_around(id);
                Ex::Inst(class.into(), vars.into_iter().map(Ex::Var).collect())
            }
            Kind::Function => match self.class_of.get(&id) {
                Some(c) => Ex::Class(*c),
                None => Ex::Function(self.fn_of[&id]),
            },
            Kind::Import => {
                let module = Ex::Import(self.specifier(id), None);
                let lazy = self.slice(id).starts_with("import");
                if lazy {
                    Ex::Inst(Ex::Import("".into(), Some("Promise".into())).into(), vec![module].into())
                } else {
                    module
                }
            }
            Kind::Member => {
                let object = kid(Role::Object).map_or(Ex::Unknown, |o| self.ex(o));
                let ex = Ex::Member(object.into(), self.name_of(id));
                self.narrow(id, ex)
            }
            Kind::Index => {
                let object = side(self, Role::Object);
                let Some(index) = kid(Role::Index) else { return Some(object) };
                if self.kind(index) == Kind::Type {
                    let types: Vec<Ex> = tree.with_role(id, Role::Index).map(|t| self.script_type(t)).collect();
                    return Some(Ex::Given(object.into(), types.into()));
                }
                let at = tree.node(index);
                match (at.kind, at.op) {
                    (Kind::Literal, Op::Int) => Ex::Index(object.into(), tree.text(at.sym).parse().ok()),
                    (Kind::Literal, Op::Str) => {
                        let name = tree.name(index).trim_matches(['"', '\'', '`']);
                        Ex::Member(object.into(), name.into())
                    }
                    // `o[key]`, `key` being also the name of a member declared `[key]: …`
                    (Kind::Name | Kind::Member, _) => {
                        let key = Ex::Exact(Op::Str, format!("[{}]", self.slice(index)).into());
                        Ex::Rel(Rel::At, vec![object, self.ex(index), key].into())
                    }
                    _ => Ex::Rel(Rel::At, vec![object, self.ex(index)].into()),
                }
            }
            Kind::Call => {
                let (callee, args) = self.script_call(id);
                Ex::Call(callee.into(), args, node.is(flag::NEW))
            }
            Kind::Binary => match node.op {
                Op::Add => Ex::Op(Op::Add, side(self, Role::Left).into(), side(self, Role::Right).into()),
                Op::And | Op::Comma => side(self, Role::Right),
                Op::Or | Op::Nullish => {
                    let left = side(self, Role::Left);
                    let right = side(self, Role::Right);
                    if left == right { left } else { or(vec![Ex::Unwrap(left.into()), right]) }
                }
                Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge | Op::In | Op::InstanceOf => Ex::Lit(Op::Bool),
                _ => Ex::Lit(Op::Int),
            },
            Kind::Unary => match node.op {
                Op::Not => Ex::Lit(Op::Bool),
                Op::TypeOf => Ex::Lit(Op::Str),
                Op::Void => Ex::Lit(Op::Undefined),
                Op::Neg | Op::Pos | Op::BitNot => Ex::Lit(Op::Int),
                // `for (k in o)`
                Op::In => Ex::Seq(Op::ListOf, vec![Ex::Lit(Op::Str)].into()),
                Op::Await => Ex::Await(side(self, Role::Value).into()),
                Op::NonNull => Ex::Unwrap(side(self, Role::Value).into()),
                _ => side(self, Role::Value),
            },
            Kind::Delete => Ex::Lit(Op::Bool),
            Kind::Assign => match node.op {
                Op::None | Op::Nullish | Op::Or | Op::And => side(self, Role::Value),
                Op::Add => kid(Role::Target).map_or(Ex::Unknown, |t| self.ex(t)),
                _ => Ex::Lit(Op::Int),
            },
            Kind::List => {
                let kids: Vec<_> = tree.children(id).collect();
                if kids.len() > 12 {
                    let of = self.common(&kids);
                    return Some(Ex::Seq(Op::ListOf, vec![of].into()));
                }
                let kids = kids.into_iter().map(|k| {
                    if self.kind(k) == Kind::Spread {
                        let of = tree.child(k, Role::Value).map_or(Ex::Unknown, |v| self.ex(v));
                        Ex::Rel(Rel::Rest, vec![of].into())
                    } else {
                        self.ex(k)
                    }
                });
                Ex::Tuple(kids.collect())
            }
            Kind::Cast => {
                let Some(ty) = kid(Role::Type) else { return Some(Ex::Unknown) };
                let value = kid(Role::Value);
                let between = value.map_or("", |v| {
                    let (from, to) = (tree.node(v).end as usize, tree.node(ty).start as usize);
                    self.source.get(from..to).unwrap_or("")
                });
                if tree.name(ty) == "const" || between.contains("satisfies") {
                    return Some(side(self, Role::Value));
                }
                self.script_type(ty)
            }
            Kind::Yield | Kind::YieldFrom => Ex::Unknown,
            _ => return None,
        })
    }
}

/// `{…}` at the start of `text`, and what follows.
fn braces(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    if !text.starts_with('{') {
        return None;
    }
    let mut depth = 0;
    for (i, c) in text.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&text[1..i], &text[i + 1..]));
                }
            }
            _ => {}
        }
    }
    None
}

/// `a: T` … of an object type.
fn members(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let (mut depth, mut start, mut last) = (0i32, 0, ' ');
    for (i, c) in text.char_indices() {
        match c {
            '{' | '(' | '[' | '<' => depth += 1,
            '>' if last == '=' => {}
            '}' | ')' | ']' | '>' => depth -= 1,
            ',' | ';' | '\n' if depth == 0 => {
                let next = text[i + 1..].lines().next().unwrap_or("").split(':').next().unwrap_or("").trim();
                let named = |n: &str| !n.is_empty() && n.trim_end_matches('?').chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'));
                if c != '\n' || named(next) {
                    found.push(&text[start..i]);
                    start = i + 1;
                }
            }
            _ => {}
        }
        last = c;
    }
    found.push(&text[start..]);
    found
}

fn plain_object(ty: &str) -> bool {
    matches!(ty.trim(), "object" | "Object")
}

/// `{T} [name=x] …`: the type, the name, whether it may be left out.
fn doc_named(part: &str) -> Option<(&str, &str, bool)> {
    let (ty, rest) = braces(part.trim_start_matches(|c: char| c.is_alphabetic()))?;
    let word: &str = rest.split_whitespace().next().unwrap_or("");
    let bare = word.trim_start_matches('[').split(['=', ']']).next().unwrap_or("");
    Some((ty.trim_end().trim_end_matches('='), bare, word.starts_with('[') || ty.trim_end().ends_with('=')))
}

fn doc_params(doc: &str) -> impl Iterator<Item = (&str, &str, bool)> {
    doc.split("@param").skip(1).filter_map(doc_named).filter(|p| !p.1.contains('.'))
}

/// The object type told by the lines `{T} of.name`.
fn doc_shape<'t>(parts: impl Iterator<Item = &'t str>, of: &str) -> Option<String> {
    let told: Vec<_> = parts
        .filter_map(doc_named)
        .filter_map(|(ty, name, may)| Some((ty, name.strip_prefix(of)?, may)))
        .filter(|p| !p.1.is_empty() && !p.1.contains(['.', '[']))
        .map(|(ty, name, may)| format!("{name}{}: {ty}", if may { "?" } else { "" }))
        .collect();
    (!told.is_empty()).then(|| format!("{{ {} }}", told.join("; ")))
}

/// The type of parameter `name`, or of the `at`-th one, and whether it may be left out.
fn doc_param(doc: &str, name: &str, at: usize, names: &[&str]) -> Option<(String, bool)> {
    let named = doc_params(doc).find(|p| p.1 == name && !name.is_empty());
    // `{ a, b }` has no name: its place tells.
    let placed = || doc_params(doc).nth(at).filter(|p| name.is_empty() && !names.contains(&p.1));
    let (ty, bare, may) = named.or_else(placed)?;
    let shape = plain_object(ty).then(|| doc_shape(doc.split("@param").skip(1), &format!("{bare}."))).flatten();
    Some((shape.unwrap_or(ty.to_owned()), may))
}

fn doc_return(doc: &str) -> Option<String> {
    let at = doc.find("@return")?;
    let rest = doc[at + 7..].trim_start_matches('s');
    braces(rest).map(|(ty, _)| ty.to_owned())
}
