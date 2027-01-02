//! One Java or Kotlin file: its classes, its functions, its calls, and every
//! value on which a call is made, in the words of [`super::form`].
use super::form::*;
use crate::unit::{self, CallSite, ClassDecl, FnDecl, Name, Owner, ParamDecl, Receiver, Unit};
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, Tree, NONE};
use std::sync::Arc;

/// What the place of a value asks for.
#[derive(Clone)]
struct Want {
    passed: Option<(u32, u16)>,
    ty: Type,
}

const ANY: Want = Want { passed: None, ty: Type::No };

#[derive(Clone, Copy)]
enum Bind {
    Var(u32),
    Function(u32),
}

#[derive(Default)]
struct Frame {
    names: Vec<(Name, Bind)>,
    /// Fields of the class whose body this is: they hide what is around it.
    fields: Vec<Name>,
}

struct Reader<'t> {
    tree: &'t Tree,
    source: &'t str,
    kotlin: bool,
    unit: Unit,
    file: File,
    frames: Vec<Frame>,
    scope: u32,
    /// Class whose body is being read, and function.
    class: Option<u32>,
    function: Option<u32>,
    /// Type parameters in reach, and the names that no other ones have.
    params: Vec<(Name, Name)>,
    /// Text of the values known to be of a type, innermost last.
    casts: Vec<(String, Type)>,
    /// Names given to the lambdas around, with the functions they are.
    labels: Vec<(Name, u32)>,
}

pub fn read(tree: &Tree, source: &str, path: &str, library: bool) -> Unit {
    let mut r = Reader {
        tree,
        source,
        kotlin: tree.lang == Lang::Kotlin,
        unit: Unit::new(tree.lang, path, "", library),
        file: File::default(),
        frames: vec![Frame::default()],
        scope: 0,
        class: None,
        function: None,
        params: Vec::new(),
        casts: Vec::new(),
        labels: Vec::new(),
    };
    r.file.scopes.push(Scope { place: Place::File, up: NOWHERE, fixed: false, near: Vec::new() });
    if r.kotlin {
        r.unit.uses.push("kotlin".into());
    }
    for id in tree.children(0) {
        r.statement(id);
    }
    r.finish()
}

/// The words of a written type.
struct Text<'s> {
    rest: &'s str,
    depth: u32,
}

impl<'s> Text<'s> {
    fn eat(&mut self, word: &str) -> bool {
        self.rest = self.rest.trim_start();
        match self.rest.strip_prefix(word) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn word(&mut self) -> &'s str {
        self.rest = self.rest.trim_start();
        if let Some(end) = self.rest.strip_prefix('`').and_then(|r| r.find('`')) {
            let word = &self.rest[1..=end];
            self.rest = &self.rest[end + 2..];
            return word;
        }
        let end = self.rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).unwrap_or(self.rest.len());
        let word;
        (word, self.rest) = self.rest.split_at(end);
        word
    }

    /// A word that only qualifies the type behind it.
    fn skip(&mut self, words: &[&str]) {
        loop {
            let (before, word) = (self.rest, self.word());
            let more = self.rest.trim_start().starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '(' | '`'));
            if !words.contains(&word) || !more {
                self.rest = before;
                return;
            }
        }
    }
}

fn slot<T>(list: &[T]) -> u32 {
    list.len() as u32
}

impl Reader<'_> {
    fn finish(mut self) -> Unit {
        let bare = |name: &Name| unit::Ex::Name(name.clone());
        for import in &self.file.imports {
            self.unit.uses.push(import.path.clone());
            if import.star {
                self.unit.stars.push(import.path.clone());
            } else {
                let (module, name) = import.path.rsplit_once('.').unwrap_or(("", &import.path));
                self.unit.exports.push((import.name.clone(), unit::Ex::Import(module.into(), Some(name.into()))));
            }
        }
        for (i, class) in self.unit.classes.iter_mut().enumerate() {
            let around = class.outer.is_none_or(|o| self.file.classes[o as usize].scope == NOWHERE);
            if around && class.op != Op::Namespace && !class.name.is_empty() {
                self.unit.exports.push((class.name.clone(), unit::Ex::Class(i as u32)));
            }
            let named = self.file.classes[i].bases.iter().filter_map(|b| match b {
                Type::Named(_, parts) => parts.last().map(|p| bare(&p.0)),
                _ => None,
            });
            class.bases = named.collect();
        }
        for (i, f) in self.unit.functions.iter().enumerate() {
            if f.owner == Owner::None && f.outer.is_none() && !f.name.is_empty() {
                self.unit.exports.push((f.name.clone(), unit::Ex::Function(i as u32)));
            }
        }
        self.unit.jvm = Some(Box::new(self.file));
        self.unit
    }

    fn name(&self, id: NodeId) -> Name {
        self.tree.name(id).trim_matches('`').into()
    }

    fn text(&self, id: NodeId) -> &str {
        let n = self.tree.node(id);
        self.source.get(n.start as usize..n.end as usize).unwrap_or("")
    }

    fn all(&self, id: NodeId, role: Role) -> Vec<NodeId> {
        self.tree.with_role(id, role).collect()
    }

    // ----------------------------------------------------------------- types

    fn ty(&self, id: NodeId) -> Type {
        // A type that holds a class is written there and nowhere else.
        let mut text = Text { rest: self.tree.name(id), depth: 0 };
        self.spelled(&mut text)
    }

    fn typed(&self, id: NodeId) -> Type {
        self.tree.child(id, Role::Type).map_or(Type::No, |t| self.ty(t))
    }

    fn spelled(&self, t: &mut Text<'_>) -> Type {
        t.depth += 1;
        if t.depth > 60 {
            t.rest = "";
            return Type::No;
        }
        t.skip(&["suspend", "in", "out", "vararg", "noinline", "crossinline", "final"]);
        let mut out = if t.eat("?") {
            if t.eat("extends") || t.eat("super") {
                self.spelled(t)
            } else {
                Type::Any
            }
        } else if t.eat("*") {
            Type::Any
        } else if t.eat("(") {
            let parts = self.listed(t, ")");
            if self.kotlin && t.eat("->") {
                let ret = self.spelled(t);
                t.depth -= 1;
                return Type::Fun(parts.into(), ret.into(), false);
            }
            parts.into_iter().next().unwrap_or(Type::No)
        } else {
            self.path(t)
        };
        loop {
            if t.eat("[") {
                t.eat("]");
                out = Type::Array(out.into());
            } else if self.kotlin && t.eat("?") || t.eat("!!") {
            } else if t.eat("&") {
                let more = self.spelled(t);
                // `T & Any`
                out = if self.kotlin { out } else { Type::And(vec![out, more].into()) };
            } else if self.kotlin && t.eat(".(") {
                let mut parts = vec![out];
                parts.extend(self.listed(t, ")"));
                t.eat("->");
                out = Type::Fun(parts.into(), self.spelled(t).into(), true);
            } else {
                break;
            }
        }
        t.depth -= 1;
        out
    }

    fn listed(&self, t: &mut Text<'_>, end: &str) -> Vec<Type> {
        let mut out = Vec::new();
        while !t.eat(end) && !t.rest.is_empty() {
            let before = t.rest;
            // `(name: Type) -> …`
            let named = self.kotlin && end == ")" && !t.word().is_empty() && t.eat(":");
            if !named {
                t.rest = before;
            }
            out.push(self.spelled(t));
            if !t.eat(",") && !t.rest.starts_with(end) && t.rest.len() == before.len() {
                t.rest = "";
            }
        }
        out
    }

    fn path(&self, t: &mut Text<'_>) -> Type {
        let mut parts: Vec<(Name, Arc<[Type]>)> = Vec::new();
        loop {
            let word = t.word();
            if word.is_empty() {
                t.rest = "";
                return Type::No;
            }
            let args = if t.eat("<") { self.listed(t, ">") } else { Vec::new() };
            parts.push((word.into(), args.into()));
            if t.rest.starts_with(".(") || !t.eat(".") {
                break;
            }
        }
        if let [(word, args)] = parts.as_slice() {
            if let Some((_, own)) = self.params.iter().rev().find(|(n, _)| n == word).filter(|_| args.is_empty()) {
                return Type::Var(own.clone());
            }
            if &**word == "var" && !self.kotlin {
                return Type::No;
            }
        }
        Type::Named(self.scope, parts.into())
    }

    /// Declares the type parameters of `owner`; the caller drops them.
    fn type_params(&mut self, owner: NodeId, path: &str) -> Vec<Name> {
        let list = self.all(owner, Role::TypeParam);
        let names: Vec<Name> = list.iter().map(|p| format!("{}@{path}#{owner}", self.name(*p)).into()).collect();
        for (p, own) in list.iter().zip(&names) {
            self.params.push((self.name(*p), own.clone()));
        }
        for (p, own) in list.iter().zip(&names) {
            for bound in self.tree.children(*p) {
                let ty = self.ty(bound);
                self.file.bounds.push((own.clone(), ty));
            }
        }
        names
    }

    // ---------------------------------------------------------------- scopes

    fn within<T>(&mut self, place: Place, fixed: bool, work: impl FnOnce(&mut Self) -> T) -> T {
        let up = std::mem::replace(&mut self.scope, slot(&self.file.scopes));
        self.file.scopes.push(Scope { place, up, fixed, near: Vec::new() });
        let (casts, out) = (self.casts.len(), work(self));
        self.casts.truncate(casts);
        self.scope = up;
        out
    }

    fn framed<T>(&mut self, work: impl FnOnce(&mut Self) -> T) -> T {
        let casts = self.casts.len();
        self.frames.push(Frame::default());
        let out = work(self);
        self.frames.pop();
        self.casts.truncate(casts);
        out
    }

    fn var(&mut self, ty: Type, value: Ex) -> u32 {
        self.file.vars.push(Var { ty, value, param: None });
        slot(&self.file.vars) - 1
    }

    fn bind(&mut self, name: Name, to: Bind) {
        // An older value of that name was known to be something else.
        if self.casts.iter().any(|c| *c.0 == *name) {
            self.casts.push((name.to_string(), Type::No));
        }
        self.frames.last_mut().expect("a frame").names.push((name, to));
    }

    fn found(&self, name: &str) -> Option<Bind> {
        for frame in self.frames.iter().rev() {
            if let Some((_, bind)) = frame.names.iter().rev().find(|(n, _)| **n == *name) {
                return Some(*bind);
            }
            if frame.fields.iter().any(|f| **f == *name) {
                return None;
            }
        }
        None
    }

    /// The path of what is declared here.
    fn path_of(&self, name: &str) -> Name {
        let within = match (self.function, self.class) {
            (Some(f), Some(c)) if self.unit.functions[f as usize].node > self.unit.classes[c as usize].node => {
                &self.unit.functions[f as usize].path
            }
            (_, Some(c)) => &self.unit.classes[c as usize].path,
            (Some(f), None) => &self.unit.functions[f as usize].path,
            (None, None) => return name.into(),
        };
        match (within.is_empty(), name.is_empty()) {
            (true, _) => name.into(),
            (_, true) => within.clone(),
            _ => format!("{within}.{name}").into(),
        }
    }

    // ---------------------------------------------------------- declarations

    /// Reads a class; `base` is that of one without a name.
    fn a_class(&mut self, id: NodeId) -> u32 {
        let (tree, node) = (self.tree, *self.tree.node(id));
        let (name, index) = (self.name(id), slot(&self.unit.classes));
        let path = self.path_of(&name);
        let mut decl = ClassDecl::new(name.clone(), path.clone(), id, (node.start, node.end), node.op, self.class);
        let depth = self.params.len();
        decl.vars = self.type_params(id, &path);
        self.unit.classes.push(decl);
        let single = self.kotlin && node.is(flag::STATIC);
        let class = Class { scope: NOWHERE, bases: vec![], alias: Type::No, companion: None, single, fields: vec![], parts: vec![] };
        self.file.classes.push(class);
        let body = tree.child(id, Role::Body);
        if node.op == Op::Namespace {
            self.file.package = name;
            let class = self.class.replace(index);
            for item in body.into_iter().flat_map(|b| tree.children(b)) {
                self.statement(item);
            }
            self.class = class;
            return index;
        }
        // In reach of the rest of the function, before its own bases are read.
        if self.function.is_some() && !name.is_empty() {
            let scope = self.scope as usize;
            self.file.scopes[scope].near.push((name, index));
        }
        if single && &*self.unit.classes[index as usize].name == "Companion" || single && self.is_companion(id) {
            if let Some(outer) = self.class {
                self.file.classes[outer as usize].companion = Some(index);
            }
        }
        for d in self.all(id, Role::Decorator) {
            self.value(d, &ANY);
        }
        self.file.classes[index as usize].bases = self.all(id, Role::Base).iter().map(|b| self.ty(*b)).collect();
        if node.op == Op::Alias {
            self.file.classes[index as usize].alias = self.typed(id);
        }
        let fixed = if self.kotlin { self.function.is_none() } else { node.is(flag::STATIC) || node.op != Op::Struct };
        self.within(Place::Class(index), fixed, |r| {
            r.file.classes[index as usize].scope = r.scope;
            let (class, function) = (r.class.replace(index), r.function.take());
            let items: Vec<NodeId> = body.map(|b| tree.children(b).collect()).unwrap_or_default();
            // Members are in reach of each other, whatever their order.
            let fields = items.iter().flat_map(|i| match tree.node(*i).kind {
                Kind::Let => r.all(*i, Role::Target),
                Kind::Function if tree.node(*i).is(flag::CONSTRUCTOR) => {
                    tree.with_role(*i, Role::Param).filter(|p| tree.node(*p).is(flag::HELD)).collect()
                }
                _ => vec![],
            });
            let fields = fields.map(|f| r.name(f)).collect();
            r.frames.push(Frame { names: vec![], fields });
            for item in items {
                r.member(item, index);
            }
            r.frames.pop();
            (r.class, r.function) = (class, function);
        });
        self.params.truncate(depth);
        self.made(index);
        index
    }

    /// Members the language writes by itself: the accessors of a Java record,
    /// `copy` and `componentN` of a Kotlin data class, and `values`,
    /// `valueOf` and `ordinal` of an enum. At the line of what writes them,
    /// as a point: the whole class is not their span.
    fn made(&mut self, class: u32) {
        let decl = &self.unit.classes[class as usize];
        if decl.name.is_empty() || decl.op == Op::Namespace {
            return;
        }
        let (op, node, span) = (decl.op, decl.node, decl.span);
        let has = |functions: &Vec<FnDecl>, name: &str| functions.iter().any(|f| f.owner == Owner::Class(class) && &*f.name == name);
        let ctor = self.unit.functions.iter().position(|f| f.owner == Owner::Class(class) && self.tree.node(f.node).is(flag::CONSTRUCTOR));
        let (params, tree_params, form_params): (Vec<ParamDecl>, Vec<NodeId>, Vec<u32>) = match ctor {
            Some(c) => {
                let ctor_node = self.unit.functions[c].node;
                let tree_params = self.tree.with_role(ctor_node, Role::Param).filter(|p| !self.tree.node(*p).is(flag::METHOD)).collect();
                let params = self.unit.functions[c].params.iter().filter(|p| !p.receiver).cloned().collect();
                let form_params = self.file.functions[c].params.clone();
                (params, tree_params, form_params)
            }
            None => (Vec::new(), Vec::new(), Vec::new()),
        };
        if op == Op::Record && !self.kotlin {
            for (i, p) in tree_params.iter().enumerate() {
                let Some(param) = params.get(i) else { continue };
                if has(&self.unit.functions, &param.name) {
                    continue;
                }
                let ret = form_params.get(i).and_then(|v| self.file.vars.get(*v as usize)).map_or(Type::No, |v| v.ty.clone());
                let at = self.tree.node(*p);
                self.make(class, &param.name.clone(), *p, (at.start, at.end), false, Vec::new(), Vec::new(), ret);
            }
        }
        if op == Op::Record && self.kotlin {
            if !has(&self.unit.functions, "copy") {
                let at = ctor.map_or(node, |c| self.unit.functions[c].node);
                // Every parameter of `copy` defaults to the value it holds.
                let copy: Vec<ParamDecl> = params.iter().map(|p| ParamDecl { default: Some(unit::Ex::Unknown), ..p.clone() }).collect();
                self.make(class, "copy", at, (span.0, span.0), false, copy, form_params.clone(), Type::Own(class));
            }
            let mut n = 0;
            for (i, p) in tree_params.iter().enumerate() {
                if !self.tree.node(*p).is(flag::HELD) {
                    continue;
                }
                n += 1;
                let name = format!("component{n}");
                if !has(&self.unit.functions, &name) {
                    let ret = form_params.get(i).and_then(|v| self.file.vars.get(*v as usize)).map_or(Type::No, |v| v.ty.clone());
                    self.make(class, &name, node, (span.0, span.0), false, Vec::new(), Vec::new(), ret);
                }
            }
        }
        if op == Op::Enum {
            if !has(&self.unit.functions, "values") {
                self.make(class, "values", node, (span.0, span.0), true, Vec::new(), Vec::new(), Type::Array(Type::Own(class).into()));
            }
            if !has(&self.unit.functions, "valueOf") {
                let var = self.var(Type::No, Ex::No);
                self.make(class, "valueOf", node, (span.0, span.0), true, vec![ParamDecl::new("name".into())], vec![var], Type::Own(class));
            }
            if !has(&self.unit.functions, "ordinal") {
                self.make(class, "ordinal", node, (span.0, span.0), false, Vec::new(), Vec::new(), Type::No);
            }
        }
    }

    fn make(&mut self, class: u32, name: &str, node: NodeId, span: (u32, u32), statik: bool, params: Vec<ParamDecl>, form_params: Vec<u32>, ret: Type) {
        let index = slot(&self.unit.functions);
        let path: Name = format!("{}.{}", self.unit.classes[class as usize].path, name).into();
        let mut decl = FnDecl::new(name.into(), path, node, span, Owner::Class(class));
        decl.receiver = if statik { Receiver::Class } else { Receiver::Object };
        decl.params = params;
        decl.vars = self.unit.classes[class as usize].vars.clone();
        self.unit.functions.push(decl);
        let scope = slot(&self.file.scopes);
        self.file.scopes.push(Scope { place: Place::Function(index), up: self.file.classes[class as usize].scope, fixed: false, near: Vec::new() });
        self.file.functions.push(Func { scope, params: form_params, receiver: None, ret, gives: Vec::new(), passed: None, wanted: Type::No, property: false });
    }

    fn is_companion(&self, id: NodeId) -> bool {
        let head = self.text(id);
        head[..head.find('{').unwrap_or(head.len())].split_whitespace().any(|w| w == "companion")
    }

    fn field(&mut self, class: u32, name: Name, var: u32) {
        self.unit.classes[class as usize].fields.push((name, unit::Ex::Unknown));
        self.file.classes[class as usize].fields.push(var);
    }

    fn member(&mut self, id: NodeId, class: u32) {
        let (tree, node) = (self.tree, *self.tree.node(id));
        match node.kind {
            Kind::Let => {
                let constant = node.is(flag::STATIC) && self.unit.classes[class as usize].op == Op::Enum;
                let ty = match self.typed(id) {
                    Type::No if constant && tree.child(id, Role::Type).is_none() => Type::Own(class),
                    ty => ty,
                };
                for d in self.all(id, Role::Decorator) {
                    self.value(d, &ANY);
                }
                let value = tree.child(id, Role::Value).map_or(Ex::No, |v| self.outside(v, &ty));
                for (name, var) in self.targets(id, ty, value) {
                    self.field(class, name, var);
                }
            }
            Kind::Block => {
                self.framed(|r| r.block(id));
            }
            _ => self.statement(id),
        }
    }

    /// A value that runs in no function that has a name.
    fn outside(&mut self, id: NodeId, ty: &Type) -> Ex {
        self.framed(|r| r.value(id, &Want { passed: None, ty: ty.clone() }))
    }

    /// One variable per name that a declaration gives.
    fn targets(&mut self, id: NodeId, ty: Type, value: Ex) -> Vec<(Name, u32)> {
        let targets = self.all(id, Role::Target);
        let several = targets.len() > 1 || targets.first().is_some_and(|t| self.tree.node(*t).kind == Kind::Tuple);
        let targets: Vec<NodeId> = match targets.as_slice() {
            [one] if self.tree.node(*one).kind == Kind::Tuple => self.tree.children(*one).collect(),
            _ => targets,
        };
        let value = Arc::new(value);
        targets
            .into_iter()
            .enumerate()
            .map(|(i, t)| {
                let own = if several { self.typed(t) } else { ty.clone() };
                let value = if several { Ex::Part(value.clone(), i as u16) } else { (*value).clone() };
                (self.name(t), self.var(own, value))
            })
            .collect()
    }

    /// The name given to a lambda by the val that holds it, outside any function:
    /// `val f = { … }` at the top, or in a class.
    fn held_name(&self, id: NodeId) -> Name {
        let tree = self.tree;
        let parents = tree.parents();
        let mut at = id;
        while tree.node(at).role == Role::Value {
            let up = parents[at as usize];
            if up == NONE {
                return "".into();
            }
            match tree.node(up).kind {
                Kind::Cast => at = up,
                Kind::Let | Kind::Assign => {
                    let targets: Vec<NodeId> = tree.with_role(up, Role::Target).collect();
                    let values: Vec<NodeId> = tree.with_role(up, Role::Value).collect();
                    return values
                        .iter()
                        .position(|v| *v == at)
                        .and_then(|i| targets.get(i))
                        .filter(|t| matches!(tree.node(**t).kind, Kind::Name | Kind::Member))
                        .map_or("".into(), |t| self.name(*t));
                }
                _ => return "".into(),
            }
        }
        "".into()
    }

    fn a_function(&mut self, id: NodeId, want: &Want) -> u32 {
        let (tree, node) = (self.tree, *self.tree.node(id));
        let (name, index) = (self.name(id), slot(&self.unit.functions));
        let (lambda, method) = (node.is(flag::LAMBDA), node.is(flag::METHOD));
        let owner = match self.class {
            Some(c) if method && self.unit.classes[c as usize].op != Op::Namespace => Owner::Class(c),
            _ => Owner::None,
        };
        let held: Name = if lambda && self.function.is_none() { self.held_name(id) } else if lambda { "".into() } else { name.clone() };
        let path = self.path_of(&held);
        let mut decl = FnDecl::new(held, path.clone(), id, (node.start, node.end), owner.clone());
        decl.flags = node.flags;
        decl.outer = self.function;
        decl.within = self.class;
        decl.passed = want.passed.filter(|_| lambda);
        decl.receiver = if owner == Owner::None || node.is(flag::STATIC) { Receiver::None } else { Receiver::Object };
        let depth = self.params.len();
        decl.vars = self.type_params(id, &path);
        self.unit.functions.push(decl);
        let func = Func { scope: NOWHERE, params: vec![], receiver: None, ret: Type::No, gives: vec![], passed: want.passed, wanted: want.ty.clone(), property: false };
        self.file.functions.push(func);
        for d in self.all(id, Role::Decorator) {
            self.value(d, &ANY);
        }
        if owner == Owner::None && self.function.is_some() && !lambda {
            self.bind(name.clone(), Bind::Function(index));
        }
        self.within(Place::Function(index), node.is(flag::STATIC), |r| {
            r.file.functions[index as usize].scope = r.scope;
            r.frames.push(Frame::default());
            let function = r.function.replace(index);
            r.parameters(id, index, lambda);
            let ret = r.typed(id);
            let void = r.kotlin && ret == Type::No && !lambda && !node.is(flag::ACCESSOR);
            r.file.functions[index as usize].ret = ret;
            r.unit.functions[index as usize].annotated = tree.child(id, Role::Type).is_some();
            if let Some(body) = tree.child(id, Role::Body) {
                r.framed(|r| r.block(body));
                // `fun f() { … }` gives nothing, `fun f() = e` gives `e`.
                if void && r.text(body).starts_with('{') {
                    r.file.functions[index as usize].ret = Type::Named(0, vec![("Unit".into(), [].into())].into());
                }
            }
            r.function = function;
            r.frames.pop();
        });
        self.params.truncate(depth);
        let f = &mut self.file.functions[index as usize];
        f.property = node.is(flag::ACCESSOR) && f.receiver.is_some();
        if let (true, Some(c)) = (node.is(flag::ACCESSOR) && f.receiver.is_none(), self.class) {
            self.gotten(&name, index, c);
        }
        index
    }

    /// `val x get() = …`: the type of `x` is that of what the function gives.
    fn gotten(&mut self, name: &Name, function: u32, class: u32) {
        let fields = self.unit.classes[class as usize].fields.iter().zip(&self.file.classes[class as usize].fields);
        let own = fields.filter(|(f, _)| f.0 == *name).map(|(_, v)| *v).next_back();
        let top = || self.file.tops.iter().rev().find(|t| t.0 == *name).map(|t| t.1);
        if let Some(var) = own.or_else(top) {
            let var = &mut self.file.vars[var as usize];
            if var.ty == Type::No && var.value == Ex::No && self.unit.functions[function as usize].params.is_empty() {
                var.value = Ex::Returns(function);
            }
        }
    }

    fn parameters(&mut self, id: NodeId, index: u32, lambda: bool) {
        let tree = self.tree;
        let mut at = 0u16;
        for p in self.all(id, Role::Param) {
            let (node, name) = (*tree.node(p), self.name(p));
            let mut ty = self.typed(p);
            for d in self.all(p, Role::Decorator) {
                self.value(d, &ANY);
            }
            if node.is(flag::METHOD) {
                self.file.functions[index as usize].receiver = Some(ty);
                self.unit.functions[index as usize].params.push(ParamDecl { receiver: true, ..ParamDecl::new(name) });
                continue;
            }
            let default = tree.child(p, Role::Default).map(|d| self.value(d, &Want { passed: None, ty: ty.clone() }));
            if node.is(flag::VARIADIC) {
                ty = Type::Array(ty.into());
            }
            let var = self.var(ty.clone(), Ex::No);
            self.file.vars[var as usize].param = lambda.then_some((index, at));
            at += 1;
            self.file.functions[index as usize].params.push(var);
            self.unit.functions[index as usize].params.push(ParamDecl {
                default: default.map(|_| unit::Ex::Unknown),
                variadic: node.is(flag::VARIADIC),
                ..ParamDecl::new(name)
            });
            // `{ (a, b) -> … }`
            let patterns = self.all(p, Role::Pattern);
            let parts = patterns.iter().flat_map(|t| if tree.node(*t).kind == Kind::Tuple { tree.children(*t).collect() } else { vec![*t] });
            for (i, part) in parts.collect::<Vec<_>>().into_iter().enumerate() {
                let (ty, value) = (self.typed(part), Ex::Part(Ex::Var(var).into(), i as u16));
                let own = self.var(ty, value);
                self.bind(self.name(part), Bind::Var(own));
            }
            if patterns.is_empty() {
                self.bind(self.name(p), Bind::Var(var));
            }
            if node.is(flag::HELD) {
                if let Some(class) = self.class {
                    self.field(class, self.name(p), var);
                    self.file.classes[class as usize].parts.push(var);
                }
            }
        }
    }

    // ------------------------------------------------------------ statements

    fn block(&mut self, id: NodeId) -> Ex {
        let mut last = Ex::No;
        for item in self.tree.children(id).collect::<Vec<_>>() {
            last = self.value(item, &ANY);
        }
        last
    }

    /// A block or a single value, in a frame of its own.
    fn branch(&mut self, id: NodeId, want: &Want) -> Ex {
        self.framed(|r| match r.tree.node(id).kind {
            Kind::Block => {
                let items: Vec<NodeId> = r.tree.children(id).collect();
                let (last, others) = match items.split_last() {
                    Some((last, others)) => (Some(*last), others),
                    None => (None, &[][..]),
                };
                for item in others {
                    r.value(*item, &ANY);
                }
                last.map_or(Ex::No, |l| r.value(l, want))
            }
            _ => r.value(id, want),
        })
    }

    fn statement(&mut self, id: NodeId) {
        self.value(id, &ANY);
    }

    fn import(&mut self, id: NodeId) {
        let module = self.tree.name(id).to_owned();
        for name in self.tree.children(id).collect::<Vec<_>>() {
            let (own, star) = (self.name(name), self.tree.name(name) == "*");
            let path = if module.is_empty() || star { format!("{module}{}", if star { "" } else { &*own }) } else { format!("{module}.{own}") };
            let alias = self.tree.child(name, Role::Target).map_or(own, |t| self.name(t));
            self.file.imports.push(Import { path: path.replace('`', "").into(), name: alias, star });
        }
    }

    fn a_let(&mut self, id: NodeId) {
        let ty = self.typed(id);
        for d in self.all(id, Role::Decorator) {
            self.value(d, &ANY);
        }
        // A property of the file.
        let top = self.function.is_none();
        let want = Want { passed: None, ty: ty.clone() };
        let value = self.tree.child(id, Role::Value).map_or(Ex::No, |v| self.value(v, &want));
        for (name, var) in self.targets(id, ty, value) {
            if top && self.frames.len() == 1 {
                self.file.tops.push((name.clone(), var, None));
                self.unit.exports.push((name, unit::Ex::Unknown));
            } else {
                self.bind(name, Bind::Var(var));
            }
        }
    }

    /// Values that `id` shows to be of a type when it is `truth`.
    fn facts(&self, id: NodeId, truth: bool, out: &mut Vec<(String, Type)>) {
        let (tree, node) = (self.tree, self.tree.node(id));
        let child = |role| tree.child(id, role);
        match (node.kind, node.op) {
            (Kind::Unary, Op::Not) => child(Role::Value).into_iter().for_each(|v| self.facts(v, !truth, out)),
            (Kind::Binary, Op::And) if truth => [Role::Left, Role::Right].map(child).into_iter().flatten().for_each(|v| self.facts(v, truth, out)),
            (Kind::Binary, Op::Or) if !truth => [Role::Left, Role::Right].map(child).into_iter().flatten().for_each(|v| self.facts(v, truth, out)),
            (Kind::Binary, Op::InstanceOf) if truth => {
                if let (Some(left), Some(right)) = (child(Role::Left), child(Role::Right)) {
                    if matches!(tree.node(left).kind, Kind::Name | Kind::Member | Kind::This) && tree.node(right).kind == Kind::Type {
                        out.push((self.text(left).to_owned(), self.ty(right)));
                    }
                }
            }
            _ => {}
        }
    }

    fn know(&mut self, id: NodeId, truth: bool) {
        if self.kotlin {
            let mut facts = Vec::new();
            self.facts(id, truth, &mut facts);
            self.casts.extend(facts);
        }
    }

    /// Does nothing run after it?
    fn leaves(&self, id: NodeId) -> bool {
        let last = |id| self.tree.children(id).last();
        match self.tree.node(id).kind {
            Kind::Return | Kind::Throw | Kind::Break | Kind::Continue => true,
            Kind::Block => last(id).is_some_and(|l| self.leaves(l)),
            _ => false,
        }
    }

    fn an_if(&mut self, id: NodeId, want: &Want) -> Ex {
        let tree = self.tree;
        let (cond, then, other) = (tree.child(id, Role::Cond), tree.child(id, Role::Then), tree.child(id, Role::Else));
        if let Some(cond) = cond {
            self.value(cond, &ANY);
        }
        let casts = self.casts.len();
        cond.into_iter().for_each(|c| self.know(c, true));
        let mut parts = Vec::new();
        parts.extend(then.map(|t| self.branch(t, want)));
        self.casts.truncate(casts);
        cond.into_iter().for_each(|c| self.know(c, false));
        parts.extend(other.map(|t| self.branch(t, want)));
        // `if (x !is T) return`
        if !then.is_some_and(|t| self.leaves(t)) {
            self.casts.truncate(casts);
        }
        if other.is_some_and(|t| self.leaves(t)) {
            cond.into_iter().for_each(|c| self.know(c, true));
        }
        if other.is_none() { Ex::No } else { Ex::Either(parts.into()) }
    }

    fn a_loop(&mut self, id: NodeId) {
        let tree = self.tree;
        self.framed(|r| {
            for init in r.all(id, Role::Init) {
                r.statement(init);
            }
            let iter = tree.child(id, Role::Iter).map_or(Ex::No, |i| r.value(i, &ANY));
            let ty = r.typed(id);
            for (name, var) in r.targets(id, ty, Ex::Elem(iter.into())) {
                r.bind(name, Bind::Var(var));
            }
            let cond = tree.child(id, Role::Cond);
            // The condition of `do … while` sees what its body declares.
            let after = tree.node(id).op == Op::DoWhile;
            if let Some(cond) = cond.filter(|_| !after) {
                r.value(cond, &ANY);
                r.know(cond, true);
            }
            for body in r.all(id, Role::Body) {
                if after {
                    r.block(body);
                } else {
                    r.branch(body, &ANY);
                }
            }
            if let Some(cond) = cond.filter(|_| after) {
                r.value(cond, &ANY);
            }
            for step in r.all(id, Role::Step) {
                r.statement(step);
            }
        });
    }

    /// The names that a pattern binds, and what the value is then.
    fn pattern(&mut self, id: NodeId, of: &Ex, subject: Option<&str>) {
        let (tree, node) = (self.tree, *self.tree.node(id));
        match node.kind {
            Kind::Type => {
                if let Some(text) = subject.filter(|_| self.kotlin) {
                    self.casts.push((text.to_owned(), self.ty(id)));
                }
            }
            Kind::Item => {
                let value = tree.child(id, Role::Value);
                let ty = value.filter(|v| tree.node(*v).kind == Kind::Type).map_or(Type::No, |v| self.ty(v));
                if let Some(value) = value.filter(|v| tree.node(*v).kind != Kind::Type) {
                    self.pattern(value, of, None);
                }
                if let Some(name) = tree.child(id, Role::Target) {
                    let var = self.var(ty, of.clone());
                    self.bind(self.name(name), Bind::Var(var));
                }
            }
            // `Point(int x, var y)`
            Kind::Composite => {
                let of = Arc::new(Ex::Made(self.typed(id)));
                for (i, part) in tree.with_role(id, Role::Child).collect::<Vec<_>>().into_iter().enumerate() {
                    let part_of = Ex::Part(of.clone(), i as u16);
                    match tree.node(part).kind {
                        Kind::Name => {
                            let var = self.var(Type::No, part_of);
                            self.bind(self.name(part), Bind::Var(var));
                        }
                        _ => self.pattern(part, &part_of, None),
                    }
                }
            }
            Kind::Unary if matches!(node.op, Op::Not | Op::In | Op::NotIn) => {
                if let Some(value) = tree.child(id, Role::Value).filter(|v| tree.node(*v).kind != Kind::Type) {
                    self.value(value, &ANY);
                }
            }
            _ => {
                self.value(id, &ANY);
            }
        }
    }

    fn a_switch(&mut self, id: NodeId, want: &Want) -> Ex {
        let tree = self.tree;
        self.framed(|r| {
            let subject = tree.child(id, Role::Subject);
            let (mut of, mut text) = (Ex::No, None);
            if let Some(s) = subject {
                of = r.value(s, &ANY);
                // `when (val x = f())`
                let name = if tree.node(s).kind == Kind::Let { tree.child(s, Role::Target) } else { Some(s) };
                text = name.map(|n| r.text(n).to_owned());
                if let (Kind::Let, Some(name)) = (tree.node(s).kind, name) {
                    of = r.a_name(name);
                }
            }
            let mut parts = Vec::new();
            for case in r.all(id, Role::Case) {
                let part = r.framed(|r| {
                    let patterns = r.all(case, Role::Pattern);
                    for pattern in &patterns {
                        if subject.is_some() {
                            // Of several types, it is not known which.
                            r.pattern(*pattern, &of, text.as_deref().filter(|_| patterns.len() == 1));
                        } else {
                            r.value(*pattern, &ANY);
                            if patterns.len() == 1 {
                                r.know(*pattern, true);
                            }
                        }
                    }
                    if let Some(guard) = tree.child(case, Role::Guard) {
                        r.value(guard, &ANY);
                        r.know(guard, true);
                    }
                    tree.child(case, Role::Body).map_or(Ex::No, |b| r.branch(b, want))
                });
                parts.push(part);
            }
            Ex::Either(parts.into())
        })
    }

    fn a_try(&mut self, id: NodeId, want: &Want) -> Ex {
        let tree = self.tree;
        let mut parts: Vec<Ex> = tree.child(id, Role::Body).map(|b| self.branch(b, want)).into_iter().collect();
        for catch in self.all(id, Role::Catch) {
            let part = self.framed(|r| {
                let types = r.all(catch, Role::Type);
                let ty = match types.as_slice() {
                    [one] => r.ty(*one),
                    [] => Type::No,
                    // What two of them share is a `Throwable`, sure enough.
                    _ => Type::Named(0, vec![("Exception".into(), [].into())].into()),
                };
                if let Some(name) = tree.child(catch, Role::Target) {
                    let var = r.var(ty, Ex::No);
                    r.bind(r.name(name), Bind::Var(var));
                }
                tree.child(catch, Role::Body).map_or(Ex::No, |b| r.branch(b, want))
            });
            parts.push(part);
        }
        for last in self.all(id, Role::Finally) {
            self.branch(last, &ANY);
        }
        Ex::Either(parts.into())
    }

    // ----------------------------------------------------------- expressions

    fn a_name(&mut self, id: NodeId) -> Ex {
        let name = self.name(id);
        let out = match self.found(&name) {
            Some(Bind::Var(v)) => Ex::Var(v),
            _ => Ex::Name(self.scope, name),
        };
        self.narrowed(id, out)
    }

    fn narrowed(&self, id: NodeId, ex: Ex) -> Ex {
        if self.casts.is_empty() {
            return ex;
        }
        let text = self.text(id);
        match self.casts.iter().rev().find(|c| c.0 == text) {
            Some((_, ty)) if *ty != Type::No => Ex::Narrowed(ex.into(), ty.clone()),
            _ => ex,
        }
    }

    fn sub(&mut self, id: NodeId, role: Role) -> Ex {
        self.tree.child(id, role).map_or(Ex::No, |c| self.value(c, &ANY))
    }

    fn value(&mut self, id: NodeId, want: &Want) -> Ex {
        stacker::maybe_grow(128 * 1024, 2 * 1024 * 1024, || self.read(id, want))
    }

    fn read(&mut self, id: NodeId, want: &Want) -> Ex {
        let (tree, node) = (self.tree, *self.tree.node(id));
        match node.kind {
            Kind::Import => self.import(id),
            Kind::Class => {
                let class = self.a_class(id);
                return Ex::Made(Type::Own(class));
            }
            Kind::Function => {
                let f = self.a_function(id, want);
                return if node.is(flag::LAMBDA) { Ex::Lambda(f) } else { Ex::No };
            }
            Kind::Let => self.a_let(id),
            Kind::Block => return self.framed(|r| r.block(id)),
            Kind::If => return self.an_if(id, want),
            Kind::Loop => self.a_loop(id),
            Kind::Switch => return self.a_switch(id, want),
            Kind::Try => return self.a_try(id, want),
            Kind::With => self.framed(|r| {
                for item in r.all(id, Role::Item) {
                    let ty = r.typed(item);
                    let value = r.sub(item, Role::Value);
                    for (name, var) in r.targets(item, ty, value) {
                        r.bind(name, Bind::Var(var));
                    }
                }
                for body in r.all(id, Role::Body) {
                    r.branch(body, &ANY);
                }
            }),
            Kind::Return => return self.a_return(id),
            Kind::Throw => {
                self.sub(id, Role::Value);
                return Ex::Never;
            }
            Kind::Break | Kind::Continue => {
                let value = self.tree.child(id, Role::Value).map(|v| self.value(v, want));
                return value.unwrap_or(Ex::Never);
            }
            Kind::Assign => {
                let target = self.sub(id, Role::Target);
                let place = match &target {
                    Ex::Var(v) => self.file.vars[*v as usize].ty.clone(),
                    _ => Type::No,
                };
                for value in self.all(id, Role::Value) {
                    self.value(value, &Want { passed: None, ty: place.clone() });
                }
                return target;
            }
            Kind::Name => return self.a_name(id),
            Kind::This => return self.narrowed(id, Ex::This(self.scope, None)),
            Kind::Super => return Ex::Super(self.scope, None),
            Kind::Literal => return self.literal(id),
            Kind::Template => {
                for part in self.all(id, Role::Part) {
                    self.value(part, &ANY);
                }
                return Ex::Lit(Op::Str);
            }
            Kind::Call => return self.a_call(id, want),
            Kind::Member => return self.a_member(id),
            Kind::Index => {
                let of = self.sub(id, Role::Object);
                let at: Vec<Ex> = self.all(id, Role::Index).into_iter().map(|i| self.value(i, &ANY)).collect();
                return Ex::Index(of.into(), at.into());
            }
            Kind::Binary => return self.binary(id, want),
            Kind::Unary => return self.unary(id, want),
            Kind::Cast => {
                let ty = self.typed(id);
                let value = tree.child(id, Role::Value);
                value.into_iter().for_each(|v| drop(self.value(v, &Want { passed: None, ty: ty.clone() })));
                if self.kotlin && !node.is(flag::OPTIONAL) {
                    let text = value.filter(|v| matches!(tree.node(*v).kind, Kind::Name | Kind::Member)).map(|v| self.text(v).to_owned());
                    self.casts.extend(text.map(|t| (t, ty.clone())));
                }
                return Ex::Made(ty);
            }
            Kind::Type => return Ex::Static(self.ty(id)),
            Kind::List | Kind::Composite => {
                let ty = match self.typed(id) {
                    Type::No => want.ty.clone(),
                    ty => ty,
                };
                let inner = if let Type::Array(of) = &ty { (**of).clone() } else { Type::No };
                let parts = tree.with_role(id, Role::Child).collect::<Vec<_>>();
                let parts: Vec<Ex> = parts.into_iter().map(|p| self.value(p, &Want { passed: None, ty: inner.clone() })).collect();
                return if ty == Type::No { Ex::List(parts.into()) } else { Ex::Made(ty) };
            }
            Kind::Range => {
                let ends = [Role::Lo, Role::Hi].map(|r| self.sub(id, r));
                let [lo, hi] = ends;
                return Ex::Binary(Op::None, lo.into(), hi.into());
            }
            Kind::Decorator => {
                for arg in self.all(id, Role::Arg) {
                    self.value(arg, &ANY);
                }
            }
            Kind::NamedArg | Kind::Spread | Kind::Entry => return tree.child(id, Role::Value).map_or(Ex::No, |v| self.value(v, want)),
            Kind::Label => {
                let name = self.name(id);
                let next = slot(&self.unit.functions);
                self.labels.push((name, next));
                let out = tree.child(id, Role::Body).map_or(Ex::No, |b| self.value(b, want));
                self.labels.pop();
                return out;
            }
            _ => {
                for child in tree.children(id).collect::<Vec<_>>() {
                    self.value(child, &ANY);
                }
            }
        }
        Ex::No
    }

    fn a_return(&mut self, id: NodeId) -> Ex {
        let tree = self.tree;
        // `return@f x`, `return x` inside a lambda of Kotlin: from which function?
        let (label, mut from) = (tree.name(id), self.function);
        if self.kotlin && label != "" {
            while let Some(f) = from {
                let named = self.labels.iter().any(|(n, l)| **n == *label && *l == f);
                let decl = &self.unit.functions[f as usize];
                let lambda = decl.flags & flag::LAMBDA != 0;
                let taken = decl.passed.and_then(|(site, _)| self.file.calls.get(site as usize)).is_some_and(|c| match &c.callee {
                    Callee::Name(_, n) | Callee::Member(_, n) => **n == *label,
                    _ => false,
                });
                if named || taken || !lambda && (label == "^" || *decl.name == *label) {
                    break;
                }
                from = decl.outer;
            }
        }
        let want = from.map_or(ANY, |f| {
            let f = &self.file.functions[f as usize];
            Want { passed: None, ty: f.ret.clone() }
        });
        let value = tree.child(id, Role::Value).map(|v| self.value(v, &want));
        if let Some(f) = from {
            self.file.functions[f as usize].gives.push(value.unwrap_or(Ex::Lit(Op::Void)));
        }
        Ex::Never
    }

    fn literal(&self, id: NodeId) -> Ex {
        let (op, text) = (self.tree.node(id).op, self.tree.name(id).to_ascii_lowercase());
        let word = match op {
            Op::Int if text.ends_with('l') => "long",
            Op::Float | Op::Int if text.ends_with('f') && !text.starts_with("0x") => "float",
            Op::Int if self.kotlin && text.ends_with('u') => return Ex::Made(Type::Named(0, vec![("UInt".into(), [].into())].into())),
            _ => return Ex::Lit(op),
        };
        Ex::Plain(word.into())
    }

    fn a_member(&mut self, id: NodeId) -> Ex {
        let (tree, name) = (self.tree, self.name(id));
        let Some(object) = tree.child(id, Role::Object) else {
            // `::f`
            return Ex::Ref(Ex::No.into(), name);
        };
        if matches!(&*name, "this" | "super") && tree.node(object).kind == Kind::Name {
            let of = Some(self.name(object));
            return if &*name == "this" { Ex::This(self.scope, of) } else { Ex::Super(self.scope, of) };
        }
        let of = self.value(object, &ANY);
        let out = if tree.node(id).is(flag::LAMBDA) {
            Ex::Ref(of.into(), name)
        } else {
            Ex::Member(of.into(), name)
        };
        self.narrowed(id, out)
    }

    fn binary(&mut self, id: NodeId, want: &Want) -> Ex {
        let (tree, op) = (self.tree, self.tree.node(id).op);
        let left = self.sub(id, Role::Left);
        let casts = self.casts.len();
        if let (Op::And | Op::Or, Some(l)) = (op, tree.child(id, Role::Left)) {
            self.know(l, op == Op::And);
        }
        let right = match (tree.child(id, Role::Right), op) {
            (Some(r), Op::InstanceOf) => {
                self.pattern(r, &left, None);
                Ex::No
            }
            (Some(r), Op::Nullish) => self.value(r, want),
            (Some(r), _) => self.value(r, &ANY),
            (None, _) => Ex::No,
        };
        self.casts.truncate(casts);
        match op {
            Op::And | Op::Or | Op::InstanceOf => Ex::Lit(Op::Bool),
            _ if op.compares() => Ex::Lit(Op::Bool),
            Op::Nullish => Ex::Either(vec![left, right].into()),
            _ => Ex::Binary(op, left.into(), right.into()),
        }
    }

    fn unary(&mut self, id: NodeId, want: &Want) -> Ex {
        let (tree, op) = (self.tree, self.tree.node(id).op);
        let Some(value) = tree.child(id, Role::Value) else { return Ex::No };
        match op {
            Op::Not => {
                self.value(value, &ANY);
                Ex::Lit(Op::Bool)
            }
            Op::TypeOf => {
                let of = self.value(value, &ANY);
                Ex::Class(of.into(), self.kotlin)
            }
            Op::Deref => {
                let of = self.value(value, &ANY);
                Ex::Held(of.into())
            }
            _ => self.value(value, want),
        }
    }

    fn a_call(&mut self, id: NodeId, want: &Want) -> Ex {
        let (tree, node) = (self.tree, *self.tree.node(id));
        let Some(callee) = tree.child(id, Role::Callee) else { return Ex::No };
        let what = *tree.node(callee);
        // `new int[n]` calls nothing.
        if node.is(flag::NEW) && what.kind == Kind::Name && tree.name(callee).ends_with(']') {
            for arg in self.all(id, Role::Arg) {
                self.value(arg, &ANY);
            }
            return Ex::Made(self.spelled(&mut Text { rest: tree.name(callee), depth: 0 }));
        }
        let (mut name, mut own, mut near) = (self.name(callee), None, None);
        let types: Vec<Type> = self.all(id, Role::Type).into_iter().map(|t| self.ty(t)).collect();
        let callee = match what.kind {
            Kind::Class => {
                let class = self.a_class(callee);
                own = Some(class);
                let base = self.file.classes[class as usize].bases.first().cloned();
                near = Some(class);
                Callee::New(base.unwrap_or(Type::Own(class)))
            }
            Kind::This | Kind::Super => {
                name = if what.kind == Kind::This { "this" } else { "super" }.into();
                self.class.map_or(Callee::No, |c| Callee::Again(c, what.kind == Kind::Super))
            }
            Kind::Name if node.is(flag::NEW) => {
                let mut text = Text { rest: tree.name(callee), depth: 0 };
                Callee::New(self.given(self.spelled(&mut text), &types))
            }
            Kind::Name => match self.found(&name).filter(|_| self.kotlin) {
                Some(Bind::Function(f)) => Callee::Local(f),
                Some(Bind::Var(v)) => Callee::Value(Ex::Var(v)),
                None => Callee::Name(self.scope, name.clone()),
            },
            Kind::Member if node.is(flag::NEW) => match self.dotted(callee) {
                Some(path) => {
                    let mut text = Text { rest: &path, depth: 0 };
                    let ty = self.spelled(&mut text);
                    Callee::New(self.given(ty, &types))
                }
                None => {
                    let of = self.sub(callee, Role::Object);
                    Callee::Inner(of, name.clone())
                }
            },
            Kind::Member => match tree.child(callee, Role::Object) {
                Some(object) => Callee::Member(self.value(object, &ANY), name.clone()),
                None => Callee::Name(self.scope, name.clone()),
            },
            _ => Callee::Value(self.value(callee, &ANY)),
        };
        let types = if node.is(flag::NEW) { Vec::new() } else { types };
        let site = slot(&self.file.calls);
        self.file.calls.push(Call { callee, types, args: vec![], passed: want.passed, wanted: want.ty.clone(), scope: self.scope });
        let said = if matches!(what.kind, Kind::Member) { unit::Ex::Member(unit::Ex::Unknown.into(), name) } else { unit::Ex::Name(name) };
        self.unit.calls.push(CallSite {
            node: id,
            span: (node.start, node.end),
            at: crate::unit::callee_at(tree, id),
            caller: self.function,
            callee: said,
            args: Arc::new([]),
            new: node.is(flag::NEW),
        });
        let mut args = Vec::new();
        for (i, arg) in self.all(id, Role::Arg).into_iter().enumerate() {
            let kind = tree.node(arg).kind;
            args.push(Arg {
                name: (kind == Kind::NamedArg).then(|| self.name(arg)),
                value: self.value(arg, &Want { passed: Some((site, i as u16)), ty: Type::No }),
                trailing: kind == Kind::Function && self.behind(arg),
                spread: kind == Kind::Spread || kind == Kind::NamedArg && tree.child(arg, Role::Value).is_some_and(|v| tree.node(v).kind == Kind::Spread),
            });
        }
        self.file.calls[site as usize].args = args;
        match own.or(near) {
            Some(class) => Ex::Made(Type::Own(class)),
            None => Ex::Site(site),
        }
    }

    /// Is it a lambda behind the parentheses of its call, or without any?
    fn behind(&self, lambda: NodeId) -> bool {
        let start = self.tree.node(lambda).start as usize;
        self.kotlin && self.text(lambda).starts_with('{') && !self.source[..start].trim_end().ends_with(['(', ',', '='])
    }

    /// `new A<B>()`: what is built, with its arguments.
    fn given(&self, ty: Type, args: &[Type]) -> Type {
        match ty {
            Type::Named(scope, parts) if !args.is_empty() => {
                let mut parts = parts.to_vec();
                if let Some(last) = parts.last_mut() {
                    last.1 = args.into();
                }
                Type::Named(scope, parts.into())
            }
            ty => ty,
        }
    }

    /// `a.b.C` when it is made of names alone and starts with no variable.
    fn dotted(&self, id: NodeId) -> Option<String> {
        let tree = self.tree;
        match (tree.node(id).kind, tree.child(id, Role::Object)) {
            (Kind::Member, Some(object)) => Some(format!("{}.{}", self.dotted(object)?, tree.name(id))),
            (Kind::Name, _) => self.found(tree.name(id)).is_none().then(|| tree.name(id).to_owned()),
            _ => None,
        }
    }
}

const _: () = assert!(NONE == NOWHERE);
